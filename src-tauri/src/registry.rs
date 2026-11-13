//! Reading and writing values under the current user's part of the registry
//! (`HKEY_CURRENT_USER`), which needs no administrator rights.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_BINARY,
    RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
};

use crate::win;

/// A Windows error code.
pub type Code = u32;

/// The text of a value; `Ok(None)` when the key or the value is not there.
pub fn read_string(key: &str, name: &str) -> Result<Option<String>, Code> {
    // Not expanded: `%NAME%` parts stay as they are written, and the size Windows reports is exact.
    let Some(bytes) = read(HKEY_CURRENT_USER, key, name, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND)? else {
        return Ok(None);
    };
    Ok(Some(text_of(&bytes)))
}

/// The text of a value under `HKEY_LOCAL_MACHINE` (read only), for the
/// diagnostics report: the Windows version.
pub fn read_machine_string(key: &str, name: &str) -> Result<Option<String>, Code> {
    Ok(read(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_SZ | RRF_NOEXPAND)?.map(|bytes| text_of(&bytes)))
}

/// A number under `HKEY_LOCAL_MACHINE` (read only).
pub fn read_machine_number(key: &str, name: &str) -> Result<Option<u32>, Code> {
    let bytes = read(HKEY_LOCAL_MACHINE, key, name, RRF_RT_REG_DWORD)?;
    Ok(bytes.and_then(|bytes| bytes.get(..4).map(|four| u32::from_le_bytes([four[0], four[1], four[2], four[3]]))))
}

fn text_of(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
    let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

pub fn read_binary(key: &str, name: &str) -> Result<Option<Vec<u8>>, Code> {
    read(HKEY_CURRENT_USER, key, name, RRF_RT_REG_BINARY)
}

pub fn read_number(key: &str, name: &str) -> Result<Option<u32>, Code> {
    let bytes = read(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD)?;
    Ok(bytes.and_then(|bytes| bytes.get(..4).map(|four| u32::from_le_bytes([four[0], four[1], four[2], four[3]]))))
}

/// Sets a text value, creating the key if it is not there.
pub fn write_string(key: &str, name: &str, value: &str) -> Result<(), Code> {
    let (key, name, value) = (win::wide(key), win::wide(name), win::wide(value));
    let mut handle: HKEY = null_mut();
    let opened = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut handle,
            null_mut(),
        )
    };
    if opened != ERROR_SUCCESS {
        return Err(opened);
    }
    // The size is in bytes and takes in the terminating zero.
    let size = (value.len() * std::mem::size_of::<u16>()) as u32;
    let written = unsafe { RegSetValueExW(handle, name.as_ptr(), 0, REG_SZ, value.as_ptr().cast(), size) };
    unsafe {
        RegCloseKey(handle);
    }
    if written == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(written)
    }
}

/// Removes a value. One that is not there counts as removed.
pub fn delete_value(key: &str, name: &str) -> Result<(), Code> {
    let (key, name) = (win::wide(key), win::wide(name));
    let mut handle: HKEY = null_mut();
    match unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_SET_VALUE, &mut handle) } {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(()),
        code => return Err(code),
    }
    let deleted = unsafe { RegDeleteValueW(handle, name.as_ptr()) };
    unsafe {
        RegCloseKey(handle);
    }
    match deleted {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        code => Err(code),
    }
}

/// The bytes of a value of one of the given kinds; `Ok(None)` when the key or
/// the value is not there.
fn read(root: HKEY, key: &str, name: &str, kinds: u32) -> Result<Option<Vec<u8>>, Code> {
    let (key, name) = (win::wide(key), win::wide(name));
    let ask = |data: *mut u8, size: &mut u32| unsafe {
        RegGetValueW(root, key.as_ptr(), name.as_ptr(), kinds, null_mut(), data.cast(), size)
    };

    // Once for the size, once for the data.
    let mut size = 0u32;
    match ask(null_mut(), &mut size) {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(None),
        code => return Err(code),
    }
    let mut data = vec![0u8; size as usize];
    match ask(data.as_mut_ptr(), &mut size) {
        ERROR_SUCCESS => {
            data.truncate(size as usize);
            Ok(Some(data))
        }
        ERROR_FILE_NOT_FOUND => Ok(None),
        code => Err(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::RegDeleteKeyW;

    /// Uses the real registry, in a key of its own that it removes again.
    #[test]
    fn the_windows_version_can_be_read() {
        let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        assert!(read_machine_string(key, "ProductName").unwrap().is_some());
        assert!(read_machine_number(key, "UBR").unwrap().is_some());
        assert_eq!(read_machine_string(key, "No such value"), Ok(None));
    }

    #[test]
    fn a_value_round_trips_and_a_missing_one_is_not_an_error() {
        let parent = r"Software\Tickpane tests";
        let key = format!(r"{parent}\{}", std::process::id());
        let command = r#""C:\Users\Ștefan\Programs\tickpane.exe""#;

        assert_eq!(read_string(&key, "Entry"), Ok(None));
        assert_eq!(delete_value(&key, "Entry"), Ok(()));

        write_string(&key, "Entry", command).unwrap();
        assert_eq!(read_string(&key, "Entry").unwrap().as_deref(), Some(command));
        // Asked for as another kind of value, it is an error rather than nonsense.
        assert!(read_number(&key, "Entry").is_err());
        assert!(read_binary(&key, "Entry").is_err());
        assert_eq!(read_string(&key, "Other"), Ok(None));

        write_string(&key, "Entry", "replaced").unwrap();
        assert_eq!(read_string(&key, "Entry").unwrap().as_deref(), Some("replaced"));

        assert_eq!(delete_value(&key, "Entry"), Ok(()));
        assert_eq!(read_string(&key, "Entry"), Ok(None));
        assert_eq!(delete_value(&key, "Entry"), Ok(()));

        unsafe {
            RegDeleteKeyW(HKEY_CURRENT_USER, win::wide(&key).as_ptr());
            // Only goes if no other test run has a key in it.
            RegDeleteKeyW(HKEY_CURRENT_USER, win::wide(parent).as_ptr());
        }
    }
}
