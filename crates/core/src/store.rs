//! The capture library is plain files: `<folder>\YYYY-MM\jabjor_YYYYMMDD_HHMMSS_mmm.png|mp4`, with edits
//! kept beside the picture as `.json`. The original picture is never changed.
use crate::{doc::Doc, image, settings::Settings};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use windows::Win32::System::SystemInformation::GetLocalTime;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    /// YYYYMMDD
    pub day: String,
    /// HH:MM
    pub time: String,
    pub video: bool,
}

pub fn stamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}_{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

pub fn root(s: &Settings) -> PathBuf {
    if s.folder.is_empty() {
        crate::win::pictures_dir().join(crate::APP_NAME)
    } else {
        PathBuf::from(&s.folder)
    }
}

pub fn new_path(root: &Path, ext: &str) -> io::Result<PathBuf> {
    let s = stamp();
    let dir = root.join(format!("{}-{}", &s[..4], &s[4..6]));
    fs::create_dir_all(&dir)?;
    let mut p = dir.join(format!("jabjor_{s}.{ext}"));
    let mut n = 1;
    while p.exists() {
        n += 1;
        p = dir.join(format!("jabjor_{s}-{n}.{ext}"));
    }
    Ok(p)
}

pub fn parse(path: &Path) -> Option<Entry> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let video = match ext.as_str() {
        "png" => false,
        "mp4" => true,
        _ => return None,
    };
    let rest = path.file_stem()?.to_str()?.strip_prefix("jabjor_")?;
    let b = rest.as_bytes();
    if b.len() < 15 || b[8] != b'_' || !b[..8].iter().chain(&b[9..15]).all(u8::is_ascii_digit) {
        return None;
    }
    Some(Entry {
        path: path.to_owned(),
        day: rest[..8].into(),
        time: format!("{}:{}", &rest[9..11], &rest[11..13]),
        video,
    })
}

/// Everything in the library, newest first. Reads names only, never file contents.
pub fn list(root: &Path) -> Vec<Entry> {
    let mut v: Vec<Entry> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|d| d.file_type().is_ok_and(|t| t.is_dir()))
        .flat_map(|d| fs::read_dir(d.path()).into_iter().flatten().flatten())
        .filter_map(|f| parse(&f.path()))
        .collect();
    v.sort_by(|a, b| b.path.file_name().cmp(&a.path.file_name()));
    v
}

/// A recording was cut off and still has its working name.
pub fn unfinished(root: &Path) -> bool {
    let months = fs::read_dir(root).into_iter().flatten().flatten();
    months.flat_map(|d| fs::read_dir(d.path()).into_iter().flatten().flatten()).any(|f| f.file_name().to_string_lossy().starts_with("rec-"))
}

pub fn load_doc(png: &Path) -> Doc {
    fs::read_to_string(png.with_extension("json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save_doc(png: &Path, d: &Doc) -> io::Result<()> {
    let p = png.with_extension("json");
    if *d == Doc::default() {
        return match fs::remove_file(p) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    image::write_atomic(&p, serde_json::to_string(d)?.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_is_newest_first_and_skips_other_files() {
        let r = std::env::temp_dir().join(format!("sm-store-{}", std::process::id()));
        let d = r.join("2026-12");
        fs::create_dir_all(&d).unwrap();
        for n in ["jabjor_20261201_080000_000.png", "jabjor_20261225_210848_123.mp4", "notes.png", "jabjor_20261225_210848_123.json"] {
            fs::write(d.join(n), b"x").unwrap();
        }
        let l = list(&r);
        fs::remove_dir_all(&r).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].day.as_str(), l[0].time.as_str(), l[0].video), ("20261225", "21:08", true));
        assert_eq!(l[1].day, "20261201");
    }

    #[test]
    fn new_paths_never_collide() {
        let r = std::env::temp_dir().join(format!("sm-new-{}", std::process::id()));
        let mut seen = std::collections::HashSet::new();
        for _ in 0..30 {
            let p = new_path(&r, "png").unwrap();
            fs::write(&p, b"x").unwrap();
            assert!(parse(&p).is_some());
            assert!(seen.insert(p));
        }
        fs::remove_dir_all(&r).unwrap();
    }

    #[test]
    fn unedited_picture_leaves_no_sidecar() {
        let p = std::env::temp_dir().join(format!("sm-doc-{}.png", std::process::id()));
        let d = Doc { scale: 50, ..Default::default() };
        save_doc(&p, &d).unwrap();
        assert_eq!(load_doc(&p), d);
        save_doc(&p, &Doc::default()).unwrap();
        assert!(!p.with_extension("json").exists());
        save_doc(&p, &Doc::default()).unwrap();
    }
}
