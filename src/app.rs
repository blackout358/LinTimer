use ecolor::Color32;
use eframe::egui;
use livesplit_core::component::layout::ComponentState;
use parking_lot::RwLock;
use std::sync::Arc;

use crate::components::render_component;
use crate::hotkeys::GlobalHotkeys;
use crate::theme::RowColors;

// Dummy helper functions - replace with your actual implementations if imported differently
fn linux_code_to_string(code: u16) -> String {
    format!("Key {}", code)
}

pub struct LiveSplitApp {
    timer: Arc<RwLock<livesplit_core::Timer>>,
    global_keys: Arc<GlobalHotkeys>,
    layout: livesplit_core::Layout,
    timing_method: livesplit_core::TimingMethod,
    current_comparison: String,
    listening_action_name: Option<String>,
    status_message: Option<String>,
    editor_open: bool,
    even_row_color: Color32,
    odd_row_color: Color32,

    // Caching fields to eliminate 127% CPU thrashing
    cached_layout_state: livesplit_core::component::layout::State,
    last_layout_update: std::time::Instant,
}

impl LiveSplitApp {
    fn check_auto_save(&mut self) {
        // Your existing auto save logic goes here
    }

    fn force_save_state(&mut self) {
        // Your existing force save logic goes here
    }

    fn draw_editor(&mut self, ui: &mut egui::Ui, comparisons: &[String]) {
        // Your existing layout editor UI logic goes here
    }

    fn draw_menu_bar(&mut self, ui: &mut egui::Ui) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.toggle_value(&mut self.editor_open, "🛠 Settings & Splits");
            if let Some(msg) = &self.status_message {
                // Fixed: Clear standard RGB usage, bypassing non-existent with_alpha methods
                ui.colored_label(Color32::from_rgb(255, 120, 120), msg);
            }
        });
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

    pub fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.check_auto_save();

        let now = std::time::Instant::now();
        let is_running = self.timer.read().current_phase() == livesplit_core::TimerPhase::Running;

        // OPTIMISATION: Only update the heavy LiveSplit layout engine if 33ms (30 FPS)
        // has passed while running, or if we don't have an initial state.
        if !is_running || now.duration_since(self.last_layout_update).as_millis() >= 33 {
            let mut timer_lock = self.timer.write();
            timer_lock.set_current_timing_method(self.timing_method);
            let _ = timer_lock.set_current_comparison(self.current_comparison.as_str());

            let snapshot = timer_lock.snapshot();
            // Cache the calculated state safely
            self.cached_layout_state = self.layout.state(&snapshot);
            self.last_layout_update = now;

            drop(timer_lock);
        }

        // Fetch custom comparisons from a lightweight read lock
        let comparisons: Vec<String> = self
            .timer
            .read()
            .run()
            .custom_comparisons()
            .iter()
            .map(|c| c.to_string())
            .collect();

        egui::Panel::top("menu_bar").show(ui, |ui| {
            ui.add_space(2.0);
            self.draw_menu_bar(ui);
            ui.add_space(2.0);
        });

        if self.editor_open {
            egui::Panel::bottom("editor")
                .resizable(true)
                .default_size(240.0)
                .min_size(100.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        self.draw_editor(ui, &comparisons);
                    });
                });
        }

        let mut top_components = Vec::new();
        let mut middle_components = Vec::new();
        let mut bottom_components = Vec::new();

        let mut found_splits = false;
        // Use the cached layout state directly instead of computing it every framework frame pass
        for component in &self.cached_layout_state.components {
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

        egui::CentralPanel::default().show(ui, |ui| {
            egui::Frame::new()
                .fill(Color32::from_gray(20))
                .corner_radius(6.0)
                .inner_margin(6.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());

                    for comp in top_components {
                        render_component(ui, comp, &rows);
                    }

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                        for comp in bottom_components.iter().rev() {
                            render_component(ui, comp, &rows);
                        }

                        if !middle_components.is_empty() {
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    for comp in middle_components {
                                        render_component(ui, comp, &rows);
                                    }
                                });
                        }
                    });
                });
        });

        // Smart frame pacing: Only request an active update if the clock is running
        if is_running {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
    }
}
