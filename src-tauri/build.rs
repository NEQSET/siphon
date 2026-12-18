fn main() {
    // The icon is compiled into the .exe by this build script. Without
    // this line a changed icon file does not trigger a rebuild, and the
    // app keeps its old icon.
    println!("cargo:rerun-if-changed=icons/icon.ico");
    tauri_build::build()
}
