//! Embeds `res/explorust-notify.manifest` in explorust-notify.exe only (assembly identity; the
//! package identity comes from activating it through its AUMID, see `src/win/helper.rs`).

#[path = "../exe-resource.rs"]
mod exe_resource;

fn main() {
    let manifest = "explorust-notify.manifest";
    println!("cargo:rerun-if-changed=res/{manifest}");
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    std::fs::copy(format!("res/{manifest}"), format!("{out}/{manifest}")).expect("copy the manifest");
    let line = format!("1 24 \"{manifest}\"\n");
    exe_resource::embed("explorust-notify", "explorust notifications", "explorust-small.ico", &line);
}
