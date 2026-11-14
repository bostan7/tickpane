//! The two places skins meet the Windows shell: an open-file dialog to choose
//! a skin file, and Explorer showing the skins folder.
//!
//! Both run on a thread of their own, set up for COM the way the shell asks
//! (single-threaded apartment), so that the thread that draws the windows is
//! never held up. Nothing is ever passed through a command line.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName,
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
    SIGDN_FILESYSPATH,
};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::win::{self, RawHwnd};

/// What the dialog returns when the user cancels it: HRESULT_FROM_WIN32(ERROR_CANCELLED).
const CANCELLED: u32 = 0x8007_04C7;
/// ShellExecute returns a number above this when it worked.
const SHELL_EXECUTE_FAILED: isize = 32;

/// Asks the user for a skin file with Windows' open-file dialog, owned by
/// `owner` (0 for none) so that it stays in front of it. `None` when the user
/// cancels; an error, as a message for the user, when the dialog fails.
pub async fn pick_file(owner: RawHwnd) -> Result<Option<String>, String> {
    on_shell_thread(move || unsafe { show_dialog(owner) }).await.map_err(|error| {
        eprintln!("skins: the file dialog failed: {error}");
        format!("The file dialog could not be shown ({error}).")
    })
}

unsafe fn show_dialog(owner: RawHwnd) -> Result<Option<String>, String> {
    let failed = |error: windows::core::Error| error.message();
    let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.map_err(failed)?;
    unsafe {
        let options = dialog.GetOptions().map_err(failed)?;
        dialog
            .SetOptions(options | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR)
            .map_err(failed)?;
        let filters = [COMDLG_FILTERSPEC { pszName: w!("Tickpane skins"), pszSpec: w!("*.tickpane-skin.json;*.json") }];
        dialog.SetFileTypes(&filters).map_err(failed)?;
        dialog.SetTitle(w!("Install a skin")).map_err(failed)?;
        let owner = (owner != 0).then_some(HWND(owner as *mut c_void));
        if let Err(error) = dialog.Show(owner) {
            return if error.code().0 as u32 == CANCELLED { Ok(None) } else { Err(failed(error)) };
        }
        let item = dialog.GetResult().map_err(failed)?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(failed)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0 as *const c_void));
        path.map(Some).map_err(|_| "the chosen path is not valid text".to_string())
    }
}

/// Asks for a folder (the Markdown notes' folder) with the same dialog, set
/// to pick folders, owned by `owner`, opening at `start` when given (a test
/// run's test folder). `None` when the user cancels.
pub async fn pick_folder(owner: RawHwnd, start: Option<String>) -> Result<Option<String>, String> {
    on_shell_thread(move || unsafe { show_folder_dialog(owner, start.as_deref()) }).await.map_err(|error| {
        eprintln!("markdown: the folder dialog failed: {error}");
        format!("The folder dialog could not be shown ({error}).")
    })
}

unsafe fn show_folder_dialog(owner: RawHwnd, start: Option<&str>) -> Result<Option<String>, String> {
    let failed = |error: windows::core::Error| error.message();
    let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }.map_err(failed)?;
    unsafe {
        let options = dialog.GetOptions().map_err(failed)?;
        dialog.SetOptions(options | FOS_PICKFOLDERS | FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR).map_err(failed)?;
        dialog.SetTitle(w!("Choose your notes folder")).map_err(failed)?;
        if let Some(start) = start {
            // Only a start: when the folder cannot be opened, the dialog opens where it would anyway.
            if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start), None) {
                let _ = dialog.SetFolder(&folder);
            }
        }
        let owner = (owner != 0).then_some(HWND(owner as *mut c_void));
        if let Err(error) = dialog.Show(owner) {
            return if error.code().0 as u32 == CANCELLED { Ok(None) } else { Err(failed(error)) };
        }
        let item = dialog.GetResult().map_err(failed)?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(failed)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0 as *const c_void));
        path.map(Some).map_err(|_| "the chosen path is not valid text".to_string())
    }
}

/// What a backup file's dialogs offer.
const BACKUP_FILTER_NAME: &str = "Tickpane backup";
const BACKUP_FILTER_SPEC: &str = "*.tickpane-backup.json;*.json";

/// The open dialog for a backup file; as `pick_file` otherwise.
pub async fn pick_backup_file(owner: RawHwnd) -> Result<Option<String>, String> {
    on_shell_thread(move || unsafe { show_backup_dialog(owner, None) }).await.map_err(dialog_failed)
}

/// The save dialog for a backup file, suggesting `default_name`. The path chosen, or `None` on cancel.
pub async fn save_backup_file(owner: RawHwnd, default_name: String) -> Result<Option<String>, String> {
    on_shell_thread(move || unsafe { show_backup_dialog(owner, Some(&default_name)) }).await.map_err(dialog_failed)
}

fn dialog_failed(error: String) -> String {
    eprintln!("backup: the file dialog failed: {error}");
    format!("The file dialog could not be shown ({error}).")
}

/// Opens (`save_as` is `None`) or saves. Only the text of the choice leaves.
unsafe fn show_backup_dialog(owner: RawHwnd, save_as: Option<&str>) -> Result<Option<String>, String> {
    let failed = |error: windows::core::Error| error.message();
    let dialog: IFileDialog = unsafe {
        match save_as {
            Some(_) => CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)
                .map_err(failed)?
                .cast()
                .map_err(failed)?,
            None => CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                .map_err(failed)?
                .cast()
                .map_err(failed)?,
        }
    };
    let filter_name = HSTRING::from(BACKUP_FILTER_NAME);
    let filter_spec = HSTRING::from(BACKUP_FILTER_SPEC);
    unsafe {
        let options = dialog.GetOptions().map_err(failed)?;
        let wanted = FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR;
        let wanted = if save_as.is_some() { wanted | FOS_OVERWRITEPROMPT } else { wanted | FOS_FILEMUSTEXIST };
        dialog.SetOptions(options | wanted).map_err(failed)?;
        let filters = [COMDLG_FILTERSPEC { pszName: PCWSTR(filter_name.as_ptr()), pszSpec: PCWSTR(filter_spec.as_ptr()) }];
        dialog.SetFileTypes(&filters).map_err(failed)?;
        match save_as {
            Some(name) => {
                dialog.SetTitle(w!("Back up Tickpane")).map_err(failed)?;
                dialog.SetFileName(&HSTRING::from(name)).map_err(failed)?;
                dialog.SetDefaultExtension(w!("json")).map_err(failed)?;
            }
            None => dialog.SetTitle(w!("Restore from a backup")).map_err(failed)?,
        }
        let owner = (owner != 0).then_some(HWND(owner as *mut c_void));
        if let Err(error) = dialog.Show(owner) {
            return if error.code().0 as u32 == CANCELLED { Ok(None) } else { Err(failed(error)) };
        }
        let item = dialog.GetResult().map_err(failed)?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(failed)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0 as *const c_void));
        path.map(Some).map_err(|_| "the chosen path is not valid text".to_string())
    }
}

/// Opens a folder in Explorer.
pub async fn open_folder(path: &Path) -> Result<(), String> {
    let mut folder: Vec<u16> = path.as_os_str().encode_wide().collect();
    folder.push(0);
    on_shell_thread(move || {
        let verb = win::wide("open");
        let result = unsafe {
            ShellExecuteW(null_mut(), verb.as_ptr(), folder.as_ptr(), null(), null(), SW_SHOWNORMAL)
        } as isize;
        if result > SHELL_EXECUTE_FAILED {
            Ok(())
        } else {
            Err(format!("Windows could not open the skins folder (error {result})."))
        }
    })
    .await
}

async fn on_shell_thread<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let com = unsafe { CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) };
        let result = work();
        // Only what succeeded is undone; a failure left nothing to undo.
        if com >= 0 {
            unsafe { CoUninitialize() };
        }
        result
    })
    .await
    .map_err(|error| error.to_string())?
}
