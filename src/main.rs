//! A Linux-native LiveSplit replica built on `eframe` + `livesplit-core`.
//!
//! Hotkeys are read directly from the kernel input subsystem via `evdev`,
//! so this works identically under X11 and Wayland (unlike hotkey crates that
//! rely on grabbing global shortcuts through the window system, which Wayland
//! compositors generally don't allow).
//!
//! NOTE: reading /dev/input/eventN requires permission. Either run as root,
//! add your user to the `input` group (`sudo usermod -aG input $USER`, then
//! re-login), or install a udev rule granting access.

use std::str::FromStr;
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;

use eframe::egui;
use eframe::egui::{Color32, RichText};

use evdev::{InputEventKind, Key};

use livesplit_core::layout::{ComponentState, Layout, LayoutState};
use livesplit_core::run::{Run, Segment};
use livesplit_core::settings::{Color as LsColor, SemanticColor};
use livesplit_core::{Timer, TimerPhase};

type SharedTimer = Arc<RwLock<Timer>>;

// ---------------------------------------------------------------------------
// Run / Timer bootstrapping
// ---------------------------------------------------------------------------

fn build_placeholder_run() -> Run {
    let mut run = Run::new();
    run.set_game_name("My Speedgame");
    run.set_category_name("Any%");
    for name in ["Intro", "First Boss", "Mid Game", "Final Boss"] {
        run.push_segment(Segment::new(name));
    }
    run
}

// ---------------------------------------------------------------------------
// Hotkeys via evdev (Wayland- and X11-compatible)
// ---------------------------------------------------------------------------

/// Spawns a background thread listening directly to kernel hardware events.
/// Space starts the run / advances splits; Backspace resets the current attempt.
fn spawn_evdev_hotkey_thread(timer: Arc<RwLock<Timer>>) {
    std::thread::spawn(move || {
        let mut target_device = None;
        for path in evdev::enumerate() {
            // evdev 0.12.0 returns the raw device on the second index.
            let device = path.1;
            if device
                .supported_keys()
                .map_or(false, |keys| keys.contains(Key::KEY_SPACE))
            {
                target_device = Some(device);
                break;
            }
        }

        if let Some(mut device) = target_device {
            println!("Evdev listener attached to: {:?}", device.name());
            loop {
                if let Ok(events) = device.fetch_events() {
                    for event in events {
                        // value 1 == key-down; ignore repeats (2) and key-up (0).
                        if event.value() != 1 {
                            continue;
                        }

                        match event.kind() {
                            InputEventKind::Key(Key::KEY_SPACE) => {
                                let mut t = timer.write().unwrap();
                                if t.current_phase() == TimerPhase::NotRunning {
                                    t.start();
                                } else {
                                    t.split();
                                }
                            }
                            InputEventKind::Key(Key::KEY_BACKSPACE) => {
                                timer.write().unwrap().reset(true);
                            }
                            _ => {}
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        } else {
            println!("Warning: No suitable keyboard found by evdev. Ensure udev rules are set.");
        }
    });
}

// ---------------------------------------------------------------------------
// Color helpers
// ---------------------------------------------------------------------------

fn ls_color_to_egui(color: LsColor) -> Color32 {
    let [r, g, b, a] = color.to_array();
    Color32::from_rgba_unmultiplied(
        (r * 255.0) as u8,
        (g * 255.0) as u8,
        (b * 255.0) as u8,
        (a * 255.0) as u8,
    )
}

fn semantic_color(color: SemanticColor) -> Color32 {
    match color {
        SemanticColor::AheadGainingTime => Color32::from_rgb(0, 210, 90),
        SemanticColor::AheadLosingTime => Color32::from_rgb(120, 200, 120),
        SemanticColor::BehindGainingTime => Color32::from_rgb(220, 120, 90),
        SemanticColor::BehindLosingTime => Color32::from_rgb(230, 40, 40),
        SemanticColor::BestSegment => Color32::from_rgb(255, 195, 0),
        SemanticColor::PersonalBest => Color32::from_rgb(255, 195, 0),
        SemanticColor::Paused => Color32::from_gray(150),
        SemanticColor::NotRunning => Color32::from_gray(200),
        SemanticColor::Default => Color32::from_gray(230),
    }
}

fn join_title_line<T: AsRef<str>>(candidates: &[T]) -> String {
    candidates
        .last()
        .map(|s| s.as_ref().to_string())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

struct LiveSplitApp {
    timer: SharedTimer,
    layout: Layout,
}

impl LiveSplitApp {
    fn new(timer: SharedTimer) -> Self {
        Self {
            timer,
            layout: Layout::default_layout(),
        }
    }

    fn current_layout_state(&mut self) -> LayoutState {
        let timer = self.timer.read().expect("timer lock poisoned");
        let snapshot = timer.snapshot();
        self.layout.state(&snapshot)
    }
    fn render_component(ui: &mut egui::Ui, component: &ComponentState) {
        match component {
            ComponentState::Title(state) => {
                let line1 = join_title_line(&state.line1);
                let line2 = join_title_line(&state.line2);
                // let line1 = String::from_str("line1").unwrap();
                // let line2 = String::from_str("line2").unwrap();

                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(line1).heading().strong());
                    if !line2.is_empty() {
                        ui.label(RichText::new(line2).size(14.0).weak());
                    }
                });
            }

            ComponentState::Timer(state) => {
                let color = semantic_color(state.semantic_color);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(format!("{}{}", state.time, state.fraction))
                            .monospace()
                            .size(48.0)
                            .color(color)
                            .strong(),
                    );
                });
            }

            // Previous Segment, Possible Time Save, Current Pace, Sum of Best, etc.
            // all render through this single consolidated variant.
            ComponentState::KeyValue(state) => {
                ui.horizontal(|ui| {
                    ui.label(&*state.key);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let color = semantic_color(state.semantic_color);
                        ui.label(RichText::new(&*state.value).color(color).monospace());
                    });
                });
            }

            ComponentState::Splits(state) => {
                let num_cols = 2 + state.column_labels.as_ref().map_or(1, |l| l.len());
                let col_width = ui.available_width() / (num_cols as f32);
                // println!("{}", col_width);

                egui::Grid::new("splits_grid")
                    .num_columns(num_cols)
                    .striped(true)
                    .min_col_width(col_width)
                    .show(ui, |ui| {
                        if let Some(labels) = &state.column_labels {
                            ui.label(RichText::new("Segment").strong());
                            for label in labels.iter().rev() {
                                ui.label(RichText::new(&**label).strong());
                            }
                            ui.end_row();
                        }

                        for split in &state.splits {
                            let name_text = RichText::new(&*split.name);
                            let name_text = if split.is_current_split {
                                name_text.strong().color(Color32::WHITE)
                            } else {
                                name_text
                            };
                            ui.label(name_text);

                            for column in split.columns.iter().rev() {
                                let color = semantic_color(column.semantic_color);
                                ui.label(RichText::new(&*column.value).monospace().color(color));
                            }
                            ui.end_row();
                        }
                    });
            }

            ComponentState::Separator(_) => {
                ui.separator();
            }

            _ => {}
        }
    }
}

impl eframe::App for LiveSplitApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint();

        let layout_state = self.current_layout_state();

        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(8.0);
            for component in &layout_state.components {
                Self::render_component(ui, component);
                ui.add_space(6.0);
            }

            ui.add_space(12.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Start / Split (Space)").clicked() {
                    let mut t = self.timer.write().expect("timer lock poisoned");
                    if t.current_phase() == TimerPhase::NotRunning {
                        t.start();
                    } else {
                        t.split();
                    }
                }
                if ui.button("Reset (Backspace)").clicked() {
                    self.timer.write().expect("timer lock poisoned").reset(true);
                }
            });
        });
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() -> eframe::Result {
    let run = build_placeholder_run();
    let timer = Timer::new(run).expect("run must have at least one segment");
    let shared_timer: SharedTimer = Arc::new(RwLock::new(timer));

    spawn_evdev_hotkey_thread(Arc::clone(&shared_timer));

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([340.0, 480.0])
            .with_title("LiveSplit"),
        ..Default::default()
    };

    eframe::run_native(
        "LiveSplit",
        native_options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(LiveSplitApp::new(shared_timer)))
        }),
    )
}
