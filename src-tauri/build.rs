fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Tauri does not watch the icon: the program would keep the old one.
    println!("cargo::rerun-if-changed=icons/icon.ico");
    let mut windows = tauri_build::WindowsAttributes::new();
    // Reading a raw volume needs administrator rights. Debug builds go without,
    // so that `tauri dev` starts from a normal terminal; they can open images.
    if std::env::var("PROFILE")? == "release" {
        windows = windows.app_manifest(include_str!("admin.manifest"));
    }
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))?;
    Ok(())
}
