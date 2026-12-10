//! View methods for the chrome screens.
//! Split out of `app.rs` so each screen stays small and reviewable.

use crate::design::{gap, radius};
use cpui::{Color, IconName};
use cpui_router::{use_location, use_navigate};
use utahime_core::Repeat;

use crate::app::*;

impl Utahime {
    pub(crate) fn sidebar(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let path = use_location(ui).pathname.clone();
        let playlists = self.playlists.clone();
        ui.column()
            .w(256)
            .h_fill()
            .p(gap::MD)
            .gap(gap::MD)
            .bg(theme.muted)
            .border(1, theme.border)
            .rounded(radius::MD)
            .children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.icon(IconName::Music).size(20);
                    ui.text("Your Library").font_medium();
                    ui.spacer();
                    if circle_chip(
                        ui,
                        IconName::Plus,
                        "Create a new playlist",
                        28.0,
                        false,
                        true,
                    ) {
                        ui.open_dialog("create-playlist");
                    }
                });

                ui.flow().gap(2).children(|ui| {
                    for (label, route) in [
                        ("Songs", "/songs"),
                        ("Artists", "/artists"),
                        ("Albums", "/albums"),
                        ("Genres", "/genres"),
                        ("Folders", "/folders"),
                    ] {
                        let active = path == route || path.starts_with(&format!("{route}/"));
                        if category_pill(ui, label, active) {
                            use_navigate(ui).push(route);
                        }
                    }
                });

                let collections: Vec<_> = playlists
                    .iter()
                    .filter(|playlist| playlist.id != LIKED_SONGS_ID)
                    .cloned()
                    .collect();
                ui.list(collections.len() + 1)
                    .row_height(56)
                    .fill()
                    .show(|ui, row| {
                        let (name, subtitle, icon, route, cover_path) = if row == 0 {
                            (
                                LIKED_SONGS_NAME.to_owned(),
                                format!("Pinned · {} songs", self.favourites.len()),
                                IconName::Heart,
                                "/favourites".to_owned(),
                                self.index
                                    .latest_playlist_track(LIKED_SONGS_ID)
                                    .ok()
                                    .flatten()
                                    .map(|track| track.path),
                            )
                        } else {
                            let playlist = &collections[row - 1];
                            (
                                playlist.name.clone(),
                                format!("Playlist · {} songs", playlist.track_count),
                                IconName::List,
                                format!("/playlists/{}", playlist.id),
                                self.index
                                    .latest_playlist_track(playlist.id)
                                    .ok()
                                    .flatten()
                                    .map(|track| track.path),
                            )
                        };
                        if let Some(cover) = cover_path.as_ref() {
                            self.covers.request(cover);
                        }
                        let bitmap = cover_path.as_ref().and_then(|cover| self.covers.get(cover));
                        let active = path == route;
                        let (_, response) = ui
                            .row()
                            .fill()
                            .p(6)
                            .gap(gap::MD)
                            .items_center()
                            .rounded(radius::MD)
                            .when(active, |style| style.bg(theme.surface))
                            .hover(|style| style.bg(theme.surface))
                            .children_with_response(|ui| {
                                ui.column()
                                    .size(44, 44)
                                    .bg(theme.accent)
                                    .rounded(radius::SM)
                                    .items_center()
                                    .justify_center()
                                    .children(|ui| {
                                        if let Some(bitmap) = bitmap {
                                            ui.image(bitmap).size(44, 44);
                                        } else {
                                            ui.icon(icon)
                                                .size(20)
                                                .text_color(theme.accent_foreground);
                                        }
                                    });
                                ui.column().w_fill().gap(1).children(|ui| {
                                    ui.text(&name).w_fill().truncate().font_medium();
                                    ui.text(&subtitle).text_sm().muted().w_fill().truncate();
                                });
                            });
                        if response.clicked() {
                            use_navigate(ui).push(&route);
                        }
                    });

                ui.spacer();
                ui.separator();
                ui.row()
                    .w_fill()
                    .items_center()
                    .gap(gap::XS)
                    .children(|ui| {
                        if ui
                            .button("Tags")
                            .icon(IconName::Edit)
                            .small()
                            .ghost()
                            .clicked()
                        {
                            self.open_tag_editor(ui);
                        }
                        if ui
                            .button("EQ")
                            .icon(IconName::Settings)
                            .small()
                            .ghost()
                            .clicked()
                        {
                            use_navigate(ui).push("/equalizer");
                        }
                        ui.spacer();
                        ui.text("⌘E").text_sm().muted();
                    });
            });
    }

    pub(crate) fn top_bar(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.row()
            .w_fill()
            .h(48)
            .px(gap::SM)
            .gap(gap::MD)
            .items_center()
            .justify_between()
            .bg(theme.background)
            .drag_window()
            .children(|ui| {
                // logo section
                ui.row().w(256).gap(gap::SM).items_center().children(|ui| {
                    ui.column()
                        .w(28)
                        .h(28)
                        .bg(theme.accent)
                        .rounded(radius::SM)
                        .items_center()
                        .justify_center()
                        .children(|ui| {
                            ui.text("歌")
                                .text_color(theme.accent_foreground)
                                .font_bold();
                        });
                    ui.text("Utahime").font_medium();
                    ui.spacer();
                    let back = use_navigate(ui).can_go_back();
                    if circle_chip(ui, IconName::ChevronLeft, "Go back", 28.0, false, back) {
                        use_navigate(ui).back();
                    }
                    let forward = use_navigate(ui).can_go_forward();
                    if circle_chip(
                        ui,
                        IconName::ChevronRight,
                        "Go forward",
                        28.0,
                        false,
                        forward,
                    ) {
                        use_navigate(ui).forward();
                    }
                });
                // search item
                ui.row()
                    .w_fill()
                    .max_w(600)
                    .gap(gap::SM)
                    .items_center()
                    .children(|ui| {
                        if circle_chip(ui, IconName::Home, "Go to Home", 36.0, false, true) {
                            use_navigate(ui).push("/");
                            if !self.search.trim().is_empty() {
                                // clear search if available
                                self.search = String::new();
                                self.visible = Vec::new();
                                self.selected = None;
                                self.refresh()
                            }
                        }
                        if ui
                            .text_input(&mut self.search)
                            .placeholder("Filter artists, albums, or songs…")
                            .icon(IconName::Search)
                            .w_fill()
                            .changed()
                        {
                            self.rebuild_visible();
                        }
                        // ui.row()
                        //     .px(6)
                        //     .py(2)
                        //     .bg(theme.muted)
                        //     .border(1, theme.border)
                        //     .rounded(radius::SM)
                        //     .children(|ui| {
                        //         ui.text("⌘F").text_sm().muted();
                        //     });
                    });

                ui.row()
                    .w(256)
                    .justify_end()
                    .gap(gap::SM)
                    .items_center()
                    .children(|ui| {
                        ui.row()
                            .px(10)
                            .py(4)
                            .bg(theme.muted)
                            .border(1, theme.border)
                            .rounded_full()
                            .children(|ui| {
                                ui.text(format!("{} local", self.songs.len()))
                                    .text_sm()
                                    .muted();
                            });
                        // settings button
                        if circle_chip(ui, IconName::Gear, "Open settings", 32.0, false, true) {
                            use_navigate(ui).push("/settings");
                        }
                        ui.column().w(1).h(18).bg(theme.border);
                        if ui
                            .button("Minimize")
                            .icon(IconName::Minus)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Minimize the window")
                            .clicked()
                        {
                            ui.minimize_window();
                        }
                        let maximized = ui.window_maximized();
                        let (icon, label) = if maximized {
                            (IconName::WindowRestore, "Restore")
                        } else {
                            (IconName::WindowMaximize, "Maximize")
                        };
                        if ui
                            .button(label)
                            .icon(icon)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip(label)
                            .clicked()
                        {
                            ui.set_window_maximized(!maximized);
                        }
                        if ui
                            .button("Close")
                            .icon(IconName::Close)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Close the window")
                            .clicked()
                        {
                            ui.close_window();
                        }
                    });
            });
        if let Some(paths) = ui.file_dialog_result("add-folder") {
            for path in paths {
                self.library.scan(path.clone());
            }
        }
    }

    pub(crate) fn transport(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let favourite = self
            .now_playing
            .as_ref()
            .is_some_and(|track| self.favourite_ids.contains(&track.id.0));
        let mut toggle_favourite = false;
        let mut queue_open = false;
        let mut sleep_open = false;
        ui.row()
            .w_fill()
            .h(80)
            .px(gap::MD)
            .gap(gap::LG)
            .items_center()
            .children(|ui| {
                //TODO! link the icon click or cover art click to opening the details screen; implemented
                ui.row().w(288).gap(gap::MD).items_center().children(|ui| {
                    let (_, banner) = ui.row().items_center().w(60).children_with_response(|ui| {
                        let cover = self
                            .now_playing
                            .as_ref()
                            .and_then(|track| self.covers.get(&track.path));
                        if let Some(bitmap) = cover {
                            ui.image(bitmap).size(56, 56);
                        } else {
                            ui.column()
                                .size(56, 56)
                                .bg(theme.muted)
                                .rounded(radius::SM)
                                .items_center()
                                .justify_center()
                                .children(|ui| {
                                    ui.icon(IconName::Music)
                                        .size(24)
                                        .text_color(theme.muted_foreground);
                                });
                        }
                    });
                    if banner.clicked() {
                        use_navigate(ui).push("/now-playing");
                    }

                    ui.column().w_fill().gap(2).children(|ui| {
                        match &self.now_playing {
                            Some(track) => {
                                ui.text(&track.title).font_medium().w_fill().truncate();
                                ui.text(&track.artist).text_sm().muted().w_fill().truncate();
                            }
                            None => {
                                ui.text("Nothing playing").font_medium();
                                ui.text("Pick a song to begin").text_sm().muted();
                            }
                        };
                    });

                    let heart = ui
                        .button("Favourite")
                        .icon(IconName::Heart)
                        .small()
                        .icon_only()
                        .tooltip(if favourite {
                            "Remove from Liked Songs"
                        } else {
                            "Add to Liked Songs"
                        });
                    let heart = if favourite {
                        heart.primary()
                    } else {
                        heart.ghost()
                    };
                    if heart.clicked() {
                        toggle_favourite = true;
                    }
                });

                ui.column()
                    .fill()
                    .gap(6)
                    .items_center()
                    .justify_center()
                    .children(|ui| {
                        self.transport_buttons(ui, theme.accent);
                        self.progress_row(ui, theme.accent);
                    });

                ui.row()
                    .w(288)
                    .justify_end()
                    .gap(gap::XS)
                    .items_center()
                    .children(|ui| {
                        if ui
                            .button("Lyrics")
                            .icon(IconName::Highlight)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Show or hide the lyrics panel")
                            .clicked()
                        {
                            // The panel is part of the now-playing screen, so hiding it keeps
                            // the user where they are and showing it opens that screen.
                            self.show_lyrics = !self.show_lyrics;
                            if self.show_lyrics {
                                use_navigate(ui).push("/now-playing");
                            }
                        }
                        if ui
                            .button("Queue")
                            .icon(IconName::List)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Show the play queue")
                            .clicked()
                        {
                            queue_open = true;
                        }
                        if ui
                            .button("Equalizer")
                            .icon(IconName::Settings)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Open the equalizer")
                            .clicked()
                        {
                            use_navigate(ui).push("/equalizer");
                        }
                        if ui
                            .button("Sleep timer")
                            .icon(IconName::Moon)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Set a sleep timer")
                            .clicked()
                        {
                            sleep_open = true;
                        }
                        ui.row().gap(6).items_center().children(|ui| {
                            ui.icon(IconName::Volume)
                                .size(16)
                                .text_color(theme.muted_foreground);
                            if ui.slider(&mut self.volume, 0.0..=1.0).w(90).changed() {
                                self.player.set_volume(self.volume);
                            }
                        });
                        if ui
                            .button("Mini player")
                            .icon(IconName::FloatingWindow)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Open the mini player")
                            .clicked()
                        {
                            self.open_mini(ui);
                        }
                    });
            });
        if toggle_favourite && let Some(track) = self.now_playing.clone() {
            self.toggle_favourite(track.id, &track.title);
        }
        if queue_open {
            ui.open_dialog("queue");
        }
        if sleep_open {
            ui.open_dialog("sleep");
        }
        self.queue_sheet(ui);
        self.sleep_sheet(ui);
    }

    /// The play queue, opened from the player bar's queue button.
    fn queue_sheet(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let tracks = self.queue.tracks().to_vec();
        let current = self.queue.current_index();
        let repeat = self.queue.repeat().label();
        let mut jump = None;
        ui.sheet("queue")
            .title("Play queue")
            .size(380)
            .children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.text(format!("{} tracks", tracks.len()))
                        .text_sm()
                        .muted();
                    ui.spacer();
                    ui.text(repeat).text_sm().muted();
                });
                ui.scroll().fill().children(|ui| {
                    for (index, track) in tracks.iter().enumerate() {
                        let playing = current == Some(index);
                        let (_, response) = ui
                            .row()
                            .w_fill()
                            .p(gap::SM)
                            .gap(gap::SM)
                            .items_center()
                            .rounded(radius::SM)
                            .when(playing, |style| style.bg(theme.selection))
                            .hover(|style| style.bg(theme.secondary))
                            .children_with_response(|ui| {
                                ui.icon(if playing {
                                    IconName::Volume
                                } else {
                                    IconName::MusicNote
                                })
                                .size(16)
                                .text_color(if playing {
                                    theme.accent
                                } else {
                                    theme.muted_foreground
                                });
                                ui.column().w_fill().gap(1).children(|ui| {
                                    ui.text(&track.title)
                                        .w_fill()
                                        .truncate()
                                        .font_medium()
                                        .text_color(if playing {
                                            theme.accent
                                        } else {
                                            theme.foreground
                                        });
                                    ui.text(&track.artist).text_sm().muted().w_fill().truncate();
                                });
                                ui.text(format_duration(track.duration_ms))
                                    .text_sm()
                                    .muted();
                            });
                        if response.clicked() {
                            jump = Some(index);
                        }
                    }
                });
            });
        if let Some(index) = jump
            && self.queue.play_at(index).is_some()
        {
            self.start_current();
        }
    }

    /// The sleep timer, opened from the player bar's moon button.
    fn sleep_sheet(&mut self, ui: &mut Ui<'_>) {
        let mut choice = self.sleep_minutes;
        ui.sheet("sleep")
            .title("Sleep timer")
            .size(320)
            .children(|ui| {
                ui.text("Pause playback after a set time.")
                    .text_sm()
                    .muted();
                if ui.select(&mut choice, &SLEEP_OPTIONS).w_fill().changed() {
                    self.sleep_minutes = choice;
                    self.sleep_deadline = choice.map(|minutes| {
                        Instant::now() + Duration::from_secs(u64::from(minutes) * 60)
                    });
                }
                if let Some(deadline) = self.sleep_deadline {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    ui.text(format!(
                        "Pauses playback in about {} min",
                        remaining.as_secs().div_ceil(60)
                    ))
                    .text_sm()
                    .muted();
                }
            });
    }

    /// Shared transport controls, used by the player bar, the full screen, and the mini player.
    pub(crate) fn transport_buttons(&mut self, ui: &mut Ui<'_>, accent: Color) {
        let _ = accent;
        ui.row().gap(4).items_center().children(|ui| {
            let shuffle = ui
                .button("Shuffle")
                .icon(IconName::Shuffle)
                .small()
                .ghost()
                .icon_only()
                .tooltip(if self.queue.shuffle() {
                    "Shuffle on"
                } else {
                    "Shuffle off"
                });
            let shuffle = if self.queue.shuffle() {
                shuffle.primary()
            } else {
                shuffle
            };
            if shuffle.clicked() {
                self.queue.toggle_shuffle();
                self.refresh_next();
            }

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

            if round_play(ui, self.state == PlayerState::Playing) {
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

            let repeat = ui
                .button(self.queue.repeat().label())
                .icon(IconName::Repeat)
                .small()
                .ghost()
                .icon_only()
                .tooltip(self.queue.repeat().label());
            let repeat = if self.queue.repeat() == Repeat::Off {
                repeat
            } else {
                repeat.primary()
            };
            if repeat.clicked() {
                self.queue.cycle_repeat();
                self.refresh_next();
            }
        });
    }
}

/// A round, bordered icon chip, as used in the reference header and sidebar.
///
/// The reference draws these as circular buttons with a visible background and outline rather
/// than bare icons, so the icon sits inside a filled circle. Returns whether it was clicked.
fn circle_chip(
    ui: &mut Ui<'_>,
    icon: IconName,
    label: &str,
    size: f32,
    active: bool,
    enabled: bool,
) -> bool {
    let theme = ui.theme();
    let (background, foreground) = if active {
        (theme.foreground, theme.background)
    } else {
        (theme.muted, theme.muted_foreground)
    };
    let (_, response) = ui
        .column()
        .size(size, size)
        .rounded_full()
        .bg(background)
        .border(1, theme.border)
        .items_center()
        .justify_center()
        .disabled(!enabled)
        .hover(|style| style.bg(theme.secondary))
        .children_with_response(|ui| {
            ui.icon(icon)
                .size((size * 0.52).round())
                .text_color(if enabled { foreground } else { theme.border });
        });
    ui.tooltip(&response, label);
    enabled && response.clicked()
}

/// A rounded category pill, active when its route is open. Returns whether it was clicked.
fn category_pill(ui: &mut Ui<'_>, label: &str, active: bool) -> bool {
    let theme = ui.theme();
    let (background, foreground) = if active {
        (theme.foreground, theme.background)
    } else {
        (theme.surface, theme.muted_foreground)
    };
    let (_, response) = ui
        .row()
        .px(10)
        .py(4)
        .rounded_full()
        .bg(background)
        .hover(|style| style.bg(theme.secondary))
        .children_with_response(|ui| {
            ui.text(label).text_sm().text_color(foreground);
        });
    response.clicked()
}

/// The round play/pause control from the reference player bar. Returns whether it was clicked.
fn round_play(ui: &mut Ui<'_>, playing: bool) -> bool {
    let theme = ui.theme();
    let (_, response) = ui
        .column()
        .size(36, 36)
        .rounded_full()
        .bg(theme.foreground)
        .items_center()
        .justify_center()
        .hover(|style| style.opacity(0.9))
        .children_with_response(|ui| {
            ui.icon(if playing {
                IconName::Pause
            } else {
                IconName::Play
            })
            .size(20)
            .text_color(theme.background);
        });
    ui.tooltip(&response, if playing { "Pause" } else { "Play" });
    response.clicked()
}
