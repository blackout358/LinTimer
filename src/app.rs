use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use eframe::egui;
use eframe::egui::Color32;

use livesplit_core::layout::Layout;
use livesplit_core::run::parser::composite::parse as parse_lss;
use livesplit_core::run::saver::livesplit::IoWrite;
use livesplit_core::run::{Run, Segment};
use livesplit_core::{TimerPhase, TimingMethod};

use crate::SharedTimer;
use crate::components::{RowColors, render_component};
use crate::hotkeys::{GlobalHotkeys, linux_code_to_string};
use crate::storage::AppStorage;

fn build_layout() -> Layout {
    let mut layout = Layout::new();
    layout.push(livesplit_core::component::title::Component::new());
    layout.push(livesplit_core::component::splits::Component::new());
    layout.push(livesplit_core::component::timer::Component::new());
    layout.push(livesplit_core::component::previous_segment::Component::new());
    layout.push(livesplit_core::component::sum_of_best::Component::new());
    layout.push(livesplit_core::component::possible_time_save::Component::new());
    layout
}

/// Helper to get the canonical path for config storage: ~/.config/speedtimer/state.json
fn get_config_path() -> PathBuf {
    let home_dir = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    home_dir
        .join(".config")
        .join("speedtimer")
        .join("state.json")
}

pub struct LiveSplitApp {
    timer: SharedTimer,
    layout: Layout,
    last_phase: TimerPhase,
    current_path: Option<PathBuf>,
    editor_open: bool,
    new_segment_name: String,
    status_message: Option<String>,

    even_row_color: Color32,
    odd_row_color: Color32,

    current_comparison: String,
    timing_method: TimingMethod,
    ui_scale: f32,

    global_keys: Arc<GlobalHotkeys>,
    listening_action_name: Option<String>,
}

impl LiveSplitApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        timer: SharedTimer,
        global_keys: Arc<GlobalHotkeys>,
    ) -> Self {
        let mut current_path = None;
        let mut cfg = AppStorage::default();

        // Read configuration directly from disk if available
        let config_file = get_config_path();
        if config_file.exists() {
            if let Ok(stored_str) = std::fs::read_to_string(&config_file) {
                if let Ok(stored) = serde_json::from_str::<AppStorage>(&stored_str) {
                    cfg = stored;
                    if let Some(ref path) = cfg.last_opened_path {
                        if path.exists() {
                            if let Ok(data) = std::fs::read(path) {
                                if let Ok(parsed) = parse_lss(&data, None) {
                                    if let Ok(mut t) = timer.write() {
                                        *t = livesplit_core::Timer::new(parsed.run).unwrap();
                                        current_path = Some(path.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        global_keys
            .split
            .store(cfg.split_key_code, Ordering::Relaxed);
        global_keys.skip.store(cfg.skip_key_code, Ordering::Relaxed);
        global_keys
            .reset
            .store(cfg.reset_key_code, Ordering::Relaxed);
        global_keys
            .pause
            .store(cfg.pause_key_code, Ordering::Relaxed);
        global_keys.undo.store(cfg.undo_key_code, Ordering::Relaxed);

        cc.egui_ctx.set_pixels_per_point(cfg.ui_scale);

        let initial_phase = timer.read().unwrap().current_phase();
        let timing_method = match cfg.timing_method {
            1 => TimingMethod::GameTime,
            _ => TimingMethod::RealTime,
        };

        Self {
            timer,
            layout: build_layout(),
            last_phase: initial_phase,
            current_path,
            editor_open: false,
            new_segment_name: String::new(),
            status_message: None,
            even_row_color: Color32::from_rgba_unmultiplied(
                cfg.even_row_color[0],
                cfg.even_row_color[1],
                cfg.even_row_color[2],
                cfg.even_row_color[3],
            ),
            odd_row_color: Color32::from_rgba_unmultiplied(
                cfg.odd_row_color[0],
                cfg.odd_row_color[1],
                cfg.odd_row_color[2],
                cfg.odd_row_color[3],
            ),
            current_comparison: cfg.current_comparison,
            timing_method,
            ui_scale: cfg.ui_scale,
            global_keys,
            listening_action_name: None,
        }
    }

    /// Manually persist data directly to disk immediately when values change
    fn force_save_state(&self) {
        let config_file = get_config_path();
        if let Some(parent) = config_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        let cache = AppStorage {
            last_opened_path: self.current_path.clone(),
            even_row_color: self.even_row_color.to_array(),
            odd_row_color: self.odd_row_color.to_array(),
            split_key_code: self.global_keys.split.load(Ordering::Relaxed),
            reset_key_code: self.global_keys.reset.load(Ordering::Relaxed),
            skip_key_code: self.global_keys.skip.load(Ordering::Relaxed),
            pause_key_code: self.global_keys.pause.load(Ordering::Relaxed),
            undo_key_code: self.global_keys.undo.load(Ordering::Relaxed),
            current_comparison: self.current_comparison.clone(),
            timing_method: match self.timing_method {
                TimingMethod::GameTime => 1,
                TimingMethod::RealTime => 0,
            },
            ui_scale: self.ui_scale,
        };

        if let Ok(serialized) = serde_json::to_string_pretty(&cache) {
            let _ = std::fs::write(config_file, serialized);
        }
    }

    fn check_auto_save(&mut self) {
        if let Ok(timer) = self.timer.read() {
            let current_phase = timer.current_phase();
            if current_phase == TimerPhase::Ended && self.last_phase != TimerPhase::Ended {
                let home_dir = std::env::var("HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|_| PathBuf::from("."));
                let state_dir = home_dir.join(".local").join("state").join("speedtimer");
                let _ = std::fs::create_dir_all(&state_dir);

                let save_to_path = match &self.current_path {
                    Some(path) => {
                        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
                        state_dir.join(format!("{}.bak", file_name))
                    }
                    None => state_dir.join("unsaved_run.lss.bak"),
                };

                match std::fs::File::create(&save_to_path) {
                    Ok(file) => {
                        let writer = std::io::BufWriter::new(file);
                        if livesplit_core::run::saver::livesplit::save_timer(
                            &timer,
                            IoWrite(writer),
                        )
                        .is_err()
                        {
                            self.status_message = Some("Auto-save failed".to_string());
                        }
                    }
                    Err(e) => {
                        self.status_message = Some(format!("Auto-save failed: {e}"));
                    }
                }
            }
            self.last_phase = current_phase;
        }
    }

    fn handle_load(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("LiveSplit Splits", &["lss"])
            .pick_file()
        {
            match std::fs::read(&path) {
                Ok(data) => match parse_lss(&data, None) {
                    Ok(parsed) => {
                        if let Ok(mut timer) = self.timer.write() {
                            *timer = livesplit_core::Timer::new(parsed.run).unwrap();
                            self.current_path = Some(path);
                            self.status_message = None;
                            self.force_save_state();
                        }
                    }
                    Err(e) => {
                        self.status_message = Some(format!("Couldn't parse splits file: {e}"))
                    }
                },
                Err(e) => self.status_message = Some(format!("Couldn't read file: {e}")),
            }
        }
    }

    fn handle_save(&mut self) {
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
                match std::fs::File::create(&path) {
                    Ok(file) => {
                        let writer = std::io::BufWriter::new(file);
                        if livesplit_core::run::saver::livesplit::save_timer(
                            &timer,
                            IoWrite(writer),
                        )
                        .is_err()
                        {
                            self.status_message = Some("Save failed".to_string());
                        } else {
                            self.current_path = Some(path);
                            self.status_message = None;
                            self.force_save_state();
                        }
                    }
                    Err(e) => self.status_message = Some(format!("Save failed: {e}")),
                }
            }
        }
    }

    fn draw_rebind_button(&mut self, ui: &mut egui::Ui, action_id: &str, current_code: u16) {
        let is_listening = self.listening_action_name.as_deref() == Some(action_id);

        let label = if is_listening {
            "Press any key...".to_string()
        } else {
            linux_code_to_string(current_code)
        };

        if ui.button(label).clicked() {
            self.listening_action_name = Some(action_id.to_string());
            *self.global_keys.listening_for_action.write().unwrap() = Some(action_id.to_string());
        }

        if is_listening
            && self
                .global_keys
                .listening_for_action
                .read()
                .unwrap()
                .is_none()
        {
            self.listening_action_name = None;
            self.force_save_state();
        }
    }

    fn draw_menu_bar(&mut self, ui: &mut egui::Ui) {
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
                        *t = livesplit_core::Timer::new(new_run).unwrap();
                        self.current_path = None;
                        self.force_save_state();
                    }
                    ui.close();
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut self.editor_open, "🛠 Settings & Splits");
                if let Some(msg) = &self.status_message {
                    ui.colored_label(Color32::from_rgb(255, 120, 120), msg);
                }
            });
        });
    }

    fn draw_controls(&mut self, ui: &mut egui::Ui) {
        let btn_w = (ui.available_width() - 18.0) / 4.0;
        ui.horizontal(|ui| {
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
                .add_sized([btn_w, 30.0], egui::Button::new("Pause"))
                .clicked()
            {
                let mut t = self.timer.write().expect("Lock failure");
                match t.current_phase() {
                    TimerPhase::Running => t.pause(),
                    TimerPhase::Paused => t.resume(),
                    _ => {}
                }
            }
            if ui
                .add_sized([btn_w, 30.0], egui::Button::new("Undo"))
                .clicked()
            {
                self.timer.write().expect("Lock failure").undo_split();
            }
            if ui
                .add_sized([btn_w, 30.0], egui::Button::new("Skip"))
                .clicked()
            {
                self.timer.write().expect("Lock failure").skip_split();
            }
        });
        ui.add_space(4.0);
        if ui
            .add_sized([ui.available_width(), 26.0], egui::Button::new("Reset"))
            .clicked()
        {
            self.timer.write().expect("Lock failure").reset(true);
        }
    }

    fn draw_editor(&mut self, ui: &mut egui::Ui, comparisons: &[String]) {
        ui.heading("Global Options");
        ui.horizontal(|ui| {
            ui.label("Even Rows:");
            if ui
                .color_edit_button_srgba(&mut self.even_row_color)
                .changed()
            {
                self.force_save_state();
            }
            ui.label("Odd Rows:");
            if ui
                .color_edit_button_srgba(&mut self.odd_row_color)
                .changed()
            {
                self.force_save_state();
            }
        });

        ui.horizontal(|ui| {
            ui.label("UI Scale:");
            if ui
                .add(egui::Slider::new(&mut self.ui_scale, 0.75..=2.0).step_by(0.05))
                .changed()
            {
                ui.ctx().set_pixels_per_point(self.ui_scale);
                self.force_save_state();
            }
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Timing:");
            if ui
                .selectable_value(&mut self.timing_method, TimingMethod::RealTime, "Real Time")
                .changed()
            {
                self.force_save_state();
            }
            if ui
                .selectable_value(&mut self.timing_method, TimingMethod::GameTime, "Game Time")
                .changed()
            {
                self.force_save_state();
            }

            ui.label("Comparison:");
            let comp_combo = egui::ComboBox::from_id_salt("comparison_select")
                .selected_text(&self.current_comparison)
                .show_ui(ui, |ui| {
                    let mut changed = false;
                    for builtin in [
                        "Personal Best",
                        "Best Segments",
                        "Average Segments",
                        "Worst Segment",
                        "Median Segments",
                        "Balanced PB",
                        "Latest Run",
                    ] {
                        if ui
                            .selectable_value(
                                &mut self.current_comparison,
                                builtin.to_string(),
                                builtin,
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    }
                    for comp in comparisons {
                        if ui
                            .selectable_value(&mut self.current_comparison, comp.clone(), comp)
                            .changed()
                        {
                            changed = true;
                        }
                    }
                    changed
                });

            if comp_combo.inner.unwrap_or(false) {
                self.force_save_state();
            }
        });

        ui.add_space(4.0);
        ui.label("Global Hotkeys:");
        ui.horizontal(|ui| {
            ui.label("Split:");
            self.draw_rebind_button(ui, "split", self.global_keys.split.load(Ordering::Relaxed));
            ui.label("Skip:");
            self.draw_rebind_button(ui, "skip", self.global_keys.skip.load(Ordering::Relaxed));
            ui.label("Undo:");
            self.draw_rebind_button(ui, "undo", self.global_keys.undo.load(Ordering::Relaxed));
        });
        ui.horizontal(|ui| {
            ui.label("Pause:");
            self.draw_rebind_button(ui, "pause", self.global_keys.pause.load(Ordering::Relaxed));
            ui.label("Reset:");
            self.draw_rebind_button(ui, "reset", self.global_keys.reset.load(Ordering::Relaxed));
        });

        ui.separator();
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

            ui.add_space(4.0);

            for idx in 0..run.len() {
                ui.horizontal(|ui| {
                    let mut name = run.segment(idx).name().to_string();
                    if ui.text_edit_singleline(&mut name).changed() {
                        run.segment_mut(idx).set_name(name.as_str());
                    }
                    if ui.button("🗑").clicked() {
                        let mut items: Vec<Segment> = run.segments().iter().cloned().collect();
                        if items.len() > 1 {
                            items.remove(idx);
                        } else {
                            items[0] = Segment::new("");
                        }
                        let mut new_run = Run::new();
                        new_run.set_game_name(run.game_name());
                        new_run.set_category_name(run.category_name());
                        for s in items {
                            new_run.push_segment(s);
                        }
                        run = new_run;
                    }
                });
            }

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
    }
}

impl eframe::App for LiveSplitApp {
    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        // Handled directly inside force_save_state
        self.force_save_state();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.ctx().request_repaint();
        self.check_auto_save();

        let mut timer_lock = self.timer.write().expect("Lock failure");
        timer_lock.set_current_timing_method(self.timing_method);
        let _ = timer_lock.set_current_comparison(self.current_comparison.as_str());
        let snapshot = timer_lock.snapshot();
        let layout_state = self.layout.state(&snapshot);
        let comparisons: Vec<String> = timer_lock
            .run()
            .custom_comparisons()
            .iter()
            .map(|c| c.to_string())
            .collect();
        drop(timer_lock);

        egui::Panel::top("menu_bar").show(ui, |ui| {
            ui.add_space(2.0);
            self.draw_menu_bar(ui);
            ui.add_space(2.0);
        });

        egui::Panel::bottom("controls").show(ui, |ui| {
            ui.add_space(4.0);
            self.draw_controls(ui);
            ui.add_space(4.0);
        });

        if self.editor_open {
            egui::Panel::bottom("editor")
                .resizable(true)
                .default_size(280.0)
                .min_size(120.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        self.draw_editor(ui, &comparisons);
                    });
                });
        }

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .fill(Color32::from_gray(20))
                        .corner_radius(6.0)
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let rows = RowColors {
                                even: self.even_row_color,
                                odd: self.odd_row_color,
                            };
                            for component in &layout_state.components {
                                render_component(ui, component, &rows);
                            }
                        });
                });
        });
    }
}
