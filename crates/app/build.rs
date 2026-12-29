use std::env::var;

fn main() {
    println!("cargo:rerun-if-changed=assets/logo.ico");
    println!("cargo:rerun-if-env-changed=JIRST_RELEASE");
    if var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let file = format!("{}/jirst.rc", var("OUT_DIR").unwrap());
        std::fs::write(&file, resources()).unwrap();
        embed_resource::compile(file, embed_resource::NONE)
            .manifest_required()
            .unwrap();
        // Text from Jira can be nested deep, and 1 MB is what a program gets by itself.
        println!("cargo:rustc-link-arg-bins=/STACK:{}", 8 * 1024 * 1024);
    }
}

/// The icon and the name of the program. Without a name, Windows only knows it as jirst.exe.
fn resources() -> String {
    // The same as `session::NAME`.
    let name = match var("JIRST_RELEASE") {
        Ok(_) => "Jirst",
        Err(_) => "Jirst Dev",
    };
    let version = var("CARGO_PKG_VERSION").unwrap();
    let numbers = format!("{},0", version.replace('.', ","));
    let assets = var("CARGO_MANIFEST_DIR").unwrap().replace('\\', "/") + "/assets";
    // Windows shows icon 1 for the file and the window. GPUI looks for that number too.
    format!(
        r#"1 ICON "{assets}/logo.ico"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Jirst"
      VALUE "FileDescription", "{name}"
      VALUE "FileVersion", "{version}"
      VALUE "OriginalFilename", "jirst.exe"
      VALUE "ProductName", "{name}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}
