use std::path::Path;

fn main() {
    // A debug build can have the addresses of stand-ins for the Todoist,
    // Notion, Google and Microsoft APIs built in (`MockAddresses` in
    // src/source/mod.rs); building again with another address, or none, must
    // not reuse the old program.
    println!("cargo:rerun-if-env-changed=TICKPANE_BUILT_IN_API_BASE");
    println!("cargo:rerun-if-env-changed=TICKPANE_BUILT_IN_NOTION_API_BASE");
    println!("cargo:rerun-if-env-changed=TICKPANE_BUILT_IN_GOOGLE_API_BASE");
    println!("cargo:rerun-if-env-changed=TICKPANE_BUILT_IN_MICROSOFT_API_BASE");
    // The same for a stand-in for GitHub's release downloads, and the public
    // half of a test key for its updates (src/updates.rs).
    println!("cargo:rerun-if-env-changed=TICKPANE_BUILT_IN_UPDATE_BASE");
    println!("cargo:rerun-if-env-changed=TICKPANE_BUILT_IN_UPDATE_PUBKEY");
    // A debug build's test identity (src/identity.rs), the same for every
    // build of this checkout unless TICKPANE_TEST_IDENTITY says otherwise.
    println!("cargo:rerun-if-env-changed=TICKPANE_TEST_IDENTITY");
    println!("cargo:rustc-env=TICKPANE_IDENTITY_NAME={}", test_identity());
    make_notices_folder();
    tauri_build::build()
}

/// Setup installs what is in target/notices (bundle.resources in
/// tauri.conf.json): the third-party notices that `tauri build` writes there
/// first (tools/third-party-notices.mjs). tauri_build stops on a resource
/// folder that does not exist but passes over an empty one, so builds that do
/// not write the notices (`cargo test`, `tauri dev`) get the folder empty.
fn make_notices_folder() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let folder = Path::new(&manifest).join("target").join("notices");
    if let Err(e) = std::fs::create_dir_all(&folder) {
        println!("cargo:warning=could not make target/notices for the third-party notices: {e}");
    }
}

/// The name of a debug build's test identity, as given (src/identity.rs
/// writes it plainly): what TICKPANE_TEST_IDENTITY holds, if it is set, else
/// the checkout's, which is "main" for the main checkout and the folder's name
/// for a git worktree (whose `.git` is a file, not a folder). Empty for a
/// release build and for `off`.
fn test_identity() -> String {
    if std::env::var("PROFILE").as_deref() != Ok("debug") {
        return String::new();
    }
    if let Ok(name) = std::env::var("TICKPANE_TEST_IDENTITY") {
        return if name.trim().eq_ignore_ascii_case("off") { String::new() } else { name.replace(['\r', '\n'], " ") };
    }
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    match Path::new(&manifest).parent() {
        Some(checkout) if checkout.join(".git").is_file() => checkout
            .file_name()
            .map(|name| name.to_string_lossy().replace(['\r', '\n'], " "))
            .unwrap_or_else(|| "worktree".to_string()),
        _ => "main".to_string(),
    }
}
