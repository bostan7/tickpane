//! The Todoist API token is kept in Windows Credential Manager as a generic
//! credential (Control Panel > Credential Manager > Windows Credentials). It is
//! never written to a settings or cache file.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND, FILETIME};
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
};

use crate::todoist;
use crate::win;

/// The name the entry has in Credential Manager.
pub fn target_name() -> &'static str {
    if todoist::uses_mock_api() {
        // Test runs against a mock API never touch the real token.
        "Tickpane (mock API): Todoist API token"
    } else {
        "Tickpane: Todoist API token"
    }
}

/// Reads the saved token; `Ok(None)` when none has been saved.
pub fn load() -> Result<Option<String>, String> {
    let target = win::wide(target_name());
    let mut credential: *mut CREDENTIALW = null_mut();
    unsafe {
        if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) == 0 {
            let code = GetLastError();
            return if code == ERROR_NOT_FOUND {
                Ok(None)
            } else {
                Err(format!("could not read the token from Credential Manager (error {code})"))
            };
        }
        let secret =
            std::slice::from_raw_parts((*credential).CredentialBlob, (*credential).CredentialBlobSize as usize)
                .to_vec();
        CredFree(credential as *const c_void);
        String::from_utf8(secret).map(Some).map_err(|_| "the saved token is not readable text".to_string())
    }
}

/// Saves the token for this Windows user on this PC, replacing any earlier one.
pub fn save(token: &str) -> Result<(), String> {
    let mut target = win::wide(target_name());
    let mut user = win::wide("Todoist");
    let mut secret = token.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Flags: 0,
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        Comment: null_mut(),
        LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 },
        CredentialBlobSize: secret.len() as u32,
        CredentialBlob: secret.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: null_mut(),
        TargetAlias: null_mut(),
        UserName: user.as_mut_ptr(),
    };
    if unsafe { CredWriteW(&credential, 0) } == 0 {
        let code = unsafe { GetLastError() };
        return Err(format!("could not save the token to Credential Manager (error {code})"));
    }
    Ok(())
}

/// Removes the saved token, for when the account is disconnected. Having none
/// to remove counts as done.
pub fn delete() -> Result<(), String> {
    let target = win::wide(target_name());
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        let code = unsafe { GetLastError() };
        if code != ERROR_NOT_FOUND {
            return Err(format!("could not remove the token from Credential Manager (error {code})"));
        }
    }
    Ok(())
}
