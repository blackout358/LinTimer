//! A Linux-native LiveSplit replica built on `eframe` + `livesplit-core`.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use eframe::egui;
use eframe::egui::{Color32, RichText, Vec2};

use evdev::{InputEventKind, Key};

use livesplit_core::layout::{ComponentState, Layout};
use livesplit_core::run::parser::composite::parse as parse_lss;
use livesplit_core::run::saver::livesplit::IoWrite;
use livesplit_core::run::{Run, Segment};
use livesplit_core::settings::SemanticColor;
use livesplit_core::{Timer, TimerPhase};

type SharedTimer = Arc<RwLock<Timer>>;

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
        }
    });
}

// ---------------------------------------------------------------------------
// Color helpers
// ---------------------------------------------------------------------------

fn semantic_color(color: SemanticColor) -> Color32 {
    match color {
        SemanticColor::AheadGainingTime => Color32::from_rgb(0, 230, 95),
        SemanticColor::AheadLosingTime => Color32::from_rgb(140, 225, 140),
        SemanticColor::BehindGainingTime => Color32::from_rgb(235, 140, 110),
        SemanticColor::BehindLosingTime => Color32::from_rgb(255, 60, 60),
        SemanticColor::BestSegment => Color32::from_rgb(255, 215, 0),
        SemanticColor::PersonalBest => Color32::from_rgb(75, 200, 255),
        SemanticColor::Paused => Color32::from_gray(160),
        SemanticColor::NotRunning => Color32::from_gray(180),
        SemanticColor::Default => Color32::from_gray(240),
    }
}

fn join_title_line<T: AsRef<str>>(candidates: &[T]) -> String {
    candidates
        .last()
        .map(|s| s.as_ref().to_string())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// App Structure & Persistence Configuration
// ---------------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct AppStorage {
    last_opened_path: Option<PathBuf>,
}

struct LiveSplitApp {
    timer: SharedTimer,
    layout: Layout,
    last_phase: TimerPhase,
    current_path: Option<PathBuf>,
    editor_open: bool,
    new_segment_name: String,
}

impl LiveSplitApp {
    fn new(cc: &eframe::CreationContext<'_>, timer: SharedTimer) -> Self {
        let mut current_path = None;

        if let Some(storage) = cc.storage {
            if let Some(stored_str) = storage.get_string("speedtimer_state") {
                if let Ok(stored_data) = serde_json::from_str::<AppStorage>(&stored_str) {
                    if let Some(ref path) = stored_data.last_opened_path {
                        if path.exists() {
                            if let Ok(data) = std::fs::read(path) {
                                if let Ok(parsed) = parse_lss(&data, None) {
                                    if let Ok(mut t) = timer.write() {
                                        *t = Timer::new(parsed.run).unwrap();
                                        current_path = Some(path.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let initial_phase = timer.read().unwrap().current_phase();
        Self {
            timer,
            layout: Layout::default_layout(),
            last_phase: initial_phase,
            current_path,
            editor_open: false,
            new_segment_name: String::new(),
        }
    }

    fn check_auto_save(&mut self) {
        if let Ok(timer) = self.timer.read() {
            let current_phase = timer.current_phase();
            if current_phase == TimerPhase::Ended && self.last_phase != TimerPhase::Ended {
                let save_to_path = match &self.current_path {
                    Some(path) => path.clone(),
                    None => {
                        let home_dir = std::env::var("HOME")
                            .map(PathBuf::from)
                            .unwrap_or_else(|_| PathBuf::from("."));
                        let app_dir = home_dir.join(".local").join("share").join("speedtimer");
                        let _ = std::fs::create_dir_all(&app_dir);

                        app_dir.join("autosave.lss")
                    }
                };

                if let Ok(file) = std::fs::File::create(&save_to_path) {
                    let writer = std::io::BufWriter::new(file);
                    let _ =
                        livesplit_core::run::saver::livesplit::save_timer(&timer, IoWrite(writer));
                    println!("Auto-saved run completion to: {:?}", save_to_path);
                }
            }
            self.last_phase = current_phase;
        }
    }

    fn render_component(&self, ui: &mut egui::Ui, component: &ComponentState) {
        match component {
            ComponentState::Title(state) => {
                let line1 = join_title_line(&state.line1);
                let line2 = join_title_line(&state.line2);

                ui.vertical_centered(|ui| {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(line1)
                            .size(18.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    if !line2.is_empty() {
                        ui.label(
                            RichText::new(line2)
                                .size(12.0)
                                .color(Color32::from_gray(140)),
                        );
                    }
                    ui.add_space(4.0);
                });
            }

            ComponentState::Timer(state) => {
                let color = semantic_color(state.semantic_color);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(&*state.fraction)
                            .monospace()
                            .size(26.0)
                            .color(color),
                    );
                    ui.label(
                        RichText::new(&*state.time)
                            .monospace()
                            .size(50.0)
                            .color(color)
                            .strong(),
                    );
                });
            }

            ComponentState::KeyValue(state) => {
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&*state.key).color(Color32::from_gray(160)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(6.0);
                        let color = semantic_color(state.semantic_color);
                        ui.label(
                            RichText::new(&*state.value)
                                .color(color)
                                .monospace()
                                .strong(),
                        );
                    });
                });
            }

            ComponentState::Splits(state) => {
                let num_cols = 2 + state.column_labels.as_ref().map_or(1, |l| l.len());
                let total_w = ui.available_width();

                let data_col_w = 75.0;
                let name_col_w = total_w - (data_col_w * (num_cols - 1) as f32) - 8.0;

                egui::Grid::new("splits_grid")
                    .num_columns(num_cols)
                    .spacing([0.0, 6.0])
                    .show(ui, |ui| {
                        if let Some(labels) = &state.column_labels {
                            ui.label(
                                RichText::new("  Segment")
                                    .color(Color32::from_gray(130))
                                    .small(),
                            );
                            for label in labels.iter().rev() {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(&**label)
                                                .color(Color32::from_gray(130))
                                                .small(),
                                        );
                                    },
                                );
                            }
                            ui.end_row();
                        }

                        for split in &state.splits {
                            let row_bg = if split.is_current_split {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 20)
                            } else {
                                Color32::TRANSPARENT
                            };
                            // Column 1: Row Name Label with clean background wrapper
                            let name_text = RichText::new(format!("  {}", split.name));
                            let label_text = if split.is_current_split {
                                name_text.strong().color(Color32::WHITE)
                            } else {
                                name_text.color(Color32::from_gray(200))
                            };

                            let name_frame = egui::Frame::new()
                                .fill(row_bg)
                                .corner_radius(2.0)
                                .inner_margin(egui::Margin::symmetric(0, 2)); // Fixed to integer literals

                            name_frame.show(ui, |ui| {
                                ui.set_min_width(name_col_w);
                                ui.label(label_text);
                            });

                            // Dynamic Timing Columns
                            for column in split.columns.iter().rev() {
                                let color = semantic_color(column.semantic_color);

                                let data_frame = egui::Frame::new()
                                    .fill(row_bg)
                                    .corner_radius(2.0)
                                    .inner_margin(egui::Margin::symmetric(0, 2)); // Fixed to integer literals

                                data_frame.show(ui, |ui| {
                                    ui.set_min_width(data_col_w);
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(&*column.value)
                                                    .monospace()
                                                    .color(color)
                                                    .strong(),
                                            );
                                        },
                                    );
                                });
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

    fn handle_load(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("LiveSplit Splits", &["lss"])
            .pick_file()
        {
            if let Ok(data) = std::fs::read(&path) {
                if let Ok(parsed) = parse_lss(&data, None) {
                    if let Ok(mut timer) = self.timer.write() {
                        *timer = Timer::new(parsed.run).unwrap();
                        self.current_path = Some(path);
                    }
                }
            }
        }
    }

    fn handle_save(&self) {
        let default_path = self
            .current_path
            .clone()
            .unwrap_or_else(|| PathBuf::from("splits.lss"));
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("LiveSplit Splits", &["lss"])
            .set_file_name(default_path.to_string_lossy().as_ref())
            .save_file()
        {
            if let Ok(timer) = self.timer.read() {
                if let Ok(file) = std::fs::File::create(path) {
                    let writer = std::io::BufWriter::new(file);
                    let _ =
                        livesplit_core::run::saver::livesplit::save_timer(&timer, IoWrite(writer));
                }
            }
        }
    }
}

impl eframe::App for LiveSplitApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let cache = AppStorage {
            last_opened_path: self.current_path.clone(),
        };
        if let Ok(serialized) = serde_json::to_string(&cache) {
            storage.set_string("speedtimer_state", serialized);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint();
        self.check_auto_save();

        let timer_lock = self.timer.read().expect("Lock failure");
        let snapshot = timer_lock.snapshot();
        let layout_state = self.layout.state(&snapshot);
        drop(timer_lock);

        // Header Menu Interface
        ui.horizontal(|ui| {
            ui.menu_button("File", |ui| {
                if ui.button("Open Splits (.lss)...").clicked() {
                    self.handle_load();
                    ui.close();
                }
                if ui.button("Save Splits...").clicked() {
                    self.handle_save();
                    ui.close();
                }
                ui.separator();
                if ui.button("Clear / New Empty Run").clicked() {
                    if let Ok(mut t) = self.timer.write() {
                        let mut new_run = Run::new();
                        new_run.push_segment(Segment::new(""));
                        *t = Timer::new(new_run).unwrap();
                        self.current_path = None;
                    }
                    ui.close();
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut self.editor_open, "🛠 Edit Splits");
            });
        });

        ui.add_space(4.0);

        // Core Layout Management Viewport wrapper
        ui.vertical(|ui| {
            let scroll_height = if self.editor_open {
                ui.available_height() - 220.0
            } else {
                ui.available_height() - 48.0
            };

            egui::ScrollArea::vertical()
                .max_height(scroll_height)
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(Color32::from_gray(20))
                        .corner_radius(6.0)
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for component in &layout_state.components {
                                self.render_component(ui, component);
                            }
                        });
                });

            // Split Configuration Editor Drawer
            if self.editor_open {
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(Color32::from_gray(28))
                    .corner_radius(6.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.heading("Split Editor");

                        let mut update_run = None;
                        if let Ok(t) = self.timer.read() {
                            update_run = Some(t.run().clone());
                        }

                        if let Some(mut run) = update_run {
                            ui.horizontal(|ui| {
                                ui.label("Game:");
                                let mut game = run.game_name().to_string();
                                if ui.text_edit_singleline(&mut game).changed() {
                                    run.set_game_name(game.as_str());
                                }
                                ui.label("Category:");
                                let mut cat = run.category_name().to_string();
                                if ui.text_edit_singleline(&mut cat).changed() {
                                    run.set_category_name(cat.as_str());
                                }
                            });

                            ui.separator();

                            egui::ScrollArea::vertical()
                                .max_height(90.0)
                                .show(ui, |ui| {
                                    let mut to_remove = None;
                                    for idx in 0..run.len() {
                                        ui.horizontal(|ui| {
                                            let mut name = run.segment(idx).name().to_string();
                                            if ui.text_edit_singleline(&mut name).changed() {
                                                run.segment_mut(idx).set_name(name.as_str());
                                            }
                                            if ui.button("🗑").clicked() {
                                                to_remove = Some(idx);
                                            }
                                        });
                                    }
                                    if let Some(remove_idx) = to_remove {
                                        let mut new_run = Run::new();
                                        new_run.set_game_name(run.game_name());
                                        new_run.set_category_name(run.category_name());

                                        let mut items: Vec<Segment> =
                                            run.segments().iter().cloned().collect();
                                        if items.len() > 1 {
                                            items.remove(remove_idx);
                                        } else {
                                            items[0] = Segment::new("");
                                        }
                                        for s in items {
                                            new_run.push_segment(s);
                                        }
                                        run = new_run;
                                    }
                                });

                            ui.horizontal(|ui| {
                                ui.text_edit_singleline(&mut self.new_segment_name);
                                if ui.button("+ Add Segment").clicked() {
                                    run.push_segment(Segment::new(self.new_segment_name.as_str()));
                                    self.new_segment_name.clear();
                                }
                            });

                            if let Ok(mut t) = self.timer.write() {
                                let _ = t.set_run(run);
                            }
                        }
                    });
            }
        });

        ui.add_space(6.0);

        // Core Control Bar Panel Footer
        ui.horizontal(|ui| {
            let btn_w = (ui.available_width() - 8.0) / 2.0;
            if ui
                .add_sized([btn_w, 30.0], egui::Button::new("Split / Start"))
                .clicked()
            {
                let mut t = self.timer.write().expect("Lock failure");
                if t.current_phase() == TimerPhase::NotRunning {
                    t.start();
                } else {
                    t.split();
                }
            }
            if ui
                .add_sized([btn_w, 30.0], egui::Button::new("Reset"))
                .clicked()
            {
                self.timer.write().expect("Lock failure").reset(true);
            }
        });
    }
}

fn main() -> eframe::Result {
    let mut run = Run::new();
    run.push_segment(Segment::new(""));
    let timer = Timer::new(run).unwrap();
    let shared_timer: SharedTimer = Arc::new(RwLock::new(timer));

    spawn_evdev_hotkey_thread(Arc::clone(&shared_timer));

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([360.0, 600.0])
            .with_title("LiveSplit-Native"),
        ..Default::default()
    };

    eframe::run_native(
        "LiveSplit",
        native_options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(LiveSplitApp::new(cc, shared_timer)))
        }),
    )
}
