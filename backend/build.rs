//! frontend/dist の中身を実行ファイルに埋め込む（exe 1つで UI まで配信できるようにする）。
//! dist が無い場合は「フロントエンドをビルドしてください」という案内ページを埋め込む。
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, base, out);
        } else if let Ok(rel) = p.strip_prefix(base) {
            out.push((rel.to_string_lossy().replace('\\', "/"), p));
        }
    }
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist = manifest.join("../frontend/dist");
    println!("cargo:rerun-if-changed=../frontend/dist");
    println!("cargo:rerun-if-changed=build.rs");

    let mut files = Vec::new();
    walk(&dist, &dist, &mut files);
    files.sort();
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let mut code = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    if files.iter().any(|(n, _)| n == "index.html") {
        for (name, path) in &files {
            println!("cargo:rerun-if-changed={}", path.display());
            code.push_str(&format!("    ({name:?}, include_bytes!({:?})),\n", path.canonicalize().unwrap()));
        }
    } else {
        let placeholder = out_dir.join("placeholder.html");
        fs::write(
            &placeholder,
            "<!doctype html><meta charset=utf-8><title>現場OS</title><body style=\"font-family:sans-serif;padding:40px\">\
             <h1>現場OS</h1><p>画面（frontend）がビルドされていません。<code>cd frontend &amp;&amp; npm install &amp;&amp; npm run build</code> を実行してから、もう一度 <code>cargo build</code> してください。</p>",
        )
        .unwrap();
        code.push_str(&format!("    (\"index.html\", include_bytes!({:?})),\n", placeholder));
    }
    code.push_str("];\n");
    fs::write(out_dir.join("embedded.rs"), code).unwrap();
}
