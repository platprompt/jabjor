//! Interface language: English unless Thai is chosen. The choice is one small file that all three programs read.
use std::{fs, sync::atomic::{AtomicBool, Ordering::Relaxed}};

static THAI: AtomicBool = AtomicBool::new(false);

fn file() -> std::path::PathBuf {
    crate::settings::app_dir().join("language")
}
/// Pick the text for the language in use.
pub fn tr(english: &'static str, thai: &'static str) -> &'static str {
    if thai_on() { thai } else { english }
}
pub fn thai_on() -> bool {
    THAI.load(Relaxed)
}
/// Read the choice again; another of the programs may have changed it. True when it changed.
pub fn reload() -> bool {
    let thai = fs::read_to_string(file()).is_ok_and(|s| s.trim() == "th");
    THAI.swap(thai, Relaxed) != thai
}
/// Change the language without saving the choice.
pub fn show(thai: bool) {
    THAI.store(thai, Relaxed);
}
pub fn choose(thai: bool) {
    show(thai);
    let _ = fs::create_dir_all(crate::settings::app_dir());
    if let Err(e) = fs::write(file(), if thai { "th" } else { "en" }) {
        crate::log::write(&format!("language not saved: {e}"));
    }
}
