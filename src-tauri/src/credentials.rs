//! Each source's secret (the Todoist API token, the Notion integration token)
//! is kept in Windows Credential Manager as a generic credential (Control
//! Panel > Credential Manager > Windows Credentials), one entry per source. It
//! is never written to a settings or cache file.
//!
//! The engine reaches Credential Manager through `SecretStore`, so that its
//! tests can use a store in memory and never touch the real entries.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND, FILETIME};
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
};

use crate::source::SourceKind;
use crate::win;

/// Where secrets are kept, by entry name. The errors are messages.
pub trait SecretStore: Send + Sync {
    /// `Ok(None)` when none has been saved.
    fn load(&self, target: &str) -> Result<Option<String>, String>;
    /// Replaces any earlier one.
    fn save(&self, target: &str, user: &str, secret: &str) -> Result<(), String>;
    /// Having none to remove counts as done.
    fn delete(&self, target: &str) -> Result<(), String>;
}

/// The entries `--remove-token` removes: every source's (the Google sign-in
/// is Google Tasks'), and the Google OAuth client, of the build's mode. It
/// does not revoke the Google sign-in: an uninstall goes without the network.
pub fn removal_targets(mock: bool) -> Vec<&'static str> {
    let mut targets: Vec<&'static str> = SourceKind::ALL.iter().map(|kind| kind.credential_target(mock)).collect();
    targets.push(crate::google::client_entry(mock));
    targets
}

/// Removes every entry in `targets`, going on past one that cannot be
/// removed. The error lists what could not be.
pub fn remove_all(store: &dyn SecretStore, targets: &[&str]) -> Result<(), Vec<String>> {
    let failed: Vec<String> = targets.iter().filter_map(|target| store.delete(target).err()).collect();
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed)
    }
}

/// Windows Credential Manager, for this Windows user on this PC.
pub struct CredentialManager;

impl SecretStore for CredentialManager {
    fn load(&self, target: &str) -> Result<Option<String>, String> {
        let target = win::wide(target);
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

    fn save(&self, target: &str, user: &str, secret: &str) -> Result<(), String> {
        let mut target = win::wide(target);
        let mut user = win::wide(user);
        let mut secret = secret.as_bytes().to_vec();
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

    fn delete(&self, target: &str) -> Result<(), String> {
        let target = win::wide(target);
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            let code = unsafe { GetLastError() };
            if code != ERROR_NOT_FOUND {
                return Err(format!("could not remove the token from Credential Manager (error {code})"));
            }
        }
        Ok(())
    }
}

/// Secrets in memory, for tests. Every save and delete is written down, so a
/// test can show that an entry was never touched.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryStore {
    state: std::sync::Mutex<MemoryState>,
}

#[cfg(test)]
#[derive(Default)]
struct MemoryState {
    /// By entry name: the user name and the secret.
    entries: std::collections::HashMap<String, (String, String)>,
    /// Entries that cannot be removed.
    stuck: std::collections::HashSet<String>,
    /// "save <entry>" and "delete <entry>", in order.
    log: Vec<String>,
}

#[cfg(test)]
impl MemoryStore {
    fn held(&self) -> std::sync::MutexGuard<'_, MemoryState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Puts a secret in place without it counting as a save.
    pub fn put(&self, target: &str, secret: &str) {
        self.held().entries.insert(target.to_string(), ("test".to_string(), secret.to_string()));
    }

    pub fn secret(&self, target: &str) -> Option<String> {
        self.held().entries.get(target).map(|(_, secret)| secret.clone())
    }

    pub fn user(&self, target: &str) -> Option<String> {
        self.held().entries.get(target).map(|(user, _)| user.clone())
    }

    pub fn stick(&self, target: &str) {
        self.held().stuck.insert(target.to_string());
    }

    /// What was saved and deleted, as "save <entry>" and "delete <entry>".
    pub fn log(&self) -> Vec<String> {
        self.held().log.clone()
    }
}

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn load(&self, target: &str) -> Result<Option<String>, String> {
        Ok(self.secret(target))
    }

    fn save(&self, target: &str, user: &str, secret: &str) -> Result<(), String> {
        let mut state = self.held();
        state.log.push(format!("save {target}"));
        state.entries.insert(target.to_string(), (user.to_string(), secret.to_string()));
        Ok(())
    }

    fn delete(&self, target: &str) -> Result<(), String> {
        let mut state = self.held();
        state.log.push(format!("delete {target}"));
        if state.stuck.contains(target) {
            return Err("could not remove the token from Credential Manager (error 5)".to_string());
        }
        state.entries.remove(target);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_the_tokens_takes_every_source_s_entry_of_the_build_s_mode() {
        assert_eq!(
            removal_targets(false),
            ["Tickpane: Todoist API token", "Tickpane: Notion integration token", "Tickpane: Google refresh token", "Tickpane: Google OAuth client"]
        );
        assert_eq!(
            removal_targets(true),
            [
                "Tickpane (mock API): Todoist API token",
                "Tickpane (mock API): Notion integration token",
                "Tickpane (mock API): Google refresh token",
                "Tickpane (mock API): Google OAuth client"
            ]
        );

        let store = MemoryStore::default();
        let targets = removal_targets(true);
        for (target, secret) in targets.iter().zip(["todoist-secret", "notion-secret", "google-sign-in", "google-client"]) {
            store.put(target, secret);
        }
        // An entry of the other mode is not this run's to remove.
        store.put("Tickpane: Todoist API token", "kept");
        store.put("Tickpane: Google OAuth client", "kept");
        assert_eq!(remove_all(&store, &targets), Ok(()));
        for target in &targets {
            assert_eq!(store.secret(target), None, "{target}");
        }
        assert_eq!(store.secret("Tickpane: Todoist API token").as_deref(), Some("kept"));
        assert_eq!(store.secret("Tickpane: Google OAuth client").as_deref(), Some("kept"));
        // With none saved any more, removing again is still a success.
        assert_eq!(remove_all(&store, &targets), Ok(()));
    }

    #[test]
    fn one_entry_that_cannot_be_removed_does_not_stop_the_other() {
        let store = MemoryStore::default();
        let targets = removal_targets(true);
        store.put(targets[0], "todoist-secret");
        store.put(targets[1], "notion-secret");
        store.stick(targets[0]);
        let failed = remove_all(&store, &targets).unwrap_err();
        assert_eq!(failed, ["could not remove the token from Credential Manager (error 5)"]);
        assert_eq!(store.secret(targets[1]), None);
        let expected: Vec<String> = targets.iter().map(|target| format!("delete {target}")).collect();
        assert_eq!(store.log(), expected);
    }
}
