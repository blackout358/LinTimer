use eframe::egui::{self, Color32, RichText};
use livesplit_core::layout::ComponentState;

use crate::theme::{join_title_line, semantic_color};

pub struct RowColors {
    pub even: Color32,
    pub odd: Color32,
}

pub fn render_component(
    ui: &mut egui::Ui,
    component: &ComponentState,
    rows: &RowColors,
    should_scroll: &mut bool,
) {
    match component {
        ComponentState::Title(state) => {
            let line1 = join_title_line(&state.line1);
            let line2 = join_title_line(&state.line2);

            ui.vertical_centered(|ui| {
                ui.add_space(4.0);

                // This horizontal layout handles the "Line 1" row containing the Title and Attempts
                ui.horizontal(|ui| {
                    // Invisible spacer to help keep the title centred
                    // ui.add_sized([40.0, 1.0], egui::Label::new(""));

                    ui.with_layout(
                        egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                        |ui| {
                            ui.label(
                                RichText::new(line1)
                                    .size(18.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                        },
                    );

                    // Push the attempt count to the far right of the first line
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{}", state.attempts.unwrap()))
                                .size(12.0)
                                .color(Color32::from_gray(140)),
                        );
                    });
                });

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

            ui.horizontal(|ui| {
                ui.set_height(52.0);

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(&*state.fraction)
                            .monospace()
                            .size(24.0)
                            .color(color),
                    );

                    ui.label(
                        RichText::new(&*state.time)
                            .monospace()
                            .size(46.0)
                            .strong()
                            .color(color),
                    );
                });
            });
        }
        ComponentState::DetailedTimer(state) => {
            // 1. Render the main run timer
            //
            let color = semantic_color(state.timer.semantic_color);
            let time = &state.timer.time;
            let fraction = &state.timer.fraction;

            let seg_time = &state.segment_timer.time;
            let seg_frac = &state.segment_timer.fraction;
            // ui.label(RichText::new(time).size(46.0).monospace());
            ui.horizontal(|ui| {
                ui.set_height(52.0);

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(fraction).monospace().size(24.0).color(color));

                    ui.label(
                        RichText::new(time)
                            .monospace()
                            .size(46.0)
                            .strong()
                            .color(color),
                    );
                });
            });

            ui.horizontal(|ui| {
                ui.set_height(32.0);

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(seg_frac)
                            .monospace()
                            .size(14.0)
                            .color(Color32::GRAY),
                    );

                    ui.label(
                        RichText::new(seg_time)
                            .monospace()
                            .size(28.0)
                            .strong()
                            .color(Color32::GRAY),
                    );
                });
            });
        }

        // Covers Previous Segment / Sum of Best / Possible Time Save too.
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
            // Scale the data columns with the window instead of a fixed
            // pixel width, so narrow/wide windows both look reasonable.
            let num_cols = state
                .column_labels
                .as_ref()
                .map(|l| l.len())
                .unwrap_or(1)
                .max(1);
            let data_col_w = ((total_w * 0.55) / num_cols as f32).clamp(55.0, 110.0);

            ui.vertical(|ui| {
                if let Some(labels) = &state.column_labels {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("  Segment")
                                .color(Color32::from_gray(130))
                                .small(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_space(4.0);
                            for label in labels.iter().rev() {
                                ui.add_sized(
                                    [data_col_w, 16.0],
                                    egui::Label::new(
                                        RichText::new(&**label)
                                            .color(Color32::from_gray(130))
                                            .small(),
                                    ),
                                );
                            }
                        });
                    });
                }

                for (idx, split) in state.splits.iter().enumerate() {
                    let row_bg = if split.is_current_split {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 20)
                    } else if idx % 2 == 0 {
                        rows.even
                    } else {
                        rows.odd
                    };

                    let name_text = RichText::new(format!("  {}", split.name));
                    let label_text = if split.is_current_split {
                        name_text.strong().color(Color32::WHITE)
                    } else {
                        name_text.color(Color32::from_gray(200))
                    };

                    let row = ui.scope(|ui| {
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
                                        let color = semantic_color(column.semantic_color);
                                        ui.add_sized(
                                            [data_col_w, 24.0],
                                            egui::Label::new(
                                                RichText::new(&*column.value)
                                                    .monospace()
                                                    .color(color)
                                                    .strong(),
                                            ),
                                        );
                                    }
                                },
                            );
                        });
                    });

                    if split.is_current_split && *should_scroll {
                        row.response.scroll_to_me(Some(egui::Align::Center));
                        *should_scroll = false
                    }
                }
            });
        }

        ComponentState::Separator(_) => {
            ui.separator();
        }

        _ => {}
    }
}
