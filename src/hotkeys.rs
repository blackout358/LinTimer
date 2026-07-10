//! Global (works-even-when-unfocused) hotkeys via raw evdev devices.
//!
//! Runs on a background thread so it keeps working while the egui window
//! doesn't have input focus, which is the whole point for a speedrun timer.

use eframe::egui::Context;
use evdev::{Device, EventType, KeyCode};
use livesplit_core::TimerPhase;
use nix::poll::{PollFd, PollFlags, poll};
use parking_lot::RwLock;
use std::os::fd::BorrowedFd;
use std::os::unix::io::AsRawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

use crate::SharedTimer;

pub struct GlobalHotkeys {
    pub split: AtomicU16,
    pub skip: AtomicU16,
    pub reset: AtomicU16,
    pub pause: AtomicU16,
    pub undo: AtomicU16,
    /// When `Some(action)`, the next raw keypress on any device is bound to
    /// that action instead of being treated as a hotkey trigger.
    pub listening_for_action: RwLock<Option<String>>,
    /// Handle to the egui context to force immediate repaints on input.
    pub egui_ctx: RwLock<Option<Context>>,
}

impl GlobalHotkeys {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            split: AtomicU16::new(0),
            skip: AtomicU16::new(0),
            reset: AtomicU16::new(0),
            pause: AtomicU16::new(0),
            undo: AtomicU16::new(0),
            listening_for_action: RwLock::new(None),
            egui_ctx: RwLock::new(None),
        })
    }
}

pub fn linux_code_to_string(code: u16) -> String {
    let ev_key = KeyCode::new(code);
    format!("{:?}", ev_key).replace("KEY_", "")
}

/// Every keyboard-capable device, not just the first one found.
fn enumerate_keyboards() -> Vec<Device> {
    evdev::enumerate()
        .map(|(_, device)| device)
        .filter(|device| {
            device
                .supported_keys()
                .map_or(false, |k| k.contains(KeyCode::KEY_ENTER))
        })
        .filter_map(|device| match device.set_nonblocking(true) {
            Ok(()) => Some(device),
            Err(e) => {
                eprintln!(
                    "speedtimer: couldn't set {:?} non-blocking ({e}), skipping it",
                    device.name()
                );
                None
            }
        })
        .collect()
}

pub fn spawn_evdev_hotkey_thread(timer: SharedTimer, keys: Arc<GlobalHotkeys>) {
    std::thread::spawn(move || {
        let mut devices = enumerate_keyboards();
        if devices.is_empty() {
            eprintln!("speedtimer: no keyboard-capable evdev device found");
            return;
        }

        let mut poll_fds: Vec<PollFd> = devices
            .iter()
            .map(|d| {
                let raw_fd = d.as_raw_fd();
                let borrowed_fd = unsafe { BorrowedFd::borrow_raw(raw_fd) };
                PollFd::new(borrowed_fd, PollFlags::POLLIN)
            })
            .collect();

        loop {
            match poll(&mut poll_fds, nix::poll::PollTimeout::NONE) {
                Ok(_) => {
                    let mut did_update = false;

                    for (i, device) in devices.iter_mut().enumerate() {
                        if let Some(revents) = poll_fds[i].revents() {
                            if revents.contains(PollFlags::POLLIN) {
                                if let Ok(events) = device.fetch_events() {
                                    for event in events {
                                        if event.value() != 1
                                            || event.event_type() != EventType::KEY
                                        {
                                            continue;
                                        }

                                        let pressed_code = event.code();

                                        let mut listen_lock = keys.listening_for_action.write();
                                        if let Some(action) = listen_lock.take() {
                                            match action.as_str() {
                                                "split" => keys
                                                    .split
                                                    .store(pressed_code, Ordering::Relaxed),
                                                "skip" => {
                                                    keys.skip.store(pressed_code, Ordering::Relaxed)
                                                }
                                                "reset" => keys
                                                    .reset
                                                    .store(pressed_code, Ordering::Relaxed),
                                                "pause" => keys
                                                    .pause
                                                    .store(pressed_code, Ordering::Relaxed),
                                                "undo" => {
                                                    keys.undo.store(pressed_code, Ordering::Relaxed)
                                                }
                                                _ => {}
                                            }
                                            did_update = true;
                                            continue;
                                        }
                                        drop(listen_lock);

                                        if pressed_code == keys.split.load(Ordering::Relaxed) {
                                            let mut t = timer.write();
                                            if t.current_phase() == TimerPhase::NotRunning {
                                                t.start();
                                            } else {
                                                t.split();
                                            }
                                            did_update = true;
                                        } else if pressed_code == keys.skip.load(Ordering::Relaxed)
                                        {
                                            timer.write().skip_split();
                                            did_update = true;
                                        } else if pressed_code == keys.reset.load(Ordering::Relaxed)
                                        {
                                            timer.write().reset(true);
                                            did_update = true;
                                        } else if pressed_code == keys.pause.load(Ordering::Relaxed)
                                        {
                                            let mut t = timer.write();
                                            match t.current_phase() {
                                                TimerPhase::Running => t.pause(),
                                                TimerPhase::Paused => t.resume(),
                                                _ => {}
                                            }
                                            did_update = true;
                                        } else if pressed_code == keys.undo.load(Ordering::Relaxed)
                                        {
                                            timer.write().undo_split();
                                            did_update = true;
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if did_update {
                        println!("Did Update");
                        if let Some(ctx) = keys.egui_ctx.read().as_ref() {
                            println!("Drawing");
                            ctx.request_repaint();
                        }
                    }
                }
                Err(nix::errno::Errno::EINTR) => continue,
                Err(e) => {
                    eprintln!("Poll error: {e}");
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
        }
    });
}
