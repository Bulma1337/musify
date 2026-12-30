//! Icon and version information of `musify.exe`. The manifest comes with gpui.

use std::path::Path;
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let icon = root.join("packaging/windows/icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());

    let version = env!("CARGO_PKG_VERSION");
    let part = |name: &str| env::var(name).unwrap_or_else(|_| "0".into());
    let numbers = [
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH"),
        "0".into(),
    ]
    .join(",");
    // The toolkit takes the window's icon from number 1.
    let resource = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
{{
  BLOCK "StringFileInfo"
  {{
    BLOCK "040904b0"
    {{
      VALUE "CompanyName", "Musify contributors"
      VALUE "FileDescription", "Musify"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "musify"
      VALUE "LegalCopyright", "© 2026 Bulma1337"
      VALUE "OriginalFilename", "musify.exe"
      VALUE "ProductName", "Musify"
      VALUE "ProductVersion", "{version}"
    }}
  }}
  BLOCK "VarFileInfo"
  {{
    VALUE "Translation", 0x409, 1200
  }}
}}
"#,
        icon = icon.display().to_string().replace('\\', "/"),
    );
    let out = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let file = Path::new(&out).join("musify.rc");
    fs::write(&file, resource).expect("the build folder can be written");
    embed_resource::compile(&file, embed_resource::NONE)
        .manifest_optional()
        .expect("the resources of the program can be compiled");
}
