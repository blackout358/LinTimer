//! A Linux-native LiveSplit replica built on `eframe` + `livesplit-core`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, RwLock};

use eframe::egui;
use eframe::egui::{Color32, RichText};

use evdev::{InputEventKind, Key as EvdevKey};

use livesplit_core::layout::{ComponentState, Layout};
use livesplit_core::run::parser::composite::parse as parse_lss;
use livesplit_core::run::saver::livesplit::IoWrite;
use livesplit_core::run::{Run, Segment};
use livesplit_core::settings::SemanticColor;
use livesplit_core::{Timer, TimerPhase, TimingMethod};

type SharedTimer = Arc<RwLock<Timer>>;

struct GlobalHotkeys {
    split: AtomicU16,
    skip: AtomicU16,
    reset: AtomicU16,
    // Used to intercept the next raw OS key press dynamically
    listening_for_action: Arc<RwLock<Option<String>>>,
}

// ---------------------------------------------------------------------------
// Global Hotkeys via evdev (Background Thread Execution Loop)
// ---------------------------------------------------------------------------

fn spawn_evdev_hotkey_thread(timer: SharedTimer, keys: Arc<GlobalHotkeys>) {
    let listening_clone = Arc::clone(&keys.listening_for_action);
    std::thread::spawn(move || {
        let mut target_device = None;
        for path in evdev::enumerate() {
            let device = path.1;
            if device
                .supported_keys()
                .map_or(false, |k| k.contains(EvdevKey::KEY_SPACE))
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

                        if let InputEventKind::Key(pressed_raw_key) = event.kind() {
                            let pressed_code = pressed_raw_key.code();

                            // If the UI is waiting to rebind a key, intercept it here directly from the hardware
                            let mut listen_lock = listening_clone.write().unwrap();
                            if let Some(action) = listen_lock.take() {
                                match action.as_str() {
                                    "split" => keys.split.store(pressed_code, Ordering::Relaxed),
                                    "skip" => keys.skip.store(pressed_code, Ordering::Relaxed),
                                    "reset" => keys.reset.store(pressed_code, Ordering::Relaxed),
                                    _ => {}
                                }
                                continue;
                            }

                            if pressed_code == keys.split.load(Ordering::Relaxed) {
                                let mut t = timer.write().unwrap();
                                if t.current_phase() == TimerPhase::NotRunning {
                                    t.start();
                                } else {
                                    t.split();
                                }
                            } else if pressed_code == keys.skip.load(Ordering::Relaxed) {
                                timer.write().unwrap().skip_split();
                            } else if pressed_code == keys.reset.load(Ordering::Relaxed) {
                                timer.write().unwrap().reset(true);
                            }
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Native Scancode Mapping Conversions via Linux evdev
// ---------------------------------------------------------------------------

fn linux_code_to_string(code: u16) -> String {
    let ev_key = EvdevKey::new(code);
    format!("{:?}", ev_key).replace("KEY_", "")
}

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
// Configuration Profiles Storage
// ---------------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize)]
struct AppStorage {
    last_opened_path: Option<PathBuf>,
    even_row_color: [u8; 4],
    odd_row_color: [u8; 4],
    split_key_code: u16,
    reset_key_code: u16,
    skip_key_code: u16,
    current_comparison: String,
    timing_method: usize,
}

impl Default for AppStorage {
    fn default() -> Self {
        Self {
            last_opened_path: None,
            even_row_color: [25, 25, 25, 255],
            odd_row_color: [32, 32, 32, 255],
            split_key_code: EvdevKey::KEY_SPACE.code(),
            reset_key_code: EvdevKey::KEY_BACKSPACE.code(),
            skip_key_code: EvdevKey::KEY_S.code(),
            current_comparison: "Personal Best".to_string(),
            timing_method: 0,
        }
    }
}

struct LiveSplitApp {
    timer: SharedTimer,
    layout: Layout,
    last_phase: TimerPhase,
    current_path: Option<PathBuf>,
    editor_open: bool,
    new_segment_name: String,

    even_row_color: Color32,
    odd_row_color: Color32,

    current_comparison: String,
    timing_method: TimingMethod,

    global_keys: Arc<GlobalHotkeys>,
    listening_action_name: Option<String>,
}

impl LiveSplitApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        timer: SharedTimer,
        global_keys: Arc<GlobalHotkeys>,
    ) -> Self {
        let mut current_path = None;
        let mut storage_config = AppStorage::default();

        if let Some(storage) = cc.storage {
            if let Some(stored_str) = storage.get_string("speedtimer_state") {
                if let Ok(stored_data) = serde_json::from_str::<AppStorage>(&stored_str) {
                    storage_config = stored_data;
                    if let Some(ref path) = storage_config.last_opened_path {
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

        global_keys
            .split
            .store(storage_config.split_key_code, Ordering::Relaxed);
        global_keys
            .skip
            .store(storage_config.skip_key_code, Ordering::Relaxed);
        global_keys
            .reset
            .store(storage_config.reset_key_code, Ordering::Relaxed);

        let initial_phase = timer.read().unwrap().current_phase();
        let timing_method = match storage_config.timing_method {
            1 => TimingMethod::GameTime,
            _ => TimingMethod::RealTime,
        };

        Self {
            timer,
            layout: Layout::default_layout(),
            last_phase: initial_phase,
            current_path,
            editor_open: false,
            new_segment_name: String::new(),
            even_row_color: Color32::from_rgba_unmultiplied(
                storage_config.even_row_color[0],
                storage_config.even_row_color[1],
                storage_config.even_row_color[2],
                storage_config.even_row_color[3],
            ),
            odd_row_color: Color32::from_rgba_unmultiplied(
                storage_config.odd_row_color[0],
                storage_config.odd_row_color[1],
                storage_config.odd_row_color[2],
                storage_config.odd_row_color[3],
            ),
            current_comparison: storage_config.current_comparison,
            timing_method,
            global_keys,
            listening_action_name: None,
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
                let total_w = ui.available_width();
                let data_col_w = 75.0;

                ui.vertical(|ui| {
                    if let Some(labels) = &state.column_labels {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("  Segment")
                                    .color(Color32::from_gray(130))
                                    .small(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_space(4.0);
                                    for label in labels.iter().rev() {
                                        ui.set_width(data_col_w);
                                        ui.label(
                                            RichText::new(&**label)
                                                .color(Color32::from_gray(130))
                                                .small(),
                                        );
                                    }
                                },
                            );
                        });
                    }

                    for (idx, split) in state.splits.iter().enumerate() {
                        let row_bg = if split.is_current_split {
                            Color32::from_rgba_unmultiplied(255, 255, 255, 20)
                        } else if idx % 2 == 0 {
                            self.even_row_color
                        } else {
                            self.odd_row_color
                        };

                        let name_text = RichText::new(format!("  {}", split.name));
                        let label_text = if split.is_current_split {
                            name_text.strong().color(Color32::WHITE)
                        } else {
                            name_text.color(Color32::from_gray(200))
                        };

                        let (rect, _response) =
                            ui.allocate_exact_size(egui::vec2(total_w, 24.0), egui::Sense::hover());

                        ui.painter().rect_filled(rect, 2.0, row_bg);

                        let mut child_ui = ui.new_child(
                            egui::UiBuilder::default()
                                .max_rect(rect)
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );

                        child_ui.horizontal(|ui| {
                            ui.label(label_text);
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_space(6.0);
                                    for column in split.columns.iter().rev() {
                                        ui.set_width(data_col_w);
                                        let color = semantic_color(column.semantic_color);
                                        ui.label(
                                            RichText::new(&*column.value)
                                                .monospace()
                                                .color(color)
                                                .strong(),
                                        );
                                    }
                                },
                            );
                        });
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

    fn draw_rebind_button(&mut self, ui: &mut egui::Ui, action_id: &str, current_code: u16) {
        let is_listening = self.listening_action_name.as_deref() == Some(action_id);

        // Sync button text state with the evdev background flag
        if !is_listening
            && self
                .global_keys
                .listening_for_action
                .read()
                .unwrap()
                .is_none()
        {
            // Rebinding completed by thread
        }

        let label = if is_listening {
            "Press any key...".to_string()
        } else {
            linux_code_to_string(current_code)
        };

        if ui.button(label).clicked() {
            self.listening_action_name = Some(action_id.to_string());
            *self.global_keys.listening_for_action.write().unwrap() = Some(action_id.to_string());
        }

        // Clean up UI local tracking variable if background thread completed interception
        if is_listening
            && self
                .global_keys
                .listening_for_action
                .read()
                .unwrap()
                .is_none()
        {
            self.listening_action_name = None;
        }
    }
}

impl eframe::App for LiveSplitApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let cache = AppStorage {
            last_opened_path: self.current_path.clone(),
            even_row_color: self.even_row_color.to_array(),
            odd_row_color: self.odd_row_color.to_array(),
            split_key_code: self.global_keys.split.load(Ordering::Relaxed),
            reset_key_code: self.global_keys.reset.load(Ordering::Relaxed),
            skip_key_code: self.global_keys.skip.load(Ordering::Relaxed),
            current_comparison: self.current_comparison.clone(),
            timing_method: match self.timing_method {
                TimingMethod::GameTime => 1,
                TimingMethod::RealTime => 0,
            },
        };
        if let Ok(serialized) = serde_json::to_string(&cache) {
            storage.set_string("speedtimer_state", serialized);
        }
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
                ui.toggle_value(&mut self.editor_open, "🛠 Settings & Splits");
            });
        });

        ui.add_space(4.0);

        ui.vertical(|ui| {
            let scroll_height = if self.editor_open {
                ui.available_height() - 310.0
            } else {
                ui.available_height() - 48.0
            };

            egui::ScrollArea::vertical()
                .max_height(scroll_height)
                .auto_shrink([false, false])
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

            if self.editor_open {
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(Color32::from_gray(28))
                    .corner_radius(6.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());

                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .show(ui, |ui| {
                                ui.heading("Global Options");
                                ui.horizontal(|ui| {
                                    ui.label("Even Rows:");
                                    ui.color_edit_button_srgba(&mut self.even_row_color);
                                    ui.label("Odd Rows:");
                                    ui.color_edit_button_srgba(&mut self.odd_row_color);
                                });

                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label("Timing:");
                                    ui.selectable_value(
                                        &mut self.timing_method,
                                        TimingMethod::RealTime,
                                        "Real Time",
                                    );
                                    ui.selectable_value(
                                        &mut self.timing_method,
                                        TimingMethod::GameTime,
                                        "Game Time",
                                    );

                                    ui.label("Comparison:");
                                    egui::ComboBox::from_id_salt("comparison_select")
                                        .selected_text(&self.current_comparison)
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut self.current_comparison,
                                                "Personal Best".to_string(),
                                                "Personal Best",
                                            );
                                            ui.selectable_value(
                                                &mut self.current_comparison,
                                                "Best Segments".to_string(),
                                                "Best Segments",
                                            );
                                            ui.selectable_value(
                                                &mut self.current_comparison,
                                                "Average Segments".to_string(),
                                                "Average Segments",
                                            );
                                            for comp in &comparisons {
                                                ui.selectable_value(
                                                    &mut self.current_comparison,
                                                    comp.clone(),
                                                    comp,
                                                );
                                            }
                                        });
                                });

                                ui.add_space(4.0);
                                ui.label("Global Hotkeys:");
                                ui.horizontal(|ui| {
                                    ui.label("Split:");
                                    self.draw_rebind_button(
                                        ui,
                                        "split",
                                        self.global_keys.split.load(Ordering::Relaxed),
                                    );

                                    ui.label("Skip:");
                                    self.draw_rebind_button(
                                        ui,
                                        "skip",
                                        self.global_keys.skip.load(Ordering::Relaxed),
                                    );

                                    ui.label("Reset:");
                                    self.draw_rebind_button(
                                        ui,
                                        "reset",
                                        self.global_keys.reset.load(Ordering::Relaxed),
                                    );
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
                                                let mut items: Vec<Segment> =
                                                    run.segments().iter().cloned().collect();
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
                                            run.push_segment(Segment::new(
                                                self.new_segment_name.as_str(),
                                            ));
                                            self.new_segment_name.clear();
                                        }
                                    });

                                    if let Ok(mut t) = self.timer.write() {
                                        let _ = t.set_run(run);
                                    }
                                }
                            });
                    });
            }
        });

        ui.add_space(6.0);

        ui.horizontal(|ui| {
            let btn_w = (ui.available_width() - 12.0) / 3.0;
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
                .add_sized([btn_w, 30.0], egui::Button::new("Skip"))
                .clicked()
            {
                self.timer.write().expect("Lock failure").skip_split();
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

    let global_keys = Arc::new(GlobalHotkeys {
        split: AtomicU16::new(0),
        skip: AtomicU16::new(0),
        reset: AtomicU16::new(0),
        listening_for_action: Arc::new(RwLock::new(None)),
    });

    spawn_evdev_hotkey_thread(Arc::clone(&shared_timer), Arc::clone(&global_keys));

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([360.0, 640.0])
            .with_title("LiveSplit-Native"),
        ..Default::default()
    };

    eframe::run_native(
        "LiveSplit",
        native_options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(LiveSplitApp::new(cc, shared_timer, global_keys)))
        }),
    )
}
