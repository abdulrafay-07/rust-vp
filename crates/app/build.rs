//! On Windows, puts the app icon into the .exe file itself, so that Explorer, the taskbar, "Open with" and
//! the installer's shortcuts show it (the window's own icon is set in `main.rs`).

fn main() {
    println!("cargo:rerun-if-changed=rust-vp.rc");
    println!("cargo:rerun-if-changed=../../assets/icon/rust-vp.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let result = embed_resource::compile("rust-vp.rc", embed_resource::NONE);
        // Where the build runs on a server (CI is set) a missing icon is a failure; on a developer PC
        // without the Windows resource compiler the program is still built, just without the icon.
        let outcome = if std::env::var_os("CI").is_some() { result.manifest_required() } else { result.manifest_optional() };
        if let Err(error) = outcome {
            println!("cargo:warning=the icon could not be put into the .exe: {error}");
            if std::env::var_os("CI").is_some() {
                std::process::exit(1);
            }
        }
    }
}
