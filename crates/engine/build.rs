// embeds every assets/icons/*.svg as ICONS, a (file stem, svg text) list
use std::{env, fs, path::PathBuf};

fn main() {
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../assets/icons");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("assets/icons is missing")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "svg"))
        .collect();
    files.sort();
    let mut out = String::from("pub const ICONS: &[(&str, &str)] = &[\n");
    for f in files {
        let stem = f.file_stem().unwrap().to_str().unwrap();
        let path = f.canonicalize().unwrap();
        out += &format!("    ({stem:?}, include_str!({:?})),\n", path.to_str().unwrap());
    }
    out += "];\n";
    fs::write(PathBuf::from(env::var("OUT_DIR").unwrap()).join("icons.rs"), out).unwrap();
}
