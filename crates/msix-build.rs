//! Manifest of the path-launched members of the sparse package.

#[path = "exe-resource.rs"]
mod exe_resource;

use std::{env, fs, path::PathBuf};

pub fn resource(binary: &str, description: &str, source: &str, application: Option<&str>, ui_access: bool) {
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-env-changed=EXPLORUST_PACKAGE");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let mut manifest = fs::read_to_string(source).expect("read executable manifest");
    if let Some(application) = application
        && env::var("EXPLORUST_PACKAGE").as_deref() == Ok("1")
    {
        let binding = format!(
            r#"<msix xmlns="urn:schemas-microsoft-com:msix.v1" publisher="CN=explorust local code signing" packageName="explorust.shell" applicationId="{application}"/>"#,
        );
        manifest = manifest.replace("</assembly>", &format!("  {binding}\n</assembly>"));
        println!("cargo:rustc-env=EXPLORUST_PACKAGE_BUILD=1");
    }
    if ui_access {
        assert!(manifest.contains(r#"uiAccess="false""#));
        manifest = manifest.replace(r#"uiAccess="false""#, r#"uiAccess="true""#);
    }
    fs::write(out.join(format!("{binary}.manifest")), manifest).expect("write executable manifest");
    let line = format!("1 24 \"{binary}.manifest\"\n");
    exe_resource::embed(binary, description, "explorust-small.ico", &line);
}
