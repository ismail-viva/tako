//! Puts Tako's icon and version into the Windows program. Nothing to do elsewhere.

use std::path::PathBuf;
use std::{env, fs, io};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../packaging/icons/tako.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return Ok(());
    }
    let var = |name: &str| env::var(name).map_err(io::Error::other);
    let icon = PathBuf::from(var("CARGO_MANIFEST_DIR")?).join("../../packaging/icons/tako.ico");
    let version = var("CARGO_PKG_VERSION")?;
    let [major, minor, patch] = ["MAJOR", "MINOR", "PATCH"].map(|part| {
        env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap_or_else(|_| "0".to_owned())
    });
    // GPUI shows icon 1 on the window and the taskbar.
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "Tako"
      VALUE "ProductName", "Tako"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon.display().to_string().replace('\\', "/"),
    );
    let file = PathBuf::from(var("OUT_DIR")?).join("tako.rc");
    fs::write(&file, rc)?;
    embed_resource::compile(&file, embed_resource::NONE)
        .manifest_required()
        .map_err(io::Error::other)
}
