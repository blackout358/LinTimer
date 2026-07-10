use eframe::egui;
use egui_plot::{Line, Plot, PlotPoints};
use livesplit_core::{Run, Segment, Timer, TimerPhase};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// The central application struct holding the shared timer state.
struct SpeedrunTimerApp {
    timer: Arc<RwLock<Timer>>,
}

impl SpeedrunTimerApp {
    fn new(timer: Arc<RwLock<Timer>>) -> Self {
        Self { timer }
    }
}

impl eframe::App for SpeedrunTimerApp {
    // eframe 0.35.0 uses `ui` instead of `update` and provides the root panel directly
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Force the UI to redraw continuously to render live milliseconds
        ui.ctx().request_repaint();

        let mut timer_write = self.timer.write().unwrap();

        ui.heading("LiveSplit MVP Linux Edition");
        ui.separator();

        // 1. Timer Display
        let phase = timer_write.current_phase();
        let time_str = match phase {
            TimerPhase::Running | TimerPhase::Ended => {
                // Must take a snapshot to access the current time values safely
                let time = timer_write
                    .snapshot()
                    .current_time()
                    .real_time
                    .unwrap_or_default();
                format!("{:.3}", time.total_seconds())
            }
            TimerPhase::NotRunning => "0.000".to_string(),
            _ => "0.000".to_string(),
        };

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Current Time:").size(24.0));
            ui.label(egui::RichText::new(time_str).size(24.0).strong());
        });

        // 2. Basic Interface Controls (Fallback if evdev fails)
        ui.horizontal(|ui| {
            if ui.button("Start / Split (Space)").clicked() {
                if phase == TimerPhase::NotRunning {
                    timer_write.start();
                } else {
                    timer_write.split();
                }
            }
            if ui.button("Reset").clicked() {
                timer_write.reset(true);
            }
        });

        ui.separator();

        // 3. Segment List Table
        egui::ScrollArea::vertical()
            .max_height(150.0)
            .show(ui, |ui| {
                for (i, segment) in timer_write.run().segments().iter().enumerate() {
                    let name = segment.name();
                    let split_time = segment
                        .split_time()
                        .real_time
                        .map(|t| format!("{:.3}s", t.total_seconds()))
                        .unwrap_or_else(|| "-".to_string());

                    ui.horizontal(|ui| {
                        ui.label(format!("{}.", i + 1));
                        ui.label(name);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(split_time);
                        });
                    });
                }
            });

        ui.separator();

        // 4. Primitive Pace Chart (egui_plot)
        ui.heading("Run Progress Curve");

        let points: PlotPoints = timer_write
            .run()
            .segments()
            .iter()
            .enumerate()
            .filter_map(|(i, segment)| {
                segment
                    .split_time()
                    .real_time
                    .map(|time| [i as f64, time.total_seconds()])
            })
            .collect();

        // egui_plot 0.36.0 requires a series name as the first parameter
        let line = Line::new("Pace", points)
            .color(egui::Color32::from_rgb(0, 255, 100))
            .width(2.0);

        Plot::new("pace_chart")
            .view_aspect(2.0)
            .allow_drag(false)
            .allow_zoom(false)
            .show(ui, |plot_ui| {
                plot_ui.line(line);
            });
    }
}

/// Initialise a basic mock run for the MVP
fn create_dummy_run() -> Run {
    let mut run = Run::new();
    run.set_game_name("Super Mario 64");
    run.set_category_name("16 Star");
    run.push_segment(Segment::new("BoB"));
    run.push_segment(Segment::new("WF"));
    run.push_segment(Segment::new("CCM"));
    run.push_segment(Segment::new("BitDW"));
    run.push_segment(Segment::new("Bowser"));
    run
}

/// Spawns a background thread listening directly to kernel hardware events.
fn spawn_evdev_hotkey_thread(timer: Arc<RwLock<Timer>>) {
    std::thread::spawn(move || {
        let mut target_device = None;
        for path in evdev::enumerate() {
            // evdev 0.12.0 returns the raw device on the second index.
            let device = path.1;
            if device
                .supported_keys()
                .map_or(false, |keys| keys.contains(evdev::Key::KEY_SPACE))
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
                        if event.kind() == evdev::InputEventKind::Key(evdev::Key::KEY_SPACE)
                            && event.value() == 1
                        {
                            let mut t = timer.write().unwrap();
                            if t.current_phase() == TimerPhase::NotRunning {
                                t.start();
                            } else {
                                t.split();
                            }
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

fn main() -> Result<(), eframe::Error> {
    let run = create_dummy_run();
    let timer = Timer::new(run).expect("Run must have at least one segment");
    let shared_timer = Arc::new(RwLock::new(timer));

    spawn_evdev_hotkey_thread(shared_timer.clone());

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([400.0, 500.0])
            .with_always_on_top(),
        ..Default::default()
    };

    eframe::run_native(
        "Livesplit Linux MVP",
        options,
        Box::new(|_cc| Ok(Box::new(SpeedrunTimerApp::new(shared_timer)))),
    )
}

// ==========================================
// TESTING SUITE
// ==========================================
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_run_initialisation() {
        let run = create_dummy_run();
        assert_eq!(run.game_name(), "Super Mario 64");
        assert_eq!(run.category_name(), "16 Star");
        assert_eq!(run.len(), 5);
    }

    #[test]
    fn test_timer_logic() {
        let run = create_dummy_run();
        let mut timer = Timer::new(run).unwrap();

        assert_eq!(timer.current_phase(), TimerPhase::NotRunning);

        timer.start();
        assert_eq!(timer.current_phase(), TimerPhase::Running);

        timer.split();

        let segments = timer.run().segments();
        assert!(segments[0].split_time().real_time.is_some());
        assert!(segments[1].split_time().real_time.is_none());

        timer.reset(false);
        assert_eq!(timer.current_phase(), TimerPhase::NotRunning);
        assert!(timer.run().segments()[0].split_time().real_time.is_none());
    }

    #[test]
    fn test_plot_points_generation() {
        let run = create_dummy_run();
        let mut timer = Timer::new(run).unwrap();

        timer.start();
        std::thread::sleep(Duration::from_millis(10));
        timer.split();

        let segments = timer.run().segments();
        let points: Vec<[f64; 2]> = segments
            .iter()
            .enumerate()
            .filter_map(|(i, segment)| {
                segment
                    .split_time()
                    .real_time
                    .map(|time| [i as f64, time.total_seconds()])
            })
            .collect();

        assert_eq!(points.len(), 1);
        assert_eq!(points[0][0], 0.0);
        assert!(points[0][1] > 0.0);
    }
}
