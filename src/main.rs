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
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([330.0, 550.0]),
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
        "Speedtimer",
        native_options,
        Box::new(move |cc| {
            // 1. Setup the 60 FPS frame-pacer thread
            // 2. Build and return the app instance using flat Arc values
            Ok(Box::new(app::LiveSplitApp::new(
                cc,
                timer_clone,
                global_keys,
            )))
        }),
    )
}
