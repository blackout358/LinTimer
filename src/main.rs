//! A Linux-native LiveSplit replica built on `eframe` + `livesplit-core`.

mod app;
mod components;
mod hotkeys;
mod storage;
mod theme;

use std::sync::{Arc, RwLock};

use eframe::egui;

use livesplit_core::Timer;
use livesplit_core::run::{Run, Segment};

use app::LiveSplitApp;
use hotkeys::{GlobalHotkeys, spawn_evdev_hotkey_thread};

pub type SharedTimer = Arc<RwLock<Timer>>;

fn main() -> eframe::Result {
    let mut run = Run::new();
    run.push_segment(Segment::new(""));
    let timer = Timer::new(run).unwrap();
    let shared_timer: SharedTimer = Arc::new(RwLock::new(timer));

    let global_keys = GlobalHotkeys::new();
    spawn_evdev_hotkey_thread(Arc::clone(&shared_timer), Arc::clone(&global_keys));

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([360.0, 640.0])
            .with_min_inner_size([260.0, 320.0])
            .with_resizable(true)
            .with_title("LiveSplit-Native"),
        ..Default::default()
    };

    // Passing "speedtimer" here forces eframe to save directly to ~/.config/speedtimer/
    eframe::run_native(
        "speedtimer",
        native_options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(LiveSplitApp::new(cc, shared_timer, global_keys)))
        }),
    )
}
