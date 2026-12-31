//! What Windows shows of a program, in Task Manager first: its icon, its name and its version.

use std::{env, fs, path::Path, process::Command};

/// Links into `binary` an icon of the settings crate, a version block that names the program
/// `description`, and the `extra` lines of resource script, whose files are looked for in `OUT_DIR`.
/// `explorust-small.ico` holds the sizes of a list, a quarter of `explorust.ico` in bytes.
pub fn embed(binary: &str, description: &str, icon: &str, extra: &str) {
    let source = format!("../settings/res/{icon}");
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-env-changed=WINDRES");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let numbers = version.replace('.', ",");
    let out = env::var_os("OUT_DIR").expect("OUT_DIR");
    let out = Path::new(&out);
    fs::copy(&source, out.join(icon)).expect("copy the icon");
    let script = format!(
        r#"{extra}1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILETYPE 1
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "ProductName", "explorust"
            VALUE "FileDescription", "{description}"
            VALUE "OriginalFilename", "{binary}.exe"
            VALUE "FileVersion", "{version}"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );
    fs::write(out.join(format!("{binary}.rc")), script).expect("write the resource script");
    let object = out.join(format!("{binary}.o"));
    let windres = env::var_os("WINDRES").unwrap_or_else(|| "x86_64-w64-mingw32-windres".into());
    let status = Command::new(windres)
        .current_dir(out)
        .args(["-i", &format!("{binary}.rc"), "-O", "coff", "-o"])
        .arg(&object)
        .status()
        .expect("start windres");
    assert!(status.success(), "could not embed the resources of {binary}");
    println!("cargo:rustc-link-arg-bin={binary}={}", object.display());
}
