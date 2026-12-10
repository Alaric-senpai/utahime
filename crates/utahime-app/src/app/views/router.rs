//! Declarative routing for the Utahime shell.
//!
//! Every screen has a URL, so back/forward works and a screen can be opened directly. The
//! router lives on [`Utahime`], making it available to background threads and to every window.

use cpui::{IconName, Ui};
use cpui_router::use_navigate;
use cpui_router::{Route, Routes, use_params};

use super::super::{Group, Utahime, View};
use crate::design::{gap, radius};

/// Builds and shows the route tree for the current frame.
pub(crate) fn show(app: &mut Utahime, ui: &mut Ui<'_>) {
    let router = app.router.clone();
    router.scope(ui, |ui| {
        Routes::new()
            .child(
                Route::new().render(Utahime::shell).children([
                    Route::new().index().render(Utahime::home_page),
                    Route::new().path("songs").render(Utahime::songs_page),
                    Route::new().path("recent").render(Utahime::recent_page),
                    Route::new()
                        .path("favourites")
                        .render(Utahime::favourites_page),
                    Route::new().path("artists").render(Utahime::artists_page),
                    Route::new()
                        .path("artists/:artist")
                        .render(Utahime::artist_page),
                    Route::new().path("albums").render(Utahime::albums_page),
                    Route::new()
                        .path("albums/:album")
                        .render(Utahime::album_page),
                    Route::new().path("genres").render(Utahime::genres_page),
                    Route::new()
                        .path("genres/:genre")
                        .render(Utahime::genre_page),
                    Route::new()
                        .path("playlists")
                        .render(Utahime::playlists_route_page),
                    Route::new()
                        .path("playlists/:id")
                        .render(Utahime::playlist_page),
                    Route::new().path("folders").render(Utahime::folders_page),
                    Route::new()
                        .path("now-playing")
                        .render(Utahime::now_playing_page),
                    Route::new().path("lyrics").render(Utahime::lyrics_page),
                    Route::new()
                        .path("equalizer")
                        .render(Utahime::equalizer_page),
                    Route::new().path("settings").render(Utahime::settings_page),
                    Route::new().path("*").render(Utahime::home_page),
                ]),
            )
            .show_with(ui, app);
    });
}

impl Utahime {
    /// Switches to a browse view when the drill-down changes.
    pub(crate) fn enter_view(&mut self, view: View) {
        if self.view != view || self.drill.is_some() {
            self.view = view;
            self.drill = None;
            self.drill_tracks.clear();
            self.rebuild_visible();
        }
    }

    /// Opens a group from a URL parameter when it is not already open.
    pub(crate) fn enter_group(&mut self, group: Group) {
        if self.drill.as_ref() != Some(&group) {
            self.open_group(group);
        }
    }

    pub(crate) fn home_page(&mut self, ui: &mut Ui<'_>) {
        self.enter_view(View::Songs);
        let theme = ui.theme();
        let quick: Vec<_> = if self.recent.is_empty() {
            self.songs.iter().take(3).cloned().collect()
        } else {
            self.recent.iter().take(3).cloned().collect()
        };
        ui.column().fill().gap(gap::LG).children(|ui| {
            ui.row()
                .w_fill()
                .gap(gap::SM)
                .items_center()
                .children(|ui| {
                    for (label, route) in [
                        ("All", "/"),
                        ("Songs", "/songs"),
                        ("Albums", "/albums"),
                        ("Playlists", "/playlists"),
                    ] {
                        if ui.button(label).small().ghost().clicked() {
                            use_navigate(ui).push(route);
                        }
                    }
                    ui.spacer();
                });
            if !quick.is_empty() {
                // quick actions top bar
                ui.row()
                    .w_fill()
                    .items_center()
                    .gap(gap::MD)
                    .children(|ui| {
                        ui.text(if self.recent.is_empty() {
                            "Start here"
                        } else {
                            "Jump back in"
                        })
                        .line_height(20)
                        .mono()
                        .font_medium();
                        ui.spacer();
                        if ui.button("See all").small().ghost().clicked() {
                            use_navigate(ui).push("/recent");
                        }
                    });
                // recently played
                ui.row().w_fill().gap(gap::SM).children(|ui| {
                    for track in quick {
                        let active = self
                            .now_playing
                            .as_ref()
                            .is_some_and(|now| now.id == track.id);
                        let (_, response) = ui
                            .row()
                            .w_fill()
                            .h(56)
                            .p(gap::SM)
                            .gap(gap::MD)
                            .items_center()
                            .bg(theme.surface)
                            .rounded(radius::MD)
                            .children_with_response(|ui| {
                                self.covers.request(&track.path);
                                if let Some(bitmap) = self.covers.get(&track.path) {
                                    ui.image(bitmap).w(44).h(44);
                                } else {
                                    ui.icon(IconName::MusicNote)
                                        .size(20)
                                        .text_color(theme.muted_foreground);
                                }
                                ui.text(&track.title).w_fill().truncate().font_medium();
                                if active {
                                    if ui
                                        .button("Pause")
                                        .icon(IconName::Pause)
                                        .small()
                                        .primary()
                                        .icon_only()
                                        .tooltip("Pause playback")
                                        .clicked()
                                    {
                                        self.toggle();
                                    }
                                } else if ui
                                    .button("Play")
                                    .icon(IconName::Play)
                                    .small()
                                    .primary()
                                    .icon_only()
                                    .tooltip("Play this track")
                                    .clicked()
                                {
                                    self.queue.reset(vec![track.clone()], 0);
                                    self.start_current();
                                }
                            });
                        let _ = response;
                    }
                });
            }
            ui.text("Your library").font_medium();
            self.track_list(ui);
        });
    }

    pub(crate) fn songs_page(&mut self, ui: &mut Ui<'_>) {
        self.enter_view(View::Songs);
        self.content(ui);
    }

    pub(crate) fn recent_page(&mut self, ui: &mut Ui<'_>) {
        self.enter_view(View::Songs);
        self.recent_view(ui);
    }

    pub(crate) fn favourites_page(&mut self, ui: &mut Ui<'_>) {
        self.enter_view(View::Favourites);
        self.content(ui);
    }

    pub(crate) fn artists_page(&mut self, ui: &mut Ui<'_>) {
        self.enter_view(View::Artists);
        self.content(ui);
    }

    pub(crate) fn artist_page(&mut self, ui: &mut Ui<'_>) {
        let params = use_params(ui);
        let name = params.get("artist").unwrap_or_default().to_owned();
        self.view = View::Artists;
        self.enter_group(Group::Artist(name));
        self.content(ui);
    }

    pub(crate) fn albums_page(&mut self, ui: &mut Ui<'_>) {
        self.enter_view(View::Albums);
        self.content(ui);
    }

    pub(crate) fn album_page(&mut self, ui: &mut Ui<'_>) {
        let params = use_params(ui);
        let name = params.get("album").unwrap_or_default().to_owned();
        self.view = View::Albums;
        self.enter_group(Group::Album(name));
        self.content(ui);
    }

    pub(crate) fn genres_page(&mut self, ui: &mut Ui<'_>) {
        self.enter_view(View::Genres);
        self.content(ui);
    }

    pub(crate) fn genre_page(&mut self, ui: &mut Ui<'_>) {
        let params = use_params(ui);
        let name = params.get("genre").unwrap_or_default().to_owned();
        self.view = View::Genres;
        self.enter_group(Group::Genre(name));
        self.content(ui);
    }

    pub(crate) fn playlists_route_page(&mut self, ui: &mut Ui<'_>) {
        self.enter_view(View::Playlists);
        self.content(ui);
    }

    pub(crate) fn playlist_page(&mut self, ui: &mut Ui<'_>) {
        let params = use_params(ui);
        let Ok(id) = params.get("id").unwrap_or_default().parse::<i64>() else {
            self.playlists_route_page(ui);
            return;
        };
        let name = self
            .playlists
            .iter()
            .find(|playlist| playlist.id == id)
            .map(|playlist| playlist.name.clone())
            .unwrap_or_default();
        self.view = View::Playlists;
        self.enter_group(Group::Playlist { id, name });
        self.content(ui);
    }

    pub(crate) fn folders_page(&mut self, ui: &mut Ui<'_>) {
        self.enter_view(View::Folders);
        self.content(ui);
    }

    pub(crate) fn now_playing_page(&mut self, ui: &mut Ui<'_>) {
        self.immersive_now_playing(ui);
    }

    pub(crate) fn lyrics_page(&mut self, ui: &mut Ui<'_>) {
        self.show_lyrics = true;
        self.immersive_lyrics(ui);
    }

    pub(crate) fn equalizer_page(&mut self, ui: &mut Ui<'_>) {
        self.immersive_equalizer(ui);
    }

    pub(crate) fn settings_page(&mut self, ui: &mut Ui<'_>) {
        self.immersive_settings(ui);
    }
}
