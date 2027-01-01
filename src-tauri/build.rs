fn main() {
    // The DLLs this program names are looked for in the Windows system folder only, never
    // next to the exe: a DLL someone else dropped there must not be loaded in place of a
    // system one.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    println!("cargo:rerun-if-changed=release.manifest");
    let mut windows = tauri_build::WindowsAttributes::new();
    // The game and its starter run with administrator rights. An app without them could neither
    // start them without a question of Windows each time, nor bring their windows to the front.
    // A build for working on the app does without, so that it starts from any terminal.
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        windows = windows.app_manifest(include_str!("release.manifest"));
    }
    let attributes = tauri_build::Attributes::new().windows_attributes(windows);
    tauri_build::try_build(attributes).expect("the build of the app could not be set up");
}
