use std::{fs, io::Write};

/// Append a line to log.txt. The file restarts once it passes 1 MB.
pub fn write(msg: &str) {
    let p = crate::settings::app_dir().join("log.txt");
    if fs::metadata(&p).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = fs::rename(&p, p.with_extension("old.txt"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) {
        let exe = std::env::current_exe().ok();
        let exe = exe.as_ref().and_then(|e| e.file_stem()).map(|s| s.to_string_lossy()).unwrap_or_default();
        let _ = writeln!(f, "{} {exe} {msg}", crate::store::stamp());
    }
}

pub fn catch_panics() {
    std::panic::set_hook(Box::new(|i| write(&format!("PANIC {i}"))));
}
