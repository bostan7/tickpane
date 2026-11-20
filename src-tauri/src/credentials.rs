//! Each source's secret (the Todoist API token, the Notion integration token)
//! is kept in Windows Credential Manager as a generic credential (Control
//! Panel > Credential Manager > Windows Credentials), one entry per source. It
//! is never written to a settings or cache file.
//!
//! The engine reaches Credential Manager through `SecretStore`, so that its
//! tests can use a store in memory and never touch the real entries.
//!
//! The Markdown notes' "secret" is the folder's path, which is no secret: it
//! is kept by `LocalStore`, in a file of the config folder, under the same
//! kind of entry name.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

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
/// is Google Tasks', the Microsoft sign-in Microsoft To Do's), the Google
/// OAuth client and the Microsoft app registration, of the build's mode. It
/// does not revoke the Google sign-in: an uninstall goes without the network.
/// The Markdown notes' folder is not in Credential Manager (`LocalStore`):
/// "Delete the application data" removes the file it is in.
pub fn removal_targets(mock: bool) -> Vec<&'static str> {
    let mut targets: Vec<&'static str> =
        SourceKind::ALL.iter().filter(|kind| !kind.keeps_secret_locally()).map(|kind| kind.credential_target(mock)).collect();
    targets.push(crate::google::client_entry(mock));
    targets.push(crate::microsoft::client_entry(mock));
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

/// What a source keeps that it needs as it needs a secret, but that is no
/// secret (the Markdown notes' folder): in `local-sources.json` in the config
/// folder, beside the settings (a test run and a test identity have their own
/// config folder). Credential Manager would be a lie about what it is.
///
/// Read once and then held in memory; every save and delete writes the whole
/// file through a temporary file, so a crash leaves the old file or the new
/// one. A file that cannot be read counts as empty. The values are never
/// logged or put into a message.
pub struct LocalStore {
    path: PathBuf,
    entries: Mutex<Option<BTreeMap<String, LocalEntry>>>,
}

/// The file's shape: `{ "version": 1, "entries": { "<entry name>": { "user": …, "value": … } } }`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct LocalFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: BTreeMap<String, LocalEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct LocalEntry {
    #[serde(default)]
    user: String,
    value: String,
}

/// The name of the file in the config folder.
pub const LOCAL_FILE: &str = "local-sources.json";

impl LocalStore {
    pub fn new(path: PathBuf) -> LocalStore {
        LocalStore { path, entries: Mutex::new(None) }
    }

    /// The entries, read from the file the first time.
    fn held(&self) -> MutexGuard<'_, Option<BTreeMap<String, LocalEntry>>> {
        let mut held = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if held.is_none() {
            *held = Some(read_local(&self.path));
        }
        held
    }

    fn write(&self, entries: &BTreeMap<String, LocalEntry>) -> Result<(), String> {
        let failed = |error: std::io::Error| format!("could not save {LOCAL_FILE} ({:?})", error.kind());
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
        }
        if entries.is_empty() {
            return match fs::remove_file(&self.path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(failed(error)),
                _ => Ok(()),
            };
        }
        let file = LocalFile { version: 1, entries: entries.clone() };
        let text = serde_json::to_string_pretty(&file).map_err(|_| format!("could not save {LOCAL_FILE}"))?;
        let temporary = self.path.with_extension("json.tmp");
        // Written whole and flushed to the disk before it takes the file's place.
        let written = (|| -> std::io::Result<()> {
            let mut out = fs::File::create(&temporary)?;
            std::io::Write::write_all(&mut out, text.as_bytes())?;
            out.sync_all()?;
            drop(out);
            fs::rename(&temporary, &self.path)
        })();
        written.map_err(|error| {
            let _ = fs::remove_file(&temporary);
            failed(error)
        })
    }
}

/// The entries of the file; none when there is no file or it cannot be read
/// (said in the log by its kind only, never with a path or a value).
fn read_local(path: &Path) -> BTreeMap<String, LocalEntry> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return BTreeMap::new(),
        Err(error) => {
            crate::diagnostics::warn("credentials", &format!("{LOCAL_FILE} could not be read ({:?}); it counts as empty", error.kind()));
            return BTreeMap::new();
        }
    };
    match serde_json::from_str::<LocalFile>(text.trim_start_matches('\u{feff}')) {
        Ok(file) => file.entries,
        Err(error) => {
            crate::diagnostics::warn("credentials", &format!("{LOCAL_FILE} could not be read as JSON ({:?}); it counts as empty", error.classify()));
            BTreeMap::new()
        }
    }
}

impl SecretStore for LocalStore {
    fn load(&self, target: &str) -> Result<Option<String>, String> {
        Ok(self.held().as_ref().and_then(|entries| entries.get(target)).map(|entry| entry.value.clone()))
    }

    fn save(&self, target: &str, user: &str, secret: &str) -> Result<(), String> {
        let mut held = self.held();
        let mut entries = held.clone().unwrap_or_default();
        entries.insert(target.to_string(), LocalEntry { user: user.to_string(), value: secret.to_string() });
        self.write(&entries)?;
        *held = Some(entries);
        Ok(())
    }

    fn delete(&self, target: &str) -> Result<(), String> {
        let mut held = self.held();
        let mut entries = held.clone().unwrap_or_default();
        if entries.remove(target).is_none() {
            return Ok(());
        }
        self.write(&entries)?;
        *held = Some(entries);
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
    /// Every save fails, as Credential Manager may.
    saves_fail: bool,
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

    /// From now on every save fails (`true`), or works again (`false`).
    pub fn fail_saves(&self, fail: bool) {
        self.held().saves_fail = fail;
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
        if state.saves_fail {
            return Err("could not save the token to Credential Manager (error 1312)".to_string());
        }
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
            [
                "Tickpane: Todoist API token",
                "Tickpane: Notion integration token",
                "Tickpane: Google refresh token",
                "Tickpane: Microsoft refresh token",
                "Tickpane: Google OAuth client",
                "Tickpane: Microsoft app registration"
            ]
        );
        assert_eq!(
            removal_targets(true),
            [
                "Tickpane (mock API): Todoist API token",
                "Tickpane (mock API): Notion integration token",
                "Tickpane (mock API): Google refresh token",
                "Tickpane (mock API): Microsoft refresh token",
                "Tickpane (mock API): Google OAuth client",
                "Tickpane (mock API): Microsoft app registration"
            ]
        );

        let store = MemoryStore::default();
        let targets = removal_targets(true);
        for (target, secret) in
            targets.iter().zip(["todoist-secret", "notion-secret", "google-sign-in", "microsoft-sign-in", "google-client", "microsoft-registration"])
        {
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
    fn the_notes_folder_is_kept_in_a_file_beside_the_settings_and_never_in_credential_manager() {
        // `--remove-token` never touches it: it is not in Credential Manager.
        let markdown = SourceKind::Markdown.credential_target(true);
        assert!(!removal_targets(true).contains(&markdown));
        assert!(!removal_targets(false).contains(&SourceKind::Markdown.credential_target(false)));

        let folder = std::env::temp_dir().join(format!("tickpane-local-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let path = folder.join(LOCAL_FILE);
        let store = LocalStore::new(path.clone());
        assert_eq!(store.load(markdown), Ok(None));
        store.save(markdown, "Markdown", r"D:\Notes\Vault").unwrap();
        assert_eq!(store.load(markdown).unwrap().as_deref(), Some(r"D:\Notes\Vault"));
        // Another start reads it back from the file.
        let again = LocalStore::new(path.clone());
        assert_eq!(again.load(markdown).unwrap().as_deref(), Some(r"D:\Notes\Vault"));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""version": 1"#) && text.contains(r#""user": "Markdown""#), "{text}");
        assert!(!folder.join("local-sources.json.tmp").exists());
        // Deleting the last entry removes the file; deleting again is fine.
        again.delete(markdown).unwrap();
        assert!(!path.exists());
        again.delete(markdown).unwrap();
        assert_eq!(again.load(markdown), Ok(None));
        // A file that cannot be read counts as empty, and a save puts a good one in its place.
        fs::write(&path, "{ not json").unwrap();
        let broken = LocalStore::new(path.clone());
        assert_eq!(broken.load(markdown), Ok(None));
        broken.save(markdown, "Markdown", r"D:\Other").unwrap();
        assert_eq!(LocalStore::new(path.clone()).load(markdown).unwrap().as_deref(), Some(r"D:\Other"));
        // A save that cannot take the file's place leaves no temporary file behind.
        let blocked = folder.join("blocked");
        fs::create_dir_all(blocked.join(LOCAL_FILE)).unwrap();
        let store = LocalStore::new(blocked.join(LOCAL_FILE));
        assert!(store.save(markdown, "Markdown", r"D:\Other").is_err());
        assert!(!blocked.join("local-sources.json.tmp").exists());
        let _ = fs::remove_dir_all(&folder);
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
