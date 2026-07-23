use eframe::egui;
use parking_lot::RwLock;
use std::sync::Arc;

pub type SharedTimer = Arc<RwLock<livesplit_core::Timer>>;

mod app;
mod components;
mod hotkeys;
mod storage;
mod theme;

fn main() -> eframe::Result<()> {
    let icon = load_icon();
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([330.0, 550.0])
            .with_icon(icon),
        ..Default::default()
    };

    let mut run = livesplit_core::Run::new();
    run.push_segment(livesplit_core::Segment::new(""));
    let timer = livesplit_core::Timer::new(run).unwrap();
    let shared_timer = Arc::new(RwLock::new(timer));

    let global_keys = hotkeys::GlobalHotkeys::new();
    hotkeys::spawn_evdev_hotkey_thread(shared_timer.clone(), global_keys.clone());

    // Clone references explicitly for the background thread and the app closure
    let timer_clone = shared_timer.clone();

    eframe::run_native(
        "LinTimer",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(app::LiveSplitApp::new(
                cc,
                timer_clone,
                global_keys,
            )))
        }),
    )
}

fn load_icon() -> egui::IconData {
    let image = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("Failed to parse icon bytes")
        .into_rgba8();
    let (width, height) = image.dimensions();
    egui::IconData {
        rgba: image.into_raw(),
        width,
        height,
    }
}
