//! A Linux-native LiveSplit replica built on `eframe` + `livesplit-core`.
//!
//! Hotkeys are read directly from the kernel input subsystem via `evdev`,
//! so this works identically under X11 and Wayland.
//!
//! NOTE: reading /dev/input/eventN requires permission. Either run as root,
//! add your user to the `input` group (`sudo usermod -aG input $USER`), or
//! install a udev rule granting access.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use eframe::egui;
use eframe::egui::{Color32, RichText};

use evdev::{InputEventKind, Key};

use livesplit_core::layout::{ComponentState, Layout, LayoutState};
use livesplit_core::run::parser::composite::parse as parse_lss;
use livesplit_core::run::saver::livesplit::IoWrite;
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

fn spawn_evdev_hotkey_thread(timer: Arc<RwLock<Timer>>) {
    std::thread::spawn(move || {
        let mut target_device = None;
        for path in evdev::enumerate() {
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

    fn render_component(&self, ui: &mut egui::Ui, component: &ComponentState) {
        match component {
            ComponentState::Title(state) => {
                let line1 = join_title_line(&state.line1);
                let line2 = join_title_line(&state.line2);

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
                let total_w = ui.available_width();

                let data_col_w = 70.0;
                let name_col_w = total_w - (data_col_w * (num_cols - 1) as f32);

                egui::Grid::new("splits_grid")
                    .num_columns(num_cols)
                    .striped(true)
                    .spacing([0.0, 6.0])
                    .show(ui, |ui| {
                        if let Some(labels) = &state.column_labels {
                            ui.set_min_width(name_col_w);
                            ui.label(RichText::new("Segment").strong());
                            for label in labels.iter().rev() {
                                ui.set_min_width(data_col_w);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(RichText::new(&**label).strong());
                                    },
                                );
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

                            ui.set_min_width(name_col_w);
                            ui.label(name_text);

                            for column in split.columns.iter().rev() {
                                let color = semantic_color(column.semantic_color);
                                ui.set_min_width(data_col_w);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(&*column.value).monospace().color(color),
                                        );
                                    },
                                );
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

    fn handle_load(&self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("LiveSplit Splits", &["lss"])
            .pick_file()
        {
            if let Ok(data) = std::fs::read(path) {
                if let Ok(parsed) = parse_lss(&data, None) {
                    if let Ok(mut timer) = self.timer.write() {
                        *timer = Timer::new(parsed.run).unwrap();
                    }
                }
            }
        }
    }

    fn handle_save(&self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("LiveSplit Splits", &["lss"])
            .save_file()
        {
            if let Ok(timer) = self.timer.read() {
                if let Ok(file) = std::fs::File::create(path) {
                    let mut writer = std::io::BufWriter::new(file);
                    let _ =
                        livesplit_core::run::saver::livesplit::save_timer(&timer, IoWrite(writer));
                }
            }
        }
    }
}

impl eframe::App for LiveSplitApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint();
        let layout_state = self.current_layout_state();

        ui.horizontal(|ui| {
            ui.menu_button("File", |ui| {
                if ui.button("Open Splits (.lss)...").clicked() {
                    self.handle_load();
                    ui.close();
                }
                if ui.button("Save Splits (.lss)...").clicked() {
                    self.handle_save();
                    ui.close();
                }
            });
        });

        ui.separator();

        egui::ScrollArea::vertical()
            .max_height(ui.available_height() - 40.0)
            .show(ui, |ui| {
                ui.add_space(4.0);
                for component in &layout_state.components {
                    self.render_component(ui, component);
                    ui.add_space(6.0);
                }
            });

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
            .with_inner_size([340.0, 550.0])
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
