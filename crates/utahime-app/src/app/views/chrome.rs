//! View methods for the chrome screens.
//! Split out of `app.rs` so each screen stays small and reviewable.

use crate::design::{gap, radius};
use cpui::Color;
use cpui_router::{use_location, use_navigate};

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
            .bg(theme.surface)
            .rounded(radius::MD)
            .children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.icon(IconName::Music).size(20);
                    ui.text("Your Library").font_medium();
                    ui.spacer();
                    if ui
                        .button("New playlist")
                        .icon(IconName::Plus)
                        .small()
                        .ghost()
                        .icon_only()
                        .tooltip("Create a new playlist")
                        .clicked()
                    {
                        ui.open_dialog("create-playlist");
                    }
                });

                ui.row().w_fill().gap(gap::XS).children(|ui| {
                    for (label, route) in [
                        ("Songs", "/songs"),
                        ("Artists", "/artists"),
                        ("Albums", "/albums"),
                        ("Genres", "/genres"),
                        ("Folders", "/folders"),
                    ] {
                        if ui.button(label).small().ghost().clicked() {
                            use_navigate(ui).push(route);
                        }
                    }
                });

                let collections: Vec<_> = playlists
                    .iter()
                    .filter(|playlist| playlist.id != LIKED_SONGS_ID)
                    .cloned()
                    .collect();
                ui.text("Collections").font_medium();
                ui.list(collections.len() + 1)
                    .row_height(60)
                    .fill()
                    .show(|ui, row| {
                        let (name, subtitle, icon, route) = if row == 0 {
                            (
                                LIKED_SONGS_NAME.to_owned(),
                                format!("Pinned · {} songs", self.favourites.len()),
                                IconName::Heart,
                                "/favourites".to_owned(),
                            )
                        } else {
                            let playlist = &collections[row - 1];
                            (
                                playlist.name.clone(),
                                format!("Playlist · {} songs", playlist.track_count),
                                IconName::List,
                                format!("/playlists/{}", playlist.id),
                            )
                        };
                        let cover_path = if row == 0 {
                            self.index
                                .latest_playlist_track(LIKED_SONGS_ID)
                                .ok()
                                .flatten()
                                .map(|track| track.path)
                        } else {
                            self.index
                                .latest_playlist_track(collections[row - 1].id)
                                .ok()
                                .flatten()
                                .map(|track| track.path)
                        };
                        if let Some(cover) = cover_path.as_ref() {
                            self.covers.request(cover);
                        }
                        let bitmap = cover_path.as_ref().and_then(|cover| self.covers.get(cover));
                        let active = path == route;
                        let (_, response) = ui
                            .row()
                            .fill()
                            .px(gap::SM)
                            .gap(gap::MD)
                            .items_center()
                            .rounded(radius::SM)
                            .when(active, |style| style.bg(theme.secondary))
                            .hover(|style| style.bg(theme.secondary))
                            .children_with_response(|ui| {
                                if let Some(bitmap) = bitmap {
                                    ui.image(bitmap).size(44, 44);
                                } else {
                                    ui.icon(icon).size(20).text_color(if active {
                                        theme.accent
                                    } else {
                                        theme.muted_foreground
                                    });
                                }
                                ui.column().w_fill().gap(2).children(|ui| {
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
                ui.row().w_fill().items_center().children(|ui| {
                    if ui.button("Tags").small().ghost().clicked() {
                        self.open_tag_editor(ui);
                    }
                    if ui.button("EQ").small().ghost().clicked() {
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
            .px(gap::MD)
            .gap(gap::MD)
            .items_center()
            .bg(theme.background)
            .children(|ui| {
                ui.column().w(256).gap(2).children(|ui| {
                    ui.row().items_center().gap(gap::SM).children(|ui| {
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
                        if ui
                            .button("Back")
                            .icon(IconName::ArrowLeft)
                            .small()
                            .ghost()
                            .icon_only()
                            .disabled(!back)
                            .tooltip("Go back")
                            .clicked()
                        {
                            use_navigate(ui).back();
                        }
                        if ui
                            .button("Forward")
                            .icon(IconName::ArrowRight)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Go forward")
                            .clicked()
                        {
                            use_navigate(ui).forward();
                        }
                    });
                });

                ui.row()
                    .w_fill()
                    .gap(gap::SM)
                    .items_center()
                    .children(|ui| {
                        if ui
                            .button("Home")
                            .icon(IconName::Home)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Go to Home")
                            .clicked()
                        {
                            use_navigate(ui).push("/");
                        }
                        if ui
                            .text_input(&mut self.search)
                            .placeholder(
                                "What do you want to play? (songs, artists, albums, folders)",
                            )
                            .changed()
                        {
                            self.rebuild_visible();
                        }
                        ui.text("⌘F").text_sm().muted();
                    });

                ui.row()
                    .w(256)
                    .justify_end()
                    .gap(gap::SM)
                    .items_center()
                    .children(|ui| {
                        ui.text(format!("{} local", self.songs.len()))
                            .text_sm()
                            .muted();
                        if ui
                            .button("Settings")
                            .icon(IconName::Settings)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Open settings")
                            .clicked()
                        {
                            use_navigate(ui).push("/settings");
                        }
                    });
            });
        if let Some(status) = self.scan_status.clone() {
            ui.text(status).text_sm().muted().truncate();
        }
        if let Some(paths) = ui.file_dialog_result("add-folder") {
            for path in paths {
                self.library.scan(path.clone());
            }
            self.message = None;
        }
    }

    pub(crate) fn transport(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.row()
            .w_fill()
            .px(16)
            .py(10)
            .gap(14)
            .items_center()
            .bg(theme.surface)
            .children(|ui| {
                let cover = self
                    .now_playing
                    .as_ref()
                    .and_then(|track| self.covers.get(&track.path))
                    .cloned();
                let title = self.now_playing.as_ref().map(|track| track.title.clone());
                let artist = self.now_playing.as_ref().map(|track| track.artist.clone());
                let (_, banner) = ui
                    .row()
                    .w(300)
                    .gap(10)
                    .items_center()
                    .children_with_response(|ui| {
                        if let Some(bitmap) = cover {
                            ui.image(&bitmap).size(56, 56);
                        } else {
                            ui.column()
                                .size(56, 56)
                                .bg(theme.muted)
                                .rounded(8)
                                .items_center()
                                .justify_center()
                                .children(|ui| {
                                    ui.icon(IconName::Music)
                                        .size(24)
                                        .text_color(theme.muted_foreground);
                                });
                        }
                        ui.column().w_fill().gap(2).children(|ui| {
                            if let Some(title) = title {
                                ui.text(title).font_medium().truncate();
                            } else {
                                ui.text("Nothing playing").font_medium();
                            }
                            if let Some(artist) = artist {
                                ui.text(artist).text_sm().muted().truncate();
                            } else {
                                ui.text("Pick a song to begin").text_sm().muted();
                            }
                        });
                    });
                if banner.clicked() {
                    use_navigate(ui).push("/now-playing");
                }

                let duration = self.duration_ms;
                ui.column().fill().gap(2).children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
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
                            self.last_seek = Instant::now();
                            self.position_ms = self.seek_ms.max(0.0).round() as u64;
                            self.player.seek(self.position_ms);
                        }
                        ui.text(format_duration(duration)).text_sm().muted().w(40);
                    });
                });

                ui.row().gap(6).items_center().children(|ui| {
                    ui.icon(IconName::Volume)
                        .size(16)
                        .text_color(theme.muted_foreground);
                    if ui.slider(&mut self.volume, 0.0..=1.0).w(90).changed() {
                        self.player.set_volume(self.volume);
                    }
                    if ui
                        .button("Lyrics")
                        .icon(IconName::Highlight)
                        .small()
                        .ghost()
                        .icon_only()
                        .tooltip("Show or hide the lyrics panel")
                        .clicked()
                    {
                        self.show_lyrics = !self.show_lyrics;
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
    }

    /// Shared transport controls, used by the player bar, the full screen, and the mini player.
    pub(crate) fn transport_buttons(&mut self, ui: &mut Ui<'_>, accent: Color) {
        let _ = accent;
        ui.row().gap(4).items_center().children(|ui| {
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

                let play_icon = if self.state == PlayerState::Playing {
                    IconName::Pause
                } else {
                    IconName::Play
                };
                let play_label = if self.state == PlayerState::Playing {
                    "Pause"
                } else {
                    "Play"
                };
                if ui
                    .button(play_label)
                    .icon(play_icon)
                    .primary()
                    .icon_only()
                    .tooltip(play_label)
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

                let repeat = ui
                    .button(self.queue.repeat().label())
                    .icon(IconName::Repeat)
                    .small()
                    .ghost();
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
        });
    }
}
