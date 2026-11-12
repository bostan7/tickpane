fn main() {
    // A debug build can have the addresses of stand-ins for the Todoist,
    // Notion and Google APIs built in (`MockAddresses` in src/source/mod.rs);
    // building again with another address, or none, must not reuse the old program.
    println!("cargo:rerun-if-env-changed=TICKPANE_BUILT_IN_API_BASE");
    println!("cargo:rerun-if-env-changed=TICKPANE_BUILT_IN_NOTION_API_BASE");
    println!("cargo:rerun-if-env-changed=TICKPANE_BUILT_IN_GOOGLE_API_BASE");
    tauri_build::build()
}
