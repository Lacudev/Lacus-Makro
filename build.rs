//! Squeezes assets/gui_points.json (5 MB of spaces) into what the program really needs, and packs the page into it.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=assets/gui_points.json");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.rc");
    let text = fs::read_to_string("assets/gui_points.json").expect("assets/gui_points.json");
    let v: serde_json::Value = serde_json::from_str(&text).expect("gui_points.json is not JSON");
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("gui_points.json");
    fs::write(out, serde_json::to_vec(&v).unwrap()).unwrap();
    println!("cargo:rerun-if-changed=assets/static");
    let root = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/static");
    let mut files = vec![];
    walk(&root, "", &mut files);
    files.sort();
    let rows: String = files.iter().map(|(rel, full)| format!("    ({rel:?}, include_bytes!({full:?})),\n")).collect();
    let text = format!("pub static FILES: [(&str, &[u8]); {}] = [\n{rows}];\n", files.len());
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("static.rs"), text).unwrap();
    bug_hook();
    embed_resource::compile("assets/icon.rc", embed_resource::NONE);
}

/// The webhook bug reports go to is not in the source: it is read from bug_webhook.txt next to the project folder (never in
/// it, so it can't be uploaded by accident) or from LACUS_BUG_WEBHOOK. Without one, reports are only saved on the PC.
fn bug_hook() {
    println!("cargo:rerun-if-env-changed=LACUS_BUG_WEBHOOK");
    let file = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("../bug_webhook.txt");
    if file.exists() {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    let link = env::var("LACUS_BUG_WEBHOOK").ok().or_else(|| fs::read_to_string(&file).ok()).unwrap_or_default();
    // same as mask() in bugreport.rs
    let hidden: Vec<u8> = link.trim().bytes().enumerate().map(|(i, b)| b ^ (i as u8).wrapping_mul(29) ^ 0xA7).collect();
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("bughook.rs"), format!("static HOOK: &[u8] = &{hidden:?};\n")).unwrap();
}

/// Every file of the page as (path in the address, path on disk).
fn walk(dir: &Path, at: &str, out: &mut Vec<(String, String)>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let name = format!("{at}{}", e.file_name().to_string_lossy());
        if e.path().is_dir() {
            println!("cargo:rerun-if-changed={}", e.path().display());
            walk(&e.path(), &format!("{name}/"), out);
        } else {
            println!("cargo:rerun-if-changed={}", e.path().display());
            out.push((name, e.path().display().to_string()));
        }
    }
}
