//! Shared parts of jabjor: image buffer, annotation document, capture library, settings.
pub mod doc;
pub mod image;
pub mod keys;
pub mod lang;
pub mod log;
pub mod settings;
pub mod store;
pub mod win;

/// The name of folders and registry values. What people read is `TITLE`.
pub const APP_NAME: &str = "jabjor";
pub const TITLE: &str = "JabJor";
/// Window classes other processes look up to talk to a running instance.
pub const CLASS_CAPTURE: &str = "jabjor.Capture";
pub const CLASS_EDITOR: &str = "jabjor.Editor";
pub const CLASS_KEYS: &str = "jabjor.Keys";
pub const CLASS_RECORDER: &str = "jabjor.Recorder";
/// WM_COPYDATA id: payload is a UTF-16 path to open in the editor.
pub const COPYDATA_OPEN: usize = 0x534D_0001;
/// WM_COPYDATA id: payload is a RECT in desktop pixels for a recorder started with `--wait`.
pub const COPYDATA_RECORD: usize = 0x534D_0002;
/// Posted to the recorder control bar: stop and save.
pub const MSG_REC_STOP: u32 = 0x8000 + 40;
/// Posted to the capture process: wparam is a `Trigger` value.
pub const MSG_TRIGGER: u32 = 0x8000 + 41;
