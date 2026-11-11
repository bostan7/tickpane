fn main() {
    // A debug build can have the address of a stand-in for the Todoist API
    // built in (`mock_base` in src/todoist.rs); building again with another
    // address, or none, must not reuse the old program.
    println!("cargo:rerun-if-env-changed=TICKPANE_BUILT_IN_API_BASE");
    tauri_build::build()
}
