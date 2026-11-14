//! Folders the unit tests make their notes in: under the checkout's
//! git-ignored `.tickpane-test\unit`, one per test and run, removed when the
//! test ends. Never anywhere else: the user's own notes are not touched.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// The folder all unit-test vaults go in.
pub fn unit_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(".tickpane-test").join("unit")
}

pub struct TestDir {
    path: PathBuf,
}

impl TestDir {
    /// `<checkout>\.tickpane-test\unit\<name>-<pid>-<n>`, made empty.
    pub fn new(name: &str) -> TestDir {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = unit_root().join(format!("{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        // Without `..` in it, so that paths compare as Windows writes them.
        let path = std::path::absolute(&path).unwrap();
        TestDir { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes a file under the folder (its folders made first); returns its path.
    pub fn write(&self, relative: &str, text: &str) -> PathBuf {
        self.write_bytes(relative, text.as_bytes())
    }

    pub fn write_bytes(&self, relative: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path.join(relative.replace('/', "\\"));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, bytes).unwrap();
        path
    }

}

impl Drop for TestDir {
    fn drop(&mut self) {
        // A read-only file would stop the removal.
        clear_read_only(&self.path);
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn clear_read_only(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            clear_read_only(&entry.path());
        } else if let Ok(metadata) = entry.metadata() {
            let mut permissions = metadata.permissions();
            if permissions.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                let _ = fs::set_permissions(entry.path(), permissions);
            }
        }
    }
}
