//! What installing and removing do, without any window. Everything belongs to the current user:
//! no administrator rights, nothing outside the chosen folder, the shortcuts and two registry places.
use jab_core::{lang, settings, win, APP_NAME, TITLE, CLASS_CAPTURE, CLASS_EDITOR, CLASS_RECORDER, MSG_REC_STOP, MSG_TRIGGER};
use std::{ffi::c_void, fs, io, path::{Path, PathBuf}, process::Command, thread::sleep, time::{Duration, Instant}};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        System::{Com::*, Registry::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub const FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/payload.rs"));
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MAIN: &str = "jabjor.exe";
const EDITOR: &str = "jabjor-editor.exe";
const REMOVER: &str = "jabjor-uninstall.exe";
/// Every file any version has installed. Only these are ever deleted.
const KNOWN: [&str; 5] = [MAIN, EDITOR, "jabjor-recorder.exe", "licenses.txt", REMOVER];
/// What the programs keep in their own settings folder.
const SETTINGS: [&str; 6] = ["settings.json", "editor.json", "language", "theme", "log.txt", "log.old.txt"];
const TRIGGER_QUIT: usize = 8;
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APP_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\jabjor");

#[derive(Clone, Debug)]
pub struct Plan {
    pub dir: PathBuf,
    pub startup: bool,
    pub desktop: bool,
    /// Removing only: forget the settings too. Pictures and videos are never touched.
    pub settings: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fault {
    Running,
    Folder,
    Other,
}

fn known_folder(id: &GUID) -> PathBuf {
    unsafe {
        SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)
            .map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                s.into()
            })
            .unwrap_or_default()
    }
}
pub fn default_dir() -> PathBuf {
    known_folder(&FOLDERID_LocalAppData).join("Programs").join(APP_NAME)
}
/// A picked folder gets its own `jabjor` inside, so the files never mix with others.
pub fn own_folder(picked: PathBuf) -> PathBuf {
    if picked.file_name().is_some_and(|n| n.eq_ignore_ascii_case(APP_NAME)) { picked } else { picked.join(APP_NAME) }
}
/// Two in the Start menu, so searching Windows finds the editor by itself, and one for the desktop.
fn links() -> [PathBuf; 3] {
    let start = known_folder(&FOLDERID_Programs);
    [start.join("JabJor.lnk"), start.join("JabJor Editor.lnk"), known_folder(&FOLDERID_Desktop).join("JabJor.lnk")]
}

fn read(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut b = [0u16; 1024];
    let mut n = size_of_val(&b) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n)) };
    r.is_ok().then(|| String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
}
fn write(key: PCWSTR, name: &str, value: &str) -> Result<()> {
    let (name, v) = (win::wide(name), win::wide(value));
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, PCWSTR(name.as_ptr()), REG_SZ.0, Some(v.as_ptr() as *const c_void), (v.len() * 2) as u32).ok() }
}
fn write_number(name: &str, value: u32) -> Result<()> {
    let name = win::wide(name);
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, APP_KEY, PCWSTR(name.as_ptr()), REG_DWORD.0, Some(&value as *const u32 as _), 4).ok() }
}

/// Version and folder of the copy that is installed now.
pub fn installed() -> Option<(String, PathBuf)> {
    let dir = PathBuf::from(read(APP_KEY, w!("InstallLocation"))?);
    dir.join(MAIN).exists().then(|| (read(APP_KEY, w!("DisplayVersion")).unwrap_or_default(), dir))
}
/// The choices to show first: as they are now, or for a new copy, starting with Windows.
pub fn first_plan() -> Plan {
    match installed() {
        Some((_, dir)) => Plan { dir, startup: read(RUN_KEY, w!("jabjor")).is_some(), desktop: links()[2].exists(), settings: false },
        None => Plan { dir: default_dir(), startup: true, desktop: false, settings: false },
    }
}

fn window(class: &str) -> Option<HWND> {
    let c = win::wide(class);
    unsafe { FindWindowW(PCWSTR(c.as_ptr()), None).ok() }
}
/// A message left open keeps its program running, and its file in use.
fn close_messages() {
    let title = win::wide(TITLE);
    unsafe {
        if let Ok(h) = FindWindowW(w!("#32770"), PCWSTR(title.as_ptr())) {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}
/// Ask the running programs to finish and close. A recording is saved first, and the editor writes its edits.
/// Says whether the tray program was running.
fn close_running() -> std::result::Result<bool, Fault> {
    let was = window(CLASS_CAPTURE).is_some();
    let ask = |class: &str, m: u32, w: usize| {
        if let Some(h) = window(class) {
            unsafe {
                let _ = PostMessageW(Some(h), m, WPARAM(w), LPARAM(0));
            }
        }
    };
    ask(CLASS_RECORDER, MSG_REC_STOP, 0);
    let end = Instant::now() + Duration::from_secs(30);
    while window(CLASS_RECORDER).is_some() && Instant::now() < end {
        sleep(Duration::from_millis(50));
    }
    ask(CLASS_CAPTURE, MSG_TRIGGER, TRIGGER_QUIT);
    ask(CLASS_EDITOR, WM_CLOSE, 0);
    let end = Instant::now() + Duration::from_secs(10);
    while [CLASS_RECORDER, CLASS_CAPTURE, CLASS_EDITOR].iter().any(|c| window(c).is_some()) {
        if Instant::now() > end {
            return Err(Fault::Running);
        }
        sleep(Duration::from_millis(50));
    }
    Ok(was)
}

/// A program that has just closed, or a virus scanner, may hold its file a moment longer.
fn patiently(mut f: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let end = Instant::now() + Duration::from_secs(6);
    loop {
        match f() {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32)) && Instant::now() < end => {
                close_messages();
                sleep(Duration::from_millis(100))
            }
            r => return r,
        }
    }
}
fn delete(p: &Path) -> io::Result<()> {
    patiently(|| match fs::remove_file(p) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        r => r,
    })
}

fn link(at: &Path, exe: &Path, about: PCWSTR) -> Result<()> {
    // Saving over an old file would keep the capital letters of its name as they were.
    let _ = fs::remove_file(at);
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let (exe, at) = (win::wide(exe), win::wide(at));
        l.SetPath(PCWSTR(exe.as_ptr()))?;
        l.SetDescription(about)?;
        l.cast::<IPersistFile>()?.Save(PCWSTR(at.as_ptr()), true)
    }
}
/// Shortcuts need COM on the calling thread.
fn with_com<R>(f: impl FnOnce() -> R) -> R {
    unsafe {
        let on = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let r = f();
        if on {
            CoUninitialize();
        }
        r
    }
}

fn log(what: &str, e: impl std::fmt::Display) {
    jab_core::log::write(&format!("{what}: {e}"));
}

/// Put the programs in place. Says whether jabjor was running before.
pub fn install(p: &Plan) -> std::result::Result<bool, Fault> {
    let before = installed().map(|(_, d)| d);
    let fault = |e: io::Error| {
        log("install", &e);
        if e.kind() == io::ErrorKind::PermissionDenied { Fault::Folder } else { Fault::Other }
    };
    // Write everything beside the old files first; a full disk or a locked folder then changes nothing.
    let made = !p.dir.exists();
    fs::create_dir_all(&p.dir).map_err(fault)?;
    let fresh = |name: &str| p.dir.join(format!("{name}.new"));
    let written = FILES.iter().try_for_each(|(name, bytes)| fs::write(fresh(name), bytes));
    let was = written.map_err(fault).and_then(|_| close_running());
    let was = was.inspect_err(|_| {
        for (name, _) in FILES {
            let _ = fs::remove_file(fresh(name));
        }
        if made {
            let _ = fs::remove_dir(&p.dir);
        }
    })?;
    for (name, _) in FILES {
        patiently(|| fs::rename(fresh(name), p.dir.join(name))).map_err(|e| {
            log("install", &e);
            for (name, _) in FILES {
                let _ = fs::remove_file(fresh(name));
            }
            Fault::Running
        })?;
    }
    if let Some(old) = before.filter(|d| *d != p.dir) {
        remove_files(&old);
    }
    lang::choose(lang::thai_on());

    let exe = p.dir.join(MAIN);
    let result = with_com(|| -> Result<()> {
        let [start, editor, desktop] = links();
        let about = w!("Capture the screen, long pages and video");
        link(&start, &exe, about)?;
        link(&editor, &p.dir.join(EDITOR), w!("Edit pictures and cut videos"))?;
        if p.desktop {
            link(&desktop, &exe, about)?;
        } else {
            let _ = fs::remove_file(desktop);
        }
        if p.startup {
            write(RUN_KEY, APP_NAME, &format!("\"{}\" --background", exe.display()))?;
        } else {
            unsafe {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("jabjor"));
            }
        }
        let remover = p.dir.join(REMOVER);
        write(APP_KEY, "DisplayName", TITLE)?;
        write(APP_KEY, "DisplayVersion", VERSION)?;
        write(APP_KEY, "Publisher", "platprompt")?;
        write(APP_KEY, "DisplayIcon", &exe.display().to_string())?;
        write(APP_KEY, "InstallLocation", &p.dir.display().to_string())?;
        write(APP_KEY, "InstallDate", &jab_core::store::stamp()[..8])?;
        write(APP_KEY, "URLInfoAbout", "https://github.com/platprompt/jabjor")?;
        write(APP_KEY, "UninstallString", &format!("\"{}\"", remover.display()))?;
        write(APP_KEY, "QuietUninstallString", &format!("\"{}\" /quiet", remover.display()))?;
        write_number("EstimatedSize", (FILES.iter().map(|f| f.1.len()).sum::<usize>() / 1024) as u32)?;
        write_number("NoModify", 1)?;
        write_number("NoRepair", 1)
    });
    result.map_err(|e| {
        log("install", e);
        Fault::Other
    })?;
    Ok(was)
}

pub fn launch(dir: &Path) {
    if let Err(e) = Command::new(dir.join(MAIN)).arg("--background").current_dir(dir).spawn() {
        log("start", e);
    }
}

fn remove_files(dir: &Path) -> bool {
    let gone = KNOWN.iter().filter(|n| delete(&dir.join(n)).inspect_err(|e| log("remove", e)).is_err()).count() == 0;
    let _ = fs::remove_dir(dir); // only when nothing else is in it
    gone
}

/// Take everything away again. Runs from a copy outside the folder.
pub fn remove(p: &Plan) -> std::result::Result<bool, Fault> {
    let was = close_running()?;
    if !remove_files(&p.dir) {
        return Err(Fault::Running);
    }
    // The registry and shortcuts belong to the installed copy, which may be a different one.
    if read(APP_KEY, w!("InstallLocation")).is_some_and(|d| Path::new(&d) == p.dir) {
        for l in links() {
            let _ = fs::remove_file(l);
        }
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, w!("jabjor"));
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, APP_KEY);
        }
    }
    let dir = settings::app_dir();
    if p.settings {
        for f in SETTINGS {
            let _ = fs::remove_file(dir.join(f));
        }
    }
    let _ = fs::remove_dir(dir); // only when empty
    Ok(was)
}

/// A program cannot delete its own file, so removing continues in a copy in the temporary folder.
/// Windows clears that folder in its own time.
pub fn move_out(args: &[String]) -> io::Result<()> {
    let me = std::env::current_exe()?;
    let copy = std::env::temp_dir().join(format!("jabjor-uninstall-{}.exe", std::process::id()));
    fs::copy(&me, &copy)?;
    let dir = me.parent().unwrap_or(Path::new(""));
    Command::new(copy).arg(format!("/from={}", dir.display())).args(args).current_dir(std::env::temp_dir()).spawn().map(|_| ())
}
/// Copies left by earlier removals.
pub fn sweep() {
    for e in fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        if e.file_name().to_str().is_some_and(|n| n.starts_with("jabjor-uninstall-") && n.ends_with(".exe")) {
            let _ = fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picked_folder_gets_its_own_place() {
        assert_eq!(own_folder("D:\\Tools".into()), PathBuf::from("D:\\Tools\\jabjor"));
        assert_eq!(own_folder("D:\\Tools\\Jabjor".into()), PathBuf::from("D:\\Tools\\Jabjor"));
        assert_eq!(own_folder("D:\\".into()), PathBuf::from("D:\\jabjor"));
    }
    #[test]
    fn removing_leaves_other_files_alone() {
        let d = std::env::temp_dir().join(format!("jab-setup-test-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        for n in KNOWN.iter().chain(&["mine.txt"]) {
            fs::write(d.join(n), "x").unwrap();
        }
        assert!(remove_files(&d));
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        fs::remove_file(d.join("mine.txt")).unwrap();
        remove_files(&d);
        assert!(!d.exists());
    }
    #[test]
    fn shortcuts_carry_the_new_name() {
        let d = std::env::temp_dir().join(format!("jab-setup-links-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("jabjor.lnk"), "as before 0.4").unwrap();
        let exe = std::env::current_exe().unwrap();
        for l in &links()[..2] {
            with_com(|| link(&d.join(l.file_name().unwrap()), &exe, w!("About"))).unwrap();
        }
        let mut names: Vec<_> = fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["JabJor Editor.lnk", "JabJor.lnk"]);
        assert!(fs::metadata(d.join("JabJor.lnk")).unwrap().len() > 100);
        fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn every_packed_file_can_be_removed() {
        assert!(FILES.iter().all(|f| KNOWN.contains(&f.0)));
    }
}
