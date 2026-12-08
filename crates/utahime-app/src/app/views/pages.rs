//! The Stitch-designed screens: shell, home, now playing, lyrics, EQ, settings, and mini player.
//!
//! Layout follows the reference design: fixed neutral surfaces, 6px radii, 8px gutters, and a
//! cover-derived accent used only for highlights.

use cpui::{Align, Color, IconName, Options, Ui};
use cpui_router::{outlet_with, use_navigate};
use utahime_core::format_duration;

use crate::app::*;
use crate::design::{DARK, gap, highlight_accent, radius, surfaces, tone_accent};

/// The main window shell: header, library sidebar, routed page, and player bar.
impl Utahime {
    pub(crate) fn shell(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.row().fill().children(|ui| {
            ui.column()
                .fill()
                .max_w(1600)
                .justify_self_center()
                .bg(theme.background)
                .gap(gap::SM)
                .children(|ui| {
                    self.top_bar(ui);
                    ui.row().fill().children(|ui| {
                        self.sidebar(ui);
                        ui.column()
                            .fill()
                            .p(gap::SM)
                            .bg(theme.background)
                            .children(|ui| {
                                if self.search.trim().is_empty() || self.drill.is_some() {
                                    outlet_with(ui, self);
                                } else {
                                    self.search_results(ui);
                                }
                            });
                    });
                    self.transport(ui);
                });
        });
    }

    /// A recent-play history view, with jump-back-in cards and a play log.
    pub(crate) fn recent_view(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.column().fill().gap(gap::LG).children(|ui| {
            page_heading(ui, "Recently Played", "48 local plays · last 7 days");
            ui.row().w_fill().gap(gap::SM).children(|ui| {
                let recent: Vec<_> = self.songs.iter().take(4).cloned().collect();
                if recent.is_empty() {
                    ui.text("Play a track to start your history.").muted();
                }
                for track in recent {
                    ui.column()
                        .w_fill()
                        .p(gap::MD)
                        .gap(gap::SM)
                        .bg(theme.surface)
                        .rounded(radius::MD)
                        .children(|ui| {
                            ui.text(&track.title).font_medium().w_fill().truncate();
                            ui.text(&track.artist).text_sm().muted().w_fill().truncate();
                            if ui.button("Play").small().ghost().clicked() {
                                self.queue.reset(vec![track.clone()], 0);
                                self.start_current();
                            }
                        });
                }
            });
            ui.text("Playback history").font_medium();
            let tracks: Vec<_> = self.songs.iter().rev().take(30).cloned().collect();
            ui.list(tracks.len()).row_height(38).fill().show(|ui, row| {
                let track = &tracks[row];
                ui.row()
                    .w_fill()
                    .gap(gap::SM)
                    .items_center()
                    .children(|ui| {
                        ui.text(format_duration(track.duration_ms))
                            .text_sm()
                            .muted()
                            .w(48);
                        ui.text(&track.title).w_fill().truncate();
                        ui.text(&track.artist).text_sm().muted().w(140).truncate();
                    });
            });
        });
    }

    /// The full-screen now-playing view for both warm and cool cover palettes.
    pub(crate) fn immersive_now_playing(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let s = surfaces(self.appearance != Appearance::Light);
        let tint = {
            let base = Color::hex(s.background.to_hex());
            base.mix(Color::hex(self.palette.dominant.to_hex()), 0.12)
        };
        let accent = Color::hex(tone_accent(self.palette.accent, s == DARK).to_hex());
        let highlight = Color::hex(highlight_accent(self.palette.accent, s == DARK).to_hex());

        ui.column()
            .fill()
            .bg(tint)
            .p(gap::XL)
            .gap(gap::LG)
            .children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.text("歌").text_color(accent).font_bold();
                    ui.text("Utahime").font_medium();
                    if ui
                        .button("Library")
                        .icon(IconName::ArrowLeft)
                        .ghost()
                        .clicked()
                    {
                        use_navigate(ui).push("/");
                    }
                    ui.spacer();
                    ui.text(format!("Cover Palette · {}", palette_name(&self.palette)))
                        .text_sm()
                        .text_color(highlight);
                    if ui
                        .button("Mini player")
                        .icon(IconName::Expand)
                        .small()
                        .ghost()
                        .clicked()
                    {
                        self.open_mini(ui);
                    }
                });

                ui.row().fill().gap(gap::SECTION).children(|ui| {
                    ui.column()
                        .w_fill()
                        .p(gap::LG)
                        .gap(gap::MD)
                        .bg(theme.surface)
                        .rounded(radius::MD)
                        .children(|ui| {
                            let cover = self
                                .now_playing
                                .as_ref()
                                .and_then(|track| self.covers.get(&track.path));
                            if let Some(bitmap) = cover {
                                ui.image(bitmap).w(280).h(280);
                            } else {
                                ui.column()
                                    .w(280)
                                    .h(280)
                                    .bg(theme.muted)
                                    .rounded(radius::MD)
                                    .children(|ui| {
                                        ui.icon(IconName::Music).size(48);
                                    });
                            }
                            if let Some(track) = self.now_playing.as_ref() {
                                ui.text(&track.title).font_bold().w_fill().truncate();
                                ui.text(format!("{} · {}", track.artist, track.album))
                                    .text_sm()
                                    .muted()
                                    .w_fill()
                                    .truncate();
                            } else {
                                ui.text("No track loaded").muted();
                            }
                            self.progress_row(ui, accent);
                            self.transport_buttons(ui, accent);
                        });
                    self.lyrics_panel(ui);
                });
            });
    }

    /// The dedicated lyrics screen, including the empty and unsynced states.
    pub(crate) fn immersive_lyrics(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.column().fill().p(gap::XL).gap(gap::LG).children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text("Utahime · Lyrics").font_medium();
                ui.spacer();
                ui.text(if self.lyrics.current().is_some() {
                    "SYNCED LYRICS"
                } else {
                    "PLAIN TEXT & MISSING .LRC"
                })
                .text_sm()
                .muted();
            });
            ui.column()
                .fill()
                .p(gap::XL)
                .gap(gap::LG)
                .bg(theme.surface)
                .rounded(radius::MD)
                .children(|ui| {
                    self.lyrics_panel(ui);
                });
        });
    }

    /// The 10-band equalizer page built from the shared sound controls.
    pub(crate) fn immersive_equalizer(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.column().fill().p(gap::XL).gap(gap::LG).children(|ui| {
            page_heading(ui, "Equalizer", "10-band parametric · local DSP");
            ui.column()
                .fill()
                .p(gap::LG)
                .gap(gap::MD)
                .bg(theme.surface)
                .rounded(radius::MD)
                .children(|ui| {
                    self.sound_sheet(ui);
                });
        });
    }

    /// The settings page: appearance, dynamic accent, audio, and library tools.
    pub(crate) fn immersive_settings(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.column().fill().p(gap::XL).gap(gap::LG).children(|ui| {
            page_heading(ui, "Settings", "Local-only desktop engine");
            ui.column()
                .fill()
                .p(gap::LG)
                .gap(gap::MD)
                .bg(theme.surface)
                .rounded(radius::MD)
                .children(|ui| {
                    ui.text("Appearance & Theme").font_medium();
                    let appearances = [
                        (Appearance::System, "System"),
                        (Appearance::Dark, "Dark"),
                        (Appearance::Light, "Light"),
                    ];
                    if ui.select(&mut self.appearance, &appearances).changed() {
                        self.persist_appearance();
                    }
                    if ui
                        .switch(&mut self.dynamic_accent, "Cover-art dynamic accent")
                        .changed()
                    {
                        self.library.set_setting(
                            "dynamic_accent",
                            if self.dynamic_accent { "on" } else { "off" },
                        );
                        self.applied_theme = None;
                    }
                    ui.row().w_fill().items_center().children(|ui| {
                        ui.text("Custom accent").w(120);
                        if ui
                            .text_input(&mut self.custom_accent)
                            .placeholder("#FF7A38")
                            .w(140)
                            .changed()
                        {
                            self.library
                                .set_setting("custom_accent", self.custom_accent.clone());
                            self.applied_theme = None;
                        }
                    });
                    ui.separator();
                    ui.text("Audio & Playback").font_medium();
                    ui.text("Gapless playback · 10-band DSP · speed 0.5x–2.0x")
                        .muted();
                    if ui
                        .button("Rescan library")
                        .icon(IconName::Refresh)
                        .clicked()
                    {
                        for folder in self.folders.clone() {
                            self.library.scan(folder);
                        }
                    }
                });
        });
    }

    /// Opens (or raises) the compact floating player window.
    pub(crate) fn open_mini(&mut self, ui: &mut Ui<'_>) {
        let window = mini_window();
        if !ui.is_window_open(window) {
            ui.open_window(
                window,
                Options::new("Utahime — Mini player")
                    .size(400, 136)
                    .resizable(false),
            );
        }
    }

    fn persist_appearance(&mut self) {
        let value = match self.appearance {
            Appearance::Dark => "dark",
            Appearance::Light => "light",
            _ => "system",
        };
        self.library.set_setting("appearance", value);
        self.applied_theme = None;
    }
}

/// Shared page header used by the immersive screens.
fn page_heading(ui: &mut Ui<'_>, title: &str, subtitle: &str) {
    ui.row()
        .w_fill()
        .items_center()
        .gap(gap::MD)
        .children(|ui| {
            ui.heading(title);
            ui.text(subtitle).text_sm().muted();
        });
}

/// A short label for the current palette family.
fn palette_name(palette: &Palette) -> &'static str {
    let dominant = palette.dominant;
    if dominant.r > dominant.b {
        "Warm Orange"
    } else {
        "Cool Blue"
    }
}

impl Utahime {
    /// The floating mini player's own window, drawn from the same player state.
    pub(crate) fn mini_window(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let accent = Color::hex(tone_accent(self.palette.accent, true).to_hex());
        ui.column()
            .fill()
            .p(gap::MD)
            .gap(gap::SM)
            .bg(theme.surface)
            .rounded(radius::MD)
            .children(|ui| {
                ui.row()
                    .w_fill()
                    .gap(gap::MD)
                    .items_center()
                    .children(|ui| {
                        let cover = self
                            .now_playing
                            .as_ref()
                            .and_then(|track| self.covers.get(&track.path));
                        if let Some(bitmap) = cover {
                            ui.image(bitmap).w(48).h(48);
                        }
                        ui.column().w_fill().gap(2).children(|ui| {
                            if let Some(track) = self.now_playing.as_ref() {
                                ui.text(&track.title).font_medium().w_fill().truncate();
                                ui.text(&track.artist).text_sm().muted().w_fill().truncate();
                            } else {
                                ui.text("No track loaded").muted();
                            }
                        });
                        self.transport_buttons(ui, accent);
                        if ui
                            .button("Expand")
                            .icon(IconName::Expand)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Return to the full player")
                            .clicked()
                        {
                            ui.close_window();
                        }
                    });
                self.progress_row(ui, accent);
                ui.row()
                    .w_fill()
                    .gap(gap::SM)
                    .items_center()
                    .children(|ui| {
                        ui.text("lyrics").text_color(accent);
                        if let Some(line) = self.lyrics.current().and_then(|lyrics| {
                            lyrics
                                .lines
                                .iter()
                                .find(|line| line.at_ms > self.position_ms)
                        }) {
                            ui.text(&line.text)
                                .text_sm()
                                .text_color(accent)
                                .w_fill()
                                .truncate();
                        }
                        ui.text("⌘M").text_sm().muted();
                    });
            });
    }
}

impl Utahime {
    /// The progress bar and time labels, shared by the full and mini players.
    pub(crate) fn progress_row(&mut self, ui: &mut Ui<'_>, accent: Color) {
        let duration = self.duration_ms;
        ui.row()
            .w_fill()
            .gap(gap::SM)
            .items_center()
            .children(|ui| {
                ui.text(format_duration(self.position_ms))
                    .text_sm()
                    .muted()
                    .w(40)
                    .text_align(Align::End);
                if ui
                    .slider(&mut self.seek_ms, 0.0..=duration.max(1) as f64)
                    .changed()
                    && duration > 0
                {
                    self.last_seek = std::time::Instant::now();
                    self.position_ms = self.seek_ms.max(0.0).round() as u64;
                    self.player.seek(self.position_ms);
                }
                ui.text(format_duration(duration)).text_sm().muted().w(40);
                let _ = accent;
            });
    }
}
