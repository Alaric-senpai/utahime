//! The Stitch-designed screens: shell, home, now playing, lyrics, EQ, settings, and mini player.
//!
//! Layout follows the reference design: fixed neutral surfaces, 6px radii, 8px gutters, and a
//! cover-derived accent used only for highlights.

use cpui::{Align, Color, IconName, Theme, Ui};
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
                                // Search is global: typing in the top bar replaces the routed
                                // page with results on every screen.
                                if self.search.trim().is_empty() {
                                    outlet_with(ui, self);
                                } else {
                                    self.search_page(ui);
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
        let subtitle = if self.recent_plays == 0 {
            "Nothing played yet · history stays on this device".to_owned()
        } else {
            format!(
                "{} {} · last 7 days",
                self.recent_plays,
                if self.recent_plays == 1 {
                    "play"
                } else {
                    "plays"
                }
            )
        };
        let jump_back: Vec<_> = self.recent.iter().take(4).cloned().collect();
        let history: Vec<_> = self.recent.iter().skip(4).take(30).cloned().collect();
        let mut start = None;
        ui.column().fill().gap(gap::LG).children(|ui| {
            page_heading(ui, "Recently Played", &subtitle);
            ui.row().w_fill().gap(gap::SM).children(|ui| {
                if jump_back.is_empty() {
                    ui.text("Play a track to start your history.").muted();
                }
                for track in &jump_back {
                    self.covers.request(&track.path);
                    let bitmap = self.covers.get(&track.path).cloned();
                    let mut play = false;
                    ui.column()
                        .w_fill()
                        .p(gap::MD)
                        .gap(gap::SM)
                        .bg(theme.surface)
                        .rounded(radius::MD)
                        .hover(|style| style.bg(theme.muted))
                        .children(|ui| {
                            if let Some(bitmap) = &bitmap {
                                ui.image(bitmap).size(96, 96);
                            } else {
                                ui.column()
                                    .size(96, 96)
                                    .bg(theme.muted)
                                    .rounded(radius::SM)
                                    .items_center()
                                    .justify_center()
                                    .children(|ui| {
                                        ui.icon(IconName::MusicNote)
                                            .size(28)
                                            .text_color(theme.muted_foreground);
                                    });
                            }
                            ui.text(&track.title).font_medium().w_fill().truncate();
                            ui.text(&track.artist).text_sm().muted().w_fill().truncate();
                            if ui.button("Play").small().ghost().clicked() {
                                play = true;
                            }
                        });
                    if play {
                        start = Some(track.clone());
                    }
                }
            });
            ui.text("Playback history").font_medium();
            if history.is_empty() {
                ui.text("Older plays will appear here.").text_sm().muted();
            }
            ui.list(history.len())
                .row_height(38)
                .fill()
                .show(|ui, row| {
                    let track = &history[row];
                    let (_, response) = ui
                        .row()
                        .w_fill()
                        .h(38)
                        .px(8)
                        .rounded(radius::SM)
                        .hover(|style| style.bg(theme.muted))
                        .gap(gap::SM)
                        .items_center()
                        .children_with_response(|ui| {
                            ui.text(format_duration(track.duration_ms))
                                .text_sm()
                                .muted()
                                .w(48);
                            ui.text(&track.title).w_fill().truncate();
                            ui.text(&track.artist).text_sm().muted().w(160).truncate();
                        });
                    if response.clicked() {
                        start = Some(track.clone());
                    }
                });
        });
        if let Some(track) = start {
            self.queue.reset(vec![track], 0);
            self.start_current();
        }
    }

    /// The full-screen now-playing view for both warm and cool cover palettes.
    pub(crate) fn immersive_now_playing(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let s = surfaces(self.appearance != Appearance::Light);
        let tint =
            Color::hex(s.background.to_hex()).mix(Color::hex(self.palette.dominant.to_hex()), 0.12);
        let accent = Color::hex(tone_accent(self.palette.accent, s == DARK).to_hex());
        let highlight = Color::hex(highlight_accent(self.palette.accent, s == DARK).to_hex());
        let window_width = ui.available_width();
        // One third for the track details, two thirds for the lyrics.
        let page = (window_width - 2.0 * gap::MD).max(420.0);
        let details_width = (page / 3.0).max(220.0);
        let lyrics_width = if self.show_lyrics {
            (page - details_width - gap::MD).max(200.0)
        } else {
            0.0
        };
        let cover = (details_width - 2.0 * gap::SECTION).clamp(120.0, 200.0);
        let cover_path = self.now_playing.as_ref().map(|track| track.path.clone());
        if let Some(path) = cover_path.as_ref() {
            self.covers.request(path);
        }
        let cover_bitmap = cover_path
            .as_ref()
            .and_then(|path| self.covers.get(path))
            .cloned();
        let title = self.now_playing.as_ref().map(|track| track.title.clone());
        let artist = self.now_playing.as_ref().map(|track| track.artist.clone());
        let album = self.now_playing.as_ref().map(|track| track.album.clone());
        let extension = cover_path
            .as_ref()
            .and_then(|path| path.extension())
            .and_then(|extension| extension.to_str())
            .unwrap_or("")
            .to_ascii_uppercase();
        // The reference design names the playing file above the title.
        let file_name = cover_path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_owned);
        let is_favourite = self
            .now_playing
            .as_ref()
            .is_some_and(|track| self.favourite_ids.contains(&track.id.0));
        let mut favourite = false;

        ui.column()
            .fill()
            .bg(tint)
            .p(gap::XL)
            .gap(gap::MD)
            .children(|ui| {
                // details top bar
                ui.row().w_fill().items_center().children(|ui| {
                    ui.text("歌").text_color(accent).font_bold();
                    ui.text("Utahime").font_medium();
                    if ui
                        .button("Go back")
                        .icon(IconName::ArrowLeft)
                        .ghost()
                        .clicked()
                    {
                        // handle back navigation
                        if use_navigate(ui).can_go_back() {
                            use_navigate(ui).back();
                        } else {
                            use_navigate(ui).push("/");
                        }
                    }
                    ui.spacer();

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

                ui.row().fill().gap(gap::XL).children(|ui| {
                    ui.column()
                        .w_fill()
                        .p(gap::MD)
                        .gap(gap::MD)
                        .items_center()
                        .justify_center()
                        .bg(theme.surface)
                        .rounded(radius::LG)
                        .children(|ui| {
                            if let Some(bitmap) = cover_bitmap.as_ref() {
                                ui.image(bitmap).size(cover, cover);
                            } else {
                                ui.column()
                                    .size(cover, cover)
                                    .bg(theme.muted)
                                    .rounded(radius::MD)
                                    .items_center()
                                    .justify_center()
                                    .children(|ui| {
                                        ui.icon(IconName::Music)
                                            .size(48)
                                            .text_color(theme.muted_foreground);
                                    });
                            }
                            // Format chip and file name sit above the title, as in the design.
                            ui.row()
                                .w_fill()
                                .items_center()
                                .gap(gap::SM)
                                .children(|ui| {
                                    if !extension.is_empty() {
                                        ui.column()
                                            .px(gap::SM)
                                            .py(2)
                                            .bg(highlight.alpha(0.16))
                                            .rounded(radius::SM)
                                            .children(|ui| {
                                                ui.text(extension).text_sm().text_color(highlight);
                                            });
                                    }
                                    if let Some(name) = file_name.as_ref() {
                                        ui.text(name).text_sm().muted().w_fill().truncate();
                                    } else {
                                        ui.spacer();
                                    }
                                    let heart = ui
                                        .button("Favourite")
                                        .icon(IconName::Heart)
                                        .small()
                                        .icon_only()
                                        .tooltip(if is_favourite {
                                            "Remove from Liked Songs"
                                        } else {
                                            "Add to Liked Songs"
                                        });
                                    let heart = if is_favourite {
                                        heart.primary()
                                    } else {
                                        heart.ghost()
                                    };
                                    if heart.clicked() {
                                        favourite = true;
                                    }
                                });
                            ui.row().w_fill().items_center().children(|ui| {
                                if let Some(title) = title.as_ref() {
                                    ui.text(title).font_bold().w_fill().truncate();
                                } else {
                                    ui.text("No track loaded").muted();
                                }
                            });
                            if let (Some(artist), Some(album)) = (artist.as_ref(), album.as_ref()) {
                                ui.text(format!("{artist} · {album}"))
                                    .text_sm()
                                    .muted()
                                    .w_fill()
                                    .truncate();
                            }
                            self.progress_row(ui, accent);
                            ui.spacer();
                            self.transport_buttons(ui, accent);
                            ui.row()
                                .w_fill()
                                .gap(gap::MD)
                                .items_center()
                                .children(|ui| {
                                    ui.icon(IconName::Volume)
                                        .size(16)
                                        .text_color(theme.muted_foreground);
                                    if ui.slider(&mut self.volume, 0.0..=1.0).w_fill().changed() {
                                        self.player.set_volume(self.volume);
                                    }
                                    ui.text(format!("{:.2}×", self.dsp.speed)).text_sm().muted();
                                });
                        });
                    if self.show_lyrics {
                        self.lyrics_panel(ui, lyrics_width);
                    }
                });
            });
        if favourite && let Some(track) = self.now_playing.clone() {
            self.toggle_favourite(track.id, &track.title);
        }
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
                    let (window_width, _) = ui.window_size();
                    self.lyrics_panel(ui, (window_width - 4.0 * gap::XL).max(220.0));
                });
        });
    }

    /// The 10-band equalizer page, following the reference design.
    pub(crate) fn immersive_equalizer(&mut self, ui: &mut Ui<'_>) {
        self.equalizer_screen(ui);
    }

    /// The settings page: a 2×2 card grid following the reference design.
    pub(crate) fn immersive_settings(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let mut rescan = false;
        let mut cleanup = false;
        let mut remove: Option<usize> = None;
        let folders = self.folders.clone();
        let track_count = self.songs.len();
        // Counted from the in-memory index so the folder card needs no query per frame.
        let folder_counts: Vec<usize> = folders
            .iter()
            .map(|folder| {
                self.songs
                    .iter()
                    .filter(|track| track.path.starts_with(folder))
                    .count()
            })
            .collect();

        ui.column().fill().p(gap::XL).gap(gap::LG).children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                let subtitle =
                    format!("Local-only desktop engine · v{}", env!("CARGO_PKG_VERSION"));
                page_heading(ui, "Settings", &subtitle);
                ui.spacer();
                if ui
                    .button("Rescan library")
                    .icon(IconName::Refresh)
                    .ghost()
                    .clicked()
                {
                    rescan = true;
                }
            });
            ui.scroll().fill().children(|ui| {
                ui.column().fill().gap(gap::MD).children(|ui| {
                    ui.row().w_fill().h(300.0).gap(gap::MD).children(|ui| {
                        settings_card(
                            ui,
                            theme,
                            "Appearance & Theme",
                            |_| {},
                            |ui| {
                                settings_row(
                                    ui,
                                    "Interface surface",
                                    "CPU-rendered flat surfaces, zero blur",
                                    |ui| {
                                        let mut choice =
                                            if matches!(self.appearance, Appearance::Light) {
                                                0
                                            } else {
                                                1
                                            };
                                        if ui
                                            .select(&mut choice, &[(0, "Light"), (1, "Dark")])
                                            .changed()
                                        {
                                            self.appearance = if choice == 0 {
                                                Appearance::Light
                                            } else {
                                                Appearance::Dark
                                            };
                                            self.persist_appearance();
                                        }
                                    },
                                );
                                settings_row(
                                    ui,
                                    "Cover-art dynamic accent",
                                    "Extract tint & highlight from the current track",
                                    |ui| {
                                        if ui
                                            .switch(
                                                &mut self.dynamic_accent,
                                                "Cover-art dynamic accent",
                                            )
                                            .changed()
                                        {
                                            self.library.set_setting(
                                                "dynamic_accent",
                                                if self.dynamic_accent { "on" } else { "off" },
                                            );
                                            self.applied_theme = None;
                                        }
                                    },
                                );
                                settings_row(
                                    ui,
                                    "Custom accent",
                                    "Overrides the cover color, e.g. #FF7A38",
                                    |ui| {
                                        if ui
                                            .text_input(&mut self.custom_accent)
                                            .placeholder("#FF7A38")
                                            .w(120)
                                            .changed()
                                        {
                                            self.library.set_setting(
                                                "custom_accent",
                                                self.custom_accent.clone(),
                                            );
                                            self.applied_theme = None;
                                        }
                                    },
                                );
                            },
                        );
                        settings_card(
                            ui,
                            theme,
                            "Audio & Playback",
                            |_| {},
                            |ui| {
                                settings_row(ui, "Output device", "System default output", |ui| {
                                    settings_chip(ui, theme, "Built-in DAC");
                                });
                                settings_row(
                                    ui,
                                    "Gapless playback",
                                    "Preload next local file in memory",
                                    |ui| {
                                        ui.text("On").text_sm().text_color(theme.accent);
                                    },
                                );
                                settings_row(
                                    ui,
                                    "10-band equalizer",
                                    "Parametric DSP on the playback thread",
                                    |ui| {
                                        if ui.button("Open EQ").small().clicked() {
                                            use_navigate(ui).push("/equalizer");
                                        }
                                    },
                                );
                                settings_row(
                                    ui,
                                    "Indexed tracks",
                                    "FLAC, ALAC, MP3, OGG, WAV and AAC",
                                    |ui| {
                                        ui.text(track_count.to_string()).text_sm().muted();
                                    },
                                );
                            },
                        );
                    });
                    ui.row().w_fill().h(300.0).gap(gap::MD).children(|ui| {
                        settings_card(
                            ui,
                            theme,
                            "Watched Folders",
                            |ui| {
                                if ui
                                    .button("Add folder")
                                    .icon(IconName::Plus)
                                    .small()
                                    .primary()
                                    .clicked()
                                {
                                    ui.show_file_dialog(
                                        "add-folder",
                                        FileDialog::open_folder().title("Add a music folder"),
                                    );
                                }
                            },
                            |ui| {
                                if folders.is_empty() {
                                    ui.text("No folders indexed yet — add one to begin.")
                                        .text_sm()
                                        .muted();
                                } else {
                                    ui.list(folders.len())
                                        .row_height(46)
                                        .fill()
                                        .show(|ui, row| {
                                            let path = &folders[row];
                                            ui.row()
                                                .w_fill()
                                                .items_center()
                                                .gap(gap::MD)
                                                .px(gap::MD)
                                                .py(6.0)
                                                .bg(theme.muted)
                                                .rounded(radius::SM)
                                                .children(|ui| {
                                                    ui.icon(IconName::Folder)
                                                        .size(18)
                                                        .text_color(theme.accent);
                                                    ui.column().w_fill().gap(1).children(|ui| {
                                                        ui.text(display_name(path))
                                                            .w_fill()
                                                            .truncate();
                                                        ui.text(format!(
                                                            "{} watched",
                                                            count_label(folder_counts[row])
                                                        ))
                                                        .text_sm()
                                                        .muted()
                                                        .w_fill()
                                                        .truncate();
                                                    });
                                                    if ui
                                                        .button("Remove folder")
                                                        .icon(IconName::Close)
                                                        .small()
                                                        .ghost()
                                                        .icon_only()
                                                        .tooltip("Stop watching this folder")
                                                        .clicked()
                                                    {
                                                        remove = Some(row);
                                                    }
                                                });
                                        });
                                }
                                ui.row().w_fill().items_center().children(|ui| {
                                    if ui
                                        .button("Clean up dead tracks")
                                        .icon(IconName::Trash)
                                        .small()
                                        .ghost()
                                        .tooltip("Drop tracks whose files are missing or empty")
                                        .clicked()
                                    {
                                        cleanup = true;
                                    }
                                    ui.spacer();
                                    if ui.button("Manage folders").small().ghost().clicked() {
                                        use_navigate(ui).push("/folders");
                                    }
                                });
                            },
                        );
                        settings_card(
                            ui,
                            theme,
                            "Keyboard Shortcuts",
                            |_| {},
                            |ui| {
                                ui.row().w_fill().gap(gap::SM).children(|ui| {
                                    shortcut_pill(ui, theme, "Play / Pause", "Space");
                                    shortcut_pill(ui, theme, "Search library", "⌘F");
                                });
                                ui.row().w_fill().gap(gap::SM).children(|ui| {
                                    shortcut_pill(ui, theme, "Synced lyrics", "⌘L");
                                    shortcut_pill(ui, theme, "Equalizer", "⌘E");
                                });
                            },
                        );
                    });
                });
            });
        });
        if rescan {
            for folder in self.folders.clone() {
                self.library.scan(folder);
            }
            self.library.cleanup();
            self.notify("Rescanning your library…");
        }
        if cleanup {
            self.library.cleanup();
            self.notify("Looking for dead tracks…");
        }
        if let Some(row) = remove
            && let Some(path) = self.folders.get(row).cloned()
        {
            self.library.remove_folder(path);
        }
    }

    /// Opens (or raises) the compact floating player window.
    pub(crate) fn open_mini(&mut self, ui: &mut Ui<'_>) {
        let window = mini_window();
        if !ui.is_window_open(window) {
            ui.open_window(window, mini_options());
        }
        // The mini player replaces the full window instead of sitting beside it.
        ui.close_window();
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

/// One card in the settings grid, with a title row and a body.
fn settings_card(
    ui: &mut Ui<'_>,
    theme: Theme,
    title: &str,
    header: impl FnOnce(&mut Ui<'_>),
    body: impl FnOnce(&mut Ui<'_>),
) {
    ui.column()
        .w_fill()
        .h_fill()
        .p(gap::LG)
        .gap(gap::MD)
        .bg(theme.surface)
        .rounded(radius::MD)
        .children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                ui.text(title).font_medium();
                ui.spacer();
                header(ui);
            });
            body(ui);
        });
}

/// A label-and-detail pair on the left and a control on the right.
fn settings_row(ui: &mut Ui<'_>, title: &str, detail: &str, value: impl FnOnce(&mut Ui<'_>)) {
    ui.row()
        .w_fill()
        .items_center()
        .gap(gap::MD)
        .children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                ui.text(title);
                ui.text(detail).text_sm().muted();
            });
            value(ui);
        });
}

/// A small neutral badge for a fixed value.
fn settings_chip(ui: &mut Ui<'_>, theme: Theme, label: &str) {
    ui.row()
        .px(gap::MD)
        .py(4.0)
        .bg(theme.muted)
        .rounded(radius::SM)
        .children(|ui| {
            ui.text(label).text_sm().muted();
        });
}

/// One shortcut hint: the action on the left, its keys on the right.
fn shortcut_pill(ui: &mut Ui<'_>, theme: Theme, label: &str, key: &str) {
    ui.row()
        .w_fill()
        .items_center()
        .justify_between()
        .px(gap::MD)
        .py(10.0)
        .bg(theme.muted)
        .rounded(radius::MD)
        .children(|ui| {
            ui.text(label).text_sm();
            ui.text(key).text_sm().text_color(theme.accent);
        });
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
#[allow(dead_code)]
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
    ///
    /// Matches the reference 400×136 card: 48px cover, title and elapsed time on one line, the
    /// artist under it, compact transport buttons, a thin progress bar, and one highlighted
    /// lyric with the ⌘M hint.
    pub(crate) fn mini_window(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let cover_path = self.now_playing.as_ref().map(|track| track.path.clone());
        if let Some(path) = cover_path.as_ref() {
            self.covers.request(path);
        }
        let cover = cover_path
            .as_ref()
            .and_then(|path| self.covers.get(path))
            .cloned();
        let title = self.now_playing.as_ref().map(|track| track.title.clone());
        let artist = self.now_playing.as_ref().map(|track| track.artist.clone());
        let elapsed = format_duration(self.position_ms);
        let fraction = if self.duration_ms > 0 {
            self.position_ms as f64 / self.duration_ms as f64
        } else {
            0.0
        };
        let lyric = self
            .lyrics
            .current()
            .and_then(|lyrics| lyrics.line_at(self.position_ms))
            .and_then(|line| {
                self.lyrics
                    .current()
                    .and_then(|lyrics| lyrics.lines.get(line))
            })
            .map(|line| line.text.clone());
        let accent = Color::hex(tone_accent(self.palette.accent, true).to_hex());
        let mut expand = false;
        let mut open_lyrics = false;

        // top bar
        ui.row()
            .fill()
            .h(24)
            .p(3)
            .drag_window()
            .justify_end()
            .children(|ui| {
                if ui
                    .button("Minimize")
                    .icon(IconName::Minus)
                    .icon_only()
                    .tooltip("collapse player")
                    .ghost()
                    .clicked()
                {
                    ui.minimize_window()
                };
                if ui
                    .button("Expand")
                    .icon(IconName::Expand)
                    .small()
                    .ghost()
                    .icon_only()
                    .tooltip("Open the full player")
                    .clicked()
                {
                    expand = true;
                }

                if ui
                    .button("Close")
                    .icon(IconName::Close)
                    .icon_only()
                    .ghost()
                    .tooltip("close player")
                    .clicked()
                {
                    ui.close_window()
                };
            });

        // mini player main body
        ui.column().fill().p(gap::SM).children(|ui| {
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
                            if let Some(bitmap) = cover.as_ref() {
                                ui.image(bitmap).size(48, 48);
                            } else {
                                ui.column()
                                    .size(48, 48)
                                    .bg(theme.muted)
                                    .rounded(radius::SM)
                                    .items_center()
                                    .justify_center()
                                    .children(|ui| {
                                        ui.icon(IconName::Music)
                                            .size(20)
                                            .text_color(theme.muted_foreground);
                                    });
                            }
                            ui.column().w_fill().gap(2).children(|ui| {
                                ui.row()
                                    .w_fill()
                                    .items_center()
                                    .gap(gap::SM)
                                    .children(|ui| {
                                        if let Some(title) = title.as_ref() {
                                            ui.text(title).font_medium().w_fill().truncate();
                                        } else {
                                            ui.text("No track loaded").muted();
                                        }
                                        ui.text(&elapsed).text_sm().muted();
                                    });
                                if let Some(artist) = artist.as_ref() {
                                    ui.text(artist).text_sm().muted().w_fill().truncate();
                                }
                            });
                            if ui
                                .button("Previous")
                                .icon(IconName::SkipBack)
                                .small()
                                .ghost()
                                .icon_only()
                                .tooltip("Previous")
                                .clicked()
                            {
                                self.go_back();
                            }
                            let (icon, label) = if self.state == PlayerState::Playing {
                                (IconName::Pause, "Pause")
                            } else {
                                (IconName::Play, "Play")
                            };
                            if ui
                                .button(label)
                                .icon(icon)
                                .small()
                                .primary()
                                .icon_only()
                                .tooltip(label)
                                .clicked()
                            {
                                self.toggle();
                            }
                            if ui
                                .button("Next")
                                .icon(IconName::SkipForward)
                                .small()
                                .ghost()
                                .icon_only()
                                .tooltip("Next")
                                .clicked()
                            {
                                self.advance(false);
                            }
                            if ui
                                .button("Expand")
                                .icon(IconName::Expand)
                                .small()
                                .ghost()
                                .icon_only()
                                .tooltip("Open the full player")
                                .clicked()
                            {
                                expand = true;
                            }
                            if ui
                                .button("Lyrics")
                                .icon(IconName::AlignLeft)
                                .small()
                                .ghost()
                                .icon_only()
                                .tooltip("Open the lyrics")
                                .clicked()
                            {
                                open_lyrics = true;
                            }
                        });
                    ui.progress(fraction).w_fill();
                    ui.row()
                        .w_fill()
                        .gap(gap::SM)
                        .items_center()
                        .bg(theme.muted)
                        .rounded(radius::SM)
                        .px(gap::SM)
                        .py(gap::XS)
                        .children(|ui| {
                            ui.icon(IconName::AlignLeft).size(14).text_color(accent);
                            ui.text(lyric.unwrap_or_default())
                                .text_sm()
                                .text_color(accent)
                                .w_fill()
                                .truncate();
                            // ui.text("⌘M").text_sm().muted();
                        });

                    ui.spacer();
                    ui.spacer();
                });
        });
        if open_lyrics {
            self.show_lyrics = true;
            self.router.push("/lyrics");
        }
        if expand || open_lyrics {
            // Reopen the full player maximized: creating it at the minimum size left parts of
            // the layout cut off until the window was resized by hand.
            self.maximize_main = true;
            ui.open_window(Window::MAIN, main_options());
            ui.close_window();
        }
    }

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
