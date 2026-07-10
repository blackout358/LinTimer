//! Everything that gets serialized to eframe's persistence storage between runs.

use std::path::PathBuf;

use evdev::KeyCode;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct AppStorage {
    pub last_opened_path: Option<PathBuf>,
    pub even_row_color: [u8; 4],
    pub odd_row_color: [u8; 4],
    pub split_key_code: u16,
    pub reset_key_code: u16,
    pub skip_key_code: u16,
    pub pause_key_code: u16,
    pub undo_key_code: u16,
    pub current_comparison: String,
    pub timing_method: usize,
    pub ui_scale: f32,
}

impl Default for AppStorage {
    fn default() -> Self {
        Self {
            last_opened_path: None,
            even_row_color: [25, 25, 25, 255],
            odd_row_color: [32, 32, 32, 255],
            split_key_code: KeyCode::KEY_SPACE.code(),
            reset_key_code: KeyCode::KEY_BACKSPACE.code(),
            skip_key_code: KeyCode::KEY_S.code(),
            pause_key_code: KeyCode::KEY_P.code(),
            undo_key_code: KeyCode::KEY_U.code(),
            current_comparison: "Personal Best".to_string(),
            timing_method: 0,
            ui_scale: 1.0,
        }
    }
}
