use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use eframe::egui;
use eframe::egui::Color32;

use livesplit_core::layout::{ComponentState, Layout};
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
    layout.push(Box::new(
        livesplit_core::component::detailed_timer::Component::new(),
    ));
    layout.push(livesplit_core::component::previous_segment::Component::new());
    layout.push(livesplit_core::component::sum_of_best::Component::new());
    layout.push(livesplit_core::component::possible_time_save::Component::new());
    layout
}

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

    last_current_split: Option<usize>,
    should_scroll: bool,

    has_unsaved_changes: bool,
    show_exit_dialog: bool,
    allowed_to_close: bool,
}

impl LiveSplitApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        timer: SharedTimer,
        global_keys: Arc<GlobalHotkeys>,
    ) -> Self {
        let mut current_path = None;
        let mut cfg = AppStorage::default();

        let config_file = get_config_path();
        if config_file.exists() {
            if let Ok(stored_str) = std::fs::read_to_string(&config_file) {
                if let Ok(stored) = serde_json::from_str::<AppStorage>(&stored_str) {
                    cfg = stored;
                    if let Some(ref path) = cfg.last_opened_path {
                        if path.exists() {
                            if let Ok(data) = std::fs::read(path) {
                                if let Ok(parsed) = parse_lss(&data, None) {
                                    let mut t = timer.write();
                                    *t = livesplit_core::Timer::new(parsed.run).unwrap();
                                    current_path = Some(path.clone());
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
        *global_keys.egui_ctx.write() = Some(cc.egui_ctx.clone());

        cc.egui_ctx.set_pixels_per_point(cfg.ui_scale);

        let initial_phase = timer.read().current_phase();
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
            last_current_split: None,
            should_scroll: true,
            has_unsaved_changes: false,
            show_exit_dialog: false,
            allowed_to_close: false,
        }
    }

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
        let timer = self.timer.read();
        let current_phase = timer.current_phase();

        if self.last_phase != current_phase {
            if current_phase == TimerPhase::Ended || self.last_phase == TimerPhase::Running {
                self.has_unsaved_changes = true;
            }

            if current_phase == TimerPhase::Ended {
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
        }
        self.last_phase = current_phase;
    }

    fn handle_load(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("LiveSplit Splits", &["lss"])
            .pick_file()
        {
            match std::fs::read(&path) {
                Ok(data) => match parse_lss(&data, None) {
                    Ok(parsed) => {
                        let mut timer = self.timer.write();
                        *timer = livesplit_core::Timer::new(parsed.run).unwrap();
                        self.current_path = Some(path);
                        self.status_message = None;
                        self.has_unsaved_changes = false;
                        self.force_save_state();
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
        if let Some(path) = self.current_path.clone() {
            let timer = self.timer.read();
            match std::fs::File::create(&path) {
                Ok(file) => {
                    let writer = std::io::BufWriter::new(file);
                    if livesplit_core::run::saver::livesplit::save_timer(&timer, IoWrite(writer))
                        .is_err()
                    {
                        self.status_message = Some("Save failed".to_string());
                    } else {
                        self.status_message = None;
                        self.has_unsaved_changes = false;
                        drop(timer);
                        self.force_save_state();
                    }
                }
                Err(e) => self.status_message = Some(format!("Save failed: {e}")),
            }
        } else {
            self.handle_save_as();
        }
    }

    fn handle_save_as(&mut self) {
        let default_path = self
            .current_path
            .clone()
            .unwrap_or_else(|| PathBuf::from("splits.lss"));
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("LiveSplit Splits", &["lss"])
            .set_file_name(default_path.to_string_lossy().as_ref())
            .save_file()
        {
            let timer = self.timer.read();
            match std::fs::File::create(&path) {
                Ok(file) => {
                    let writer = std::io::BufWriter::new(file);
                    if livesplit_core::run::saver::livesplit::save_timer(&timer, IoWrite(writer))
                        .is_err()
                    {
                        self.status_message = Some("Save failed".to_string());
                    } else {
                        self.current_path = Some(path);
                        self.status_message = None;
                        self.has_unsaved_changes = false;
                        drop(timer);
                        self.force_save_state();
                    }
                }
                Err(e) => self.status_message = Some(format!("Save failed: {e}")),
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
            *self.global_keys.listening_for_action.write() = Some(action_id.to_string());
        }

        if is_listening && self.global_keys.listening_for_action.read().is_none() {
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
                if ui.button("Save Splits").clicked() {
                    self.handle_save();
                    ui.close();
                }
                if ui.button("Save Splits As...").clicked() {
                    self.handle_save_as();
                    ui.close();
                }
                ui.separator();
                if ui.button("Clear / New Empty Run").clicked() {
                    let mut t = self.timer.write();
                    let mut new_run = Run::new();
                    new_run.push_segment(Segment::new(""));
                    *t = livesplit_core::Timer::new(new_run).unwrap();
                    self.current_path = None;
                    self.has_unsaved_changes = false;
                    drop(t);
                    self.force_save_state();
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

        let mut run = self.timer.read().run().clone();

        ui.horizontal(|ui| {
            ui.label("Game:");
            let mut game = run.game_name().to_string();
            if ui.text_edit_singleline(&mut game).changed() {
                run.set_game_name(game.as_str());
                self.has_unsaved_changes = true;
            }
            ui.label("Category:");
            let mut cat = run.category_name().to_string();
            if ui.text_edit_singleline(&mut cat).changed() {
                run.set_category_name(cat.as_str());
                self.has_unsaved_changes = true;
            }
        });

        ui.add_space(4.0);

        for idx in 0..run.len() {
            ui.horizontal(|ui| {
                let mut name = run.segment(idx).name().to_string();
                if ui.text_edit_singleline(&mut name).changed() {
                    run.segment_mut(idx).set_name(name.as_str());
                    self.has_unsaved_changes = true;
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
                    self.has_unsaved_changes = true;
                }
            });
        }

        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut self.new_segment_name);
            if ui.button("+ Add Segment").clicked() {
                run.push_segment(Segment::new(self.new_segment_name.as_str()));
                self.new_segment_name.clear();
                self.has_unsaved_changes = true;
            }
        });

        let _ = self.timer.write().set_run(run);
    }

    fn render_ui(&mut self, ui: &mut egui::Ui) {
        self.check_auto_save();

        let mut timer_lock = self.timer.write();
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

        let current_split = layout_state.components.iter().find_map(|component| {
            if let ComponentState::Splits(state) = component {
                state.splits.iter().position(|s| s.is_current_split)
            } else {
                None
            }
        });

        if current_split != self.last_current_split {
            self.last_current_split = current_split;
            self.should_scroll = true;
        }

        egui::Panel::top("menu_bar").show_inside(ui, |ui| {
            ui.add_space(2.0);
            self.draw_menu_bar(ui);
            ui.add_space(2.0);
        });

        if self.editor_open {
            egui::Panel::bottom("editor")
                .resizable(true)
                .default_size(240.0)
                .min_size(100.0)
                .show_inside(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        self.draw_editor(ui, &comparisons);
                    });
                });
        }

        let mut top_components = Vec::new();
        let mut middle_components = Vec::new();
        let mut bottom_components = Vec::new();

        let mut found_splits = false;
        for component in &layout_state.components {
            match component {
                ComponentState::Title(_) => {
                    if !found_splits {
                        top_components.push(component);
                    } else {
                        bottom_components.push(component);
                    }
                }
                ComponentState::Splits(_) => {
                    found_splits = true;
                    middle_components.push(component);
                }
                _ => {
                    if !found_splits {
                        top_components.push(component);
                    } else {
                        bottom_components.push(component);
                    }
                }
            }
        }
        let rows = RowColors {
            even: self.even_row_color,
            odd: self.odd_row_color,
        };

        egui::CentralPanel::default().show_inside(ui, |ui| {
            egui::Frame::new()
                .fill(Color32::from_gray(20))
                .corner_radius(6.0)
                .inner_margin(6.0)
                .show(ui, |ui| {
                    for comp in &top_components {
                        render_component(ui, comp, &rows, &mut self.should_scroll);
                    }

                    ui.add_space(4.0);

                    let mut bottom_height = 0.0;
                    for comp in &bottom_components {
                        bottom_height += match comp {
                            ComponentState::DetailedTimer(_) => 72.0,
                            ComponentState::KeyValue(_) => 28.0,
                            ComponentState::Separator(_) => 8.0,
                            _ => 22.0,
                        };
                    }

                    let available = ui.available_height();
                    let split_height = (available - bottom_height).max(100.0);

                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), split_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("splits_scroll")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for comp in &middle_components {
                                        render_component(ui, comp, &rows, &mut self.should_scroll);
                                    }
                                });
                        },
                    );

                    ui.add_space(6.0);

                    for comp in &bottom_components {
                        render_component(ui, comp, &rows, &mut self.should_scroll);
                    }
                });
        });

        let current_phase = self.timer.read().current_phase();
        if current_phase == TimerPhase::Running {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(52));
        }
    }
}

impl eframe::App for LiveSplitApp {
    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        self.force_save_state();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        if ctx.input(|i| i.viewport().close_requested()) {
            if self.has_unsaved_changes && !self.allowed_to_close {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.show_exit_dialog = true;
            }
        }

        self.render_ui(ui);

        if self.show_exit_dialog {
            egui::Modal::new(egui::Id::new("exit_dialog")).show(&ctx, |ui| {
                ui.heading("Save Changes?");
                ui.add_space(8.0);
                ui.label("This run has unsaved changes. Do you want to save before exiting?");
                ui.add_space(12.0);

                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        self.handle_save();
                        if !self.has_unsaved_changes {
                            self.allowed_to_close = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }

                    if ui.button("Don't Save").clicked() {
                        self.allowed_to_close = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }

                    if ui.button("Cancel").clicked() {
                        self.show_exit_dialog = false;
                    }
                });
            });
        }
    }
}
