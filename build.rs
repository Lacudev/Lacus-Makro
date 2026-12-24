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
    embed_resource::compile("assets/icon.rc", embed_resource::NONE);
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
