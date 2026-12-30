//! Embeds the manifest (the installer asks Windows for administrator rights at launch) and the
//! payload: every file of `EXPLORUST_PAYLOAD` (a folder `tools/package.sh` fills with the release
//! build), packed in one LZMA stream so that the code the programs share is stored once. Without that
//! variable the payload is empty and the installer says so.

use lzma_rust2::filter::bcj::BcjWriter;
use lzma_rust2::{LzmaOptions, LzmaWriter};
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=res/app.rc");
    println!("cargo:rerun-if-changed=res/app.manifest");
    println!("cargo:rerun-if-changed=../settings/res/explorust.ico");
    println!("cargo:rerun-if-env-changed=EXPLORUST_PAYLOAD");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let mut files = String::new();
    let mut raw = Vec::new();
    if let Ok(dir) = std::env::var("EXPLORUST_PAYLOAD") {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("EXPLORUST_PAYLOAD is not a folder")
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        paths.sort();
        for p in paths {
            println!("cargo:rerun-if-changed={}", p.display());
            let bytes = std::fs::read(&p).expect("read a payload file");
            files.push_str(&format!("    ({:?}, {}),\n", p.file_name().unwrap().to_string_lossy(), bytes.len()));
            raw.extend_from_slice(&bytes);
        }
    }
    let (packed, props, dict) = pack(&raw);
    std::fs::write(out_dir.join("payload.lzma"), packed).expect("write payload.lzma");
    let source = format!(
        "/// Name and size of each file, in the order of the stream.\npub const FILES: &[(&str, usize)] = &[\n{files}];\n\
         const PROPS: u8 = {props};\nconst DICT: u32 = {dict};\n\
         const PACKED: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/payload.lzma\"));\n"
    );
    std::fs::write(out_dir.join("payload.rs"), source).expect("write payload.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("res");
    let out = out_dir.join("app-manifest.o");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into());
    let ok = Command::new(&windres)
        .current_dir(&dir)
        .arg(format!("-DVER_MAJOR={}", env!("CARGO_PKG_VERSION_MAJOR")))
        .arg(format!("-DVER_MINOR={}", env!("CARGO_PKG_VERSION_MINOR")))
        .arg(format!("-DVER_PATCH={}", env!("CARGO_PKG_VERSION_PATCH")))
        .args(["-i", "app.rc", "-O", "coff", "-o"])
        .arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        println!("cargo:rustc-link-arg-bins={}", out.display());
    } else {
        panic!("windres failed to embed the installer manifest and version");
    }
}

/// One raw LZMA stream with x86 call targets made absolute, and what its reader must know. The
/// dictionary spans the whole payload: each program finds the code it shares with the others.
fn pack(raw: &[u8]) -> (Vec<u8>, u8, u32) {
    let mut options = LzmaOptions::with_preset(9);
    options.nice_len = LzmaOptions::NICE_LEN_MAX;
    options.depth_limit = 512;
    options.dict_size = (raw.len() as u32).max(1 << 16).next_multiple_of(1 << 16);
    let writer = LzmaWriter::new_no_header(Vec::new(), &options, false).expect("LZMA options");
    let mut filter = BcjWriter::new_x86(writer, 0);
    filter.write_all(raw).expect("compress the payload");
    let packed = filter.finish().and_then(|w| w.finish()).expect("finish the payload");
    (packed, options.get_props(), options.dict_size)
}
