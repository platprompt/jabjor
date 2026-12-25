//! Icon, and the files to install. With JAB_PAYLOAD naming a folder, every file in it is packed into the
//! program and it installs them. Without, the same program is the uninstaller.
#[path = "../../build_icon.rs"]
mod icon;

fn main() {
    icon::main();
    println!("cargo:rerun-if-env-changed=JAB_PAYLOAD");
    let mut list = String::new();
    if let Some(dir) = std::env::var_os("JAB_PAYLOAD") {
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        assert!(!files.is_empty(), "JAB_PAYLOAD is an empty folder");
        for p in files {
            println!("cargo:rerun-if-changed={}", p.display());
            list += &format!("({:?}, include_bytes!({:?})),", p.file_name().unwrap().to_str().unwrap(), p);
        }
    }
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("payload.rs");
    std::fs::write(out, format!("&[{list}]")).unwrap();
}
