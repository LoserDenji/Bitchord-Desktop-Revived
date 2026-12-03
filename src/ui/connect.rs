//! UI page and per-frame playback bridge for BitChord LAN Connect.

use std::sync::atomic::Ordering;
use std::time::Duration;

use egui::{Color32, CornerRadius, Rect, RichText, Sense, Ui, pos2, vec2};

use super::pages::{divider, page_title, section_label, setting_row, settings_card, toggle};
use super::widgets::pill;
use super::{App, Repeat};
use crate::audio::AudioCmd;
use crate::connect::{
    ConnectCommand, ConnectHost, ConnectSnapshot, REPEAT_ALL, REPEAT_OFF, REPEAT_ONE,
};
use crate::model::Track;
use crate::theme::{self, icon};

pub struct ConnectUi {
    pub host: ConnectHost,
    name_input: String,
    pin_input: String,
    pin_feedback: Option<(String, bool)>,
    qr_cache: Option<(String, usize, Vec<bool>)>,
}

impl ConnectUi {
    pub fn new(backend: &crate::backend::Backend) -> Self {
        let mut host = ConnectHost::new(backend.data_dir().to_owned(), backend.wake_arc());
        let snap = host.snapshot();
        if snap.enabled {
            host.start(backend);
        }
        Self {
            host,
            name_input: snap.device_name,
            pin_input: snap.pin,
            pin_feedback: None,
            qr_cache: None,
        }
    }

    pub fn active_remote_name(&self) -> Option<String> {
        self.host.snapshot().connected_clients.first().map(|c| c.client_name.clone())
    }
}

/// Runs once per frame in `App::update`: executes incoming phone commands and broadcasts
/// local playback/queue changes back to connected Android clients.
pub fn tick(app: &mut App, ctx: &egui::Context) {
    let cmds: Vec<ConnectCommand> = app.connect.host.commands().try_iter().collect();
    for cmd in cmds {
        apply_command(app, cmd);
    }

    let snap_connected = !app.connect.host.snapshot().connected_clients.is_empty();
    let is_playing = app.playing();
    let buffering = app.buffering;
    let shown = app.shown().cloned();
    let pos_ms = app
        .resume_at
        .unwrap_or_else(|| app.audio.status.position_smooth())
        .as_millis() as i64;
    let dur_ms = app
        .audio
        .status
        .duration()
        .map(|d| d.as_millis() as i64)
        .or_else(|| shown.as_ref().and_then(|t| t.duration).map(|s| s as i64 * 1000))
        .unwrap_or(0);
    let volume = app.audio.volume();
    let repeat_mode = match app.queue.repeat {
        Repeat::Off => REPEAT_OFF,
        Repeat::One => REPEAT_ONE,
        Repeat::All => REPEAT_ALL,
    };
    let shuffle = app.queue.shuffled();

    app.connect.host.publish_playback(
        &app.queue.tracks,
        app.queue.index,
        shown.as_ref(),
        is_playing,
        buffering,
        pos_ms,
        dur_ms,
        volume,
        repeat_mode,
        shuffle,
    );

    if snap_connected && (is_playing || buffering) {
        ctx.request_repaint_after(Duration::from_secs(2));
    }
}

fn apply_command(app: &mut App, cmd: ConnectCommand) {
    match cmd {
        ConnectCommand::Play => {
            if !app.playing() && !app.buffering {
                app.toggle();
            }
        }
        ConnectCommand::Pause => {
            if app.playing() || app.buffering {
                app.toggle();
            }
        }
        ConnectCommand::TogglePlayPause => {
            app.toggle();
        }
        ConnectCommand::Stop => {
            if app.playing() || app.buffering {
                app.audio.send(AudioCmd::Pause);
            }
            app.seek_to(Duration::ZERO);
        }
        ConnectCommand::Seek(ms) => {
            app.seek_to(Duration::from_millis(ms.max(0) as u64));
        }
        ConnectCommand::Next => {
            app.next();
        }
        ConnectCommand::Previous => {
            app.prev();
        }
        ConnectCommand::SetVolume(v) => {
            app.audio.set_volume(v.clamp(0.0, 1.0));
        }
        ConnectCommand::SetRepeat(mode) => {
            app.queue.repeat = match mode.to_ascii_uppercase().as_str() {
                "ONE" => Repeat::One,
                "ALL" => Repeat::All,
                _ => Repeat::Off,
            };
        }
        ConnectCommand::SetShuffle(want) => {
            if app.queue.shuffled() != want {
                app.shuffle_toggle();
            }
        }
        ConnectCommand::LoadQueue { tracks, index, position_ms, play, repeat_mode } => {
            if tracks.is_empty() {
                return;
            }
            let existing: std::collections::HashMap<String, Track> = app
                .queue
                .tracks
                .iter()
                .map(|t| (t.id.clone(), t.clone()))
                .collect();
            let songs: Vec<Track> = tracks
                .into_iter()
                .map(|wire| {
                    if let Some(known) = existing.get(&wire.video_id) {
                        known.clone()
                    } else {
                        wire.into_track()
                    }
                })
                .collect();
            let safe_index = index.min(songs.len().saturating_sub(1));
            app.queue.adopt(songs, safe_index, None);
            if let Some(mode) = repeat_mode {
                app.queue.repeat = match mode.to_ascii_uppercase().as_str() {
                    "ONE" => Repeat::One,
                    "ALL" => Repeat::All,
                    _ => Repeat::Off,
                };
            }
            let at = Duration::from_millis(position_ms.max(0) as u64);
            if play {
                app.play_current_at(at, true);
            } else {
                app.audio.send(AudioCmd::Stop);
                app.buffering = false;
                app.resume_at = Some(at);
                app.audio.status.position_ms.store(at.as_millis() as u64, Ordering::Relaxed);
                if let Some(track) = app.current().cloned() {
                    app.audio
                        .status
                        .duration_ms
                        .store(track.duration.map_or(0, |d| d as u64 * 1000), Ordering::Relaxed);
                    app.request_art();
                }
            }
        }
        ConnectCommand::UpdateUpcoming(tracks) => {
            let Some(cur_idx) = app.queue.index else { return };
            let existing: std::collections::HashMap<String, Track> = app
                .queue
                .tracks
                .iter()
                .map(|t| (t.id.clone(), t.clone()))
                .collect();
            let upcoming: Vec<Track> = tracks
                .into_iter()
                .map(|wire| {
                    if let Some(known) = existing.get(&wire.video_id) {
                        known.clone()
                    } else {
                        wire.into_track()
                    }
                })
                .collect();
            app.queue.tracks.truncate(cur_idx + 1);
            app.queue.tracks.extend(upcoming);
            app.queue.shuffle_original = None;
            app.prefetch_next();
        }
        ConnectCommand::JumpTo { video_id, index, position_ms, play } => {
            let target = index
                .filter(|&i| i < app.queue.tracks.len() && (video_id.is_empty() || app.queue.tracks[i].id == video_id))
                .or_else(|| {
                    if video_id.is_empty() {
                        None
                    } else {
                        app.queue.tracks.iter().position(|t| t.id == video_id)
                    }
                })
                .or_else(|| index.filter(|&i| i < app.queue.tracks.len()));
            let Some(target_idx) = target else { return };
            app.queue.index = Some(target_idx);
            let at = Duration::from_millis(position_ms.max(0) as u64);
            if play {
                app.play_current_at(at, true);
            } else {
                app.audio.send(AudioCmd::Stop);
                app.buffering = false;
                app.resume_at = Some(at);
                app.audio.status.position_ms.store(at.as_millis() as u64, Ordering::Relaxed);
                app.request_art();
            }
        }
    }
}

/// Settings › Connect (LAN Remote) page.
pub fn page(app: &mut App, ui: &mut Ui) {
    let snap = app.connect.host.snapshot();
    let avail = ui.available_width();
    let w = avail.min(720.0);

    ui.horizontal(|ui| {
        ui.add_space(((avail - w) / 2.0).max(0.0));
        ui.vertical(|ui| {
            ui.set_width(w);
            page_title(ui, "Connect (LAN Remote)");
            ui.add_space(4.0);
            dim(
                ui,
                "Control playback on this PC from BitChord Android over your local Wi-Fi or Tailscale VPN. Audio stays local on PC.",
            );
            ui.add_space(12.0);

            host_controls_card(app, ui, &snap);
            ui.add_space(14.0);

            if snap.enabled {
                pairing_card(app, ui, &snap);
                ui.add_space(14.0);
            }

            paired_devices_card(app, ui, &snap);
        });
    });
}

fn host_controls_card(app: &mut App, ui: &mut Ui, snap: &ConnectSnapshot) {
    let status_line = if !snap.enabled {
        "Remote control is disabled.".to_owned()
    } else if let Some(err) = &snap.last_error {
        format!("Error: {err}")
    } else if snap.running {
        let host = snap.primary_address().unwrap_or("0.0.0.0");
        let mdns = if snap.mdns_active { "mDNS active" } else { "manual IP only" };
        format!("Listening on {host}:{} · {mdns}", snap.port)
    } else {
        "Starting server…".to_owned()
    };

    settings_card(ui, |ui| {
        let mut enabled = snap.enabled;
        setting_row(ui, "Allow remote control on local network", Some(&status_line), |ui| {
            if toggle(ui, &mut enabled, "Allow remote control on local network").changed() {
                app.connect.host.set_enabled(enabled, &app.backend);
            }
        });
        divider(ui);
        setting_row(
            ui,
            "PC name shown on Android",
            Some("How this computer appears in BitChord Android's Audio Output & Connect screens."),
            |ui| {
                ui.horizontal(|ui| {
                    input_box(ui, &mut app.connect.name_input, "BitChord PC", 64, 190.0);
                    let changed = app.connect.name_input.trim() != snap.device_name;
                    if pill(ui, "Save", None, changed).clicked() {
                        let name = app.connect.name_input.clone();
                        app.connect.host.set_device_name(&name);
                        app.connect.name_input = app.connect.host.snapshot().device_name;
                        app.toast("Saved PC name");
                    }
                });
            },
        );
    });
}

fn pairing_card(app: &mut App, ui: &mut Ui, snap: &ConnectSnapshot) {
    section_label(ui, "Pair a new Android device", None);
    settings_card(ui, |ui| {
        ui.add_space(12.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 168.0).max(240.0));
                dim(
                    ui,
                    "Open BitChord Android → Settings → Connect (LAN Remote) or Player → Audio Output → BitChord PC, then enter this PIN.",
                );
                ui.add_space(10.0);
                ui.label(
                    RichText::new("PAIRING PIN (SAVED ACROSS RESTARTS)")
                        .font(theme::semibold(11.0))
                        .color(theme::text_faint()),
                );
                ui.add_space(2.0);
                let spaced_pin = format_pin_display(&snap.pin);
                ui.label(RichText::new(spaced_pin).font(theme::bold(28.0)).color(theme::text()));
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    input_box(ui, &mut app.connect.pin_input, "4–6 digit PIN", 6, 130.0);
                    let dirty = app.connect.pin_input.trim() != snap.pin;
                    if pill(ui, "Save", None, dirty).clicked() {
                        let raw = app.connect.pin_input.clone();
                        match app.connect.host.set_custom_pin(&raw) {
                            Ok(saved) => {
                                app.connect.pin_input = saved;
                                app.connect.pin_feedback = Some(("Saved custom PIN".to_owned(), true));
                            }
                            Err(msg) => {
                                app.connect.pin_feedback = Some((msg, false));
                            }
                        }
                    }
                    if pill(ui, "Random", None, false).clicked() {
                        let next = app.connect.host.regenerate_pin();
                        app.connect.pin_input = next;
                        app.connect.pin_feedback = Some(("Generated new saved PIN".to_owned(), true));
                    }
                });

                if let Some((msg, ok)) = &app.connect.pin_feedback {
                    ui.add_space(4.0);
                    let color = if *ok { theme::GREEN } else { theme::RED };
                    ui.label(RichText::new(msg).font(theme::regular(12.0)).color(color));
                }

                ui.add_space(10.0);
                ui.label(
                    RichText::new("Manual address (LAN / Tailscale):")
                        .font(theme::regular(12.5))
                        .color(theme::text_dim()),
                );
                ui.add_space(4.0);
                if snap.addresses.is_empty() {
                    dim(ui, &format!("No LAN IP detected (port {})", snap.port));
                } else {
                    for addr in &snap.addresses {
                        let full = format!("{addr}:{}", snap.port);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&full).font(theme::semibold(13.5)).color(theme::text()));
                            if pill(ui, "Copy", Some(icon::COPY), false).clicked() {
                                ui.ctx().copy_text(full);
                                app.toast("Copied address");
                            }
                        });
                    }
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if let Some(link) = snap.pairing_link()
                        && pill(ui, "Copy pairing link", Some(icon::LINK), true).clicked()
                    {
                        ui.ctx().copy_text(link);
                        app.toast("Copied pairing link");
                    }
                    if pill(ui, "Refresh IPs", None, false).clicked() {
                        app.connect.host.refresh_addresses();
                    }
                });
            });

            if let Some(link) = snap.pairing_link() {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    draw_qr_card(ui, &mut app.connect.qr_cache, &link, 144.0);
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Pairing QR")
                            .font(theme::regular(11.5))
                            .color(theme::text_faint()),
                    );
                });
            }
        });
        ui.add_space(12.0);
    });
}

fn paired_devices_card(app: &mut App, ui: &mut Ui, snap: &ConnectSnapshot) {
    let title = format!("Paired devices ({})", snap.paired_clients.len());
    section_label(ui, &title, None);
    settings_card(ui, |ui| {
        if snap.paired_clients.is_empty() {
            ui.add_space(12.0);
            dim(ui, "No paired Android devices yet. Pair once with the PIN above and your phone will reconnect automatically.");
            ui.add_space(12.0);
            return;
        }
        let mut to_revoke: Option<String> = None;
        for (i, client) in snap.paired_clients.iter().enumerate() {
            if i > 0 {
                divider(ui);
            }
            let live = snap.connected_clients.iter().find(|c| c.client_id == client.client_id);
            let subtitle = match live {
                Some(active) => format!("Connected · {}", active.remote_address),
                None => "Paired · offline".to_owned(),
            };
            setting_row(ui, &client.client_name, Some(&subtitle), |ui| {
                ui.horizontal(|ui| {
                    let dot_color = if live.is_some() { theme::GREEN } else { theme::text_faint() };
                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, dot_color);
                    ui.add_space(6.0);
                    if pill(ui, "Unpair", None, false).clicked() {
                        to_revoke = Some(client.client_id.clone());
                    }
                });
            });
        }
        if let Some(id) = to_revoke {
            app.connect.host.revoke_client(&id);
            app.toast("Unpaired device");
        }
    });
}

fn format_pin_display(pin: &str) -> String {
    if pin.len() == 6 {
        format!("{} {}", &pin[..3], &pin[3..])
    } else {
        pin.to_owned()
    }
}

fn dim(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::regular(13.0)).color(theme::text_dim()));
}

fn input_box(ui: &mut Ui, text: &mut String, hint: &str, limit: usize, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
    ui.painter().rect_filled(rect, 9.0, theme::glass(0.08));
    let inner = rect.shrink2(vec2(10.0, 4.0));
    ui.put(
        inner,
        egui::TextEdit::singleline(text)
            .hint_text(RichText::new(hint).color(theme::text_faint()))
            .font(theme::regular(13.5))
            .char_limit(limit)
            .frame(egui::Frame::NONE)
            .align(egui::Align2::LEFT_CENTER)
            .desired_width(inner.width()),
    );
}

fn draw_qr_card(ui: &mut Ui, cache: &mut Option<(String, usize, Vec<bool>)>, data: &str, size: f32) {
    let need_build = cache.as_ref().is_none_or(|(s, _, _)| s != data);
    if need_build {
        if let Ok(code) = qrcode::QrCode::new(data.as_bytes()) {
            let w = code.width();
            let bits: Vec<bool> = code
                .to_colors()
                .into_iter()
                .map(|c| matches!(c, qrcode::Color::Dark))
                .collect();
            *cache = Some((data.to_owned(), w, bits));
        } else {
            *cache = None;
        }
    }

    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(12), Color32::WHITE);

    if let Some((_, modules, bits)) = cache.as_ref()
        && *modules > 0
    {
        let pad = 10.0;
        let inner = rect.shrink(pad);
        let cell = inner.width() / (*modules as f32);
        for row in 0..*modules {
            for col in 0..*modules {
                if bits[row * *modules + col] {
                    let min = pos2(inner.left() + col as f32 * cell, inner.top() + row as f32 * cell);
                    let max = pos2(min.x + cell + 0.35, min.y + cell + 0.35);
                    painter.rect_filled(Rect::from_min_max(min, max), 0.0, Color32::BLACK);
                }
            }
        }
    }
}
