use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where captures are kept. Empty means Pictures\jabjor.
    pub folder: String,
    /// Shortcuts on. The name is from when Print Screen was the only key.
    pub own_print_screen: bool,
    pub keys: crate::keys::Keys,
    /// After an area is chosen, ask whether to take a picture, a long page or a video.
    pub capture_menu: bool,
    pub open_editor: bool,
    pub copy_to_clipboard: bool,
    pub include_cursor: bool,
    pub delay_seconds: u32,
    pub record_system_audio: bool,
    pub record_microphone: bool,
    pub record_cursor: bool,
    pub record_fps: u32,
    /// Ask what to record before each recording.
    pub record_panel: bool,
    /// Device ids; empty means the one Windows uses. For the camera, the first one.
    pub microphone: String,
    pub speaker: String,
    pub camera: String,
    /// Loudness in percent.
    pub microphone_volume: u32,
    pub speaker_volume: u32,
    pub record_camera: bool,
    pub camera_width: u32,
    pub record_clicks: bool,
    pub record_countdown: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            folder: String::new(),
            own_print_screen: true,
            keys: Default::default(),
            capture_menu: true,
            open_editor: true,
            copy_to_clipboard: true,
            include_cursor: false,
            delay_seconds: 5,
            record_system_audio: true,
            record_microphone: false,
            record_cursor: true,
            record_fps: 30,
            record_panel: true,
            microphone: String::new(),
            speaker: String::new(),
            camera: String::new(),
            microphone_volume: 100,
            speaker_volume: 100,
            record_camera: false,
            camera_width: 280,
            record_clicks: false,
            record_countdown: 3,
        }
    }
}

pub fn app_dir() -> PathBuf {
    let base = std::env::var_os("JABJOR_HOME").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join(crate::APP_NAME)
    });
    let _ = fs::create_dir_all(&base);
    base
}

impl Settings {
    pub fn load() -> Self {
        // A damaged file must never stop the app from starting.
        fs::read_to_string(app_dir().join("settings.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            if let Err(e) = crate::image::write_atomic(&app_dir().join("settings.json"), s.as_bytes()) {
                crate::log::write(&format!("settings not saved: {e}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_fields_take_defaults() {
        let s: Settings = serde_json::from_str(r#"{"include_cursor":true}"#).unwrap();
        assert!(s.include_cursor && s.own_print_screen && s.record_fps == 30);
        let s: Settings = serde_json::from_str(r#"{"keys":{"area":"Ctrl+F9","screen":"nonsense"}}"#).unwrap();
        assert_eq!((s.keys.area.name(), s.keys.screen.is_set(), s.keys.record.name()), ("Ctrl+F9".into(), false, "Shift+PrintScreen".into()));
    }
}
