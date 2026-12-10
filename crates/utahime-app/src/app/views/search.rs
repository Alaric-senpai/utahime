//! Global search results, shown from the top bar on every screen.
//!
//! The search field lives in the top bar (not in any page), so results replace the routed page
//! while a query is active. Sections are ordered the way the reference design does: songs first,
//! then artists, albums, and playlists.

use cpui::{IconName, Ui};
use cpui_router::use_navigate;

use crate::app::*;
use crate::design::{gap, radius};

impl Utahime {
    /// The full-width results page for the current top-bar query.
    pub(crate) fn search_page(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let query = self.search.trim().to_lowercase();
        let songs: Vec<Track> = self
            .songs
            .iter()
            .filter(|track| {
                matches(&track.title, &query)
                    || matches(&track.artist, &query)
                    || matches(&track.album, &query)
            })
            .take(12)
            .cloned()
            .collect();
        let artists: Vec<String> = self
            .artists
            .iter()
            .filter(|name| matches(name, &query))
            .take(8)
            .cloned()
            .collect();
        let albums: Vec<String> = self
            .albums
            .iter()
            .filter(|name| matches(name, &query))
            .take(8)
            .cloned()
            .collect();
        let playlists: Vec<_> = self
            .playlists
            .iter()
            .filter(|playlist| matches(&playlist.name, &query))
            .take(8)
            .cloned()
            .collect();
        let genres: Vec<String> = self
            .genres
            .iter()
            .filter(|name| matches(name, &query))
            .take(8)
            .cloned()
            .collect();
        let empty = songs.is_empty()
            && artists.is_empty()
            && albums.is_empty()
            && playlists.is_empty()
            && genres.is_empty();
        let mut play = None;
        let mut open = None;

        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().p(16).gap(gap::SECTION).children(|ui| {
                ui.heading(format!("Results for “{}”", self.search.trim()));
                if empty {
                    ui.text("Nothing in your library matches that search.")
                        .muted()
                        .w_fill();
                    return;
                }

                if !songs.is_empty() {
                    self.result_heading(ui, "Songs", songs.len());
                    for track in &songs {
                        self.covers.request(&track.path);
                        let bitmap = self.covers.get(&track.path).cloned();
                        let is_current = self
                            .now_playing
                            .as_ref()
                            .is_some_and(|now| now.id == track.id);
                        let (_, response) = ui
                            .row()
                            .fill()
                            .h(56)
                            .px(10)
                            .gap(gap::MD)
                            .items_center()
                            .rounded(radius::SM)
                            .hover(|style| style.bg(theme.muted))
                            .children_with_response(|ui| {
                                if let Some(bitmap) = bitmap {
                                    ui.image(&bitmap).size(44, 44);
                                } else {
                                    ui.column()
                                        .size(44, 44)
                                        .bg(theme.muted)
                                        .rounded(radius::SM)
                                        .items_center()
                                        .justify_center()
                                        .children(|ui| {
                                            ui.icon(IconName::MusicNote)
                                                .size(18)
                                                .text_color(theme.muted_foreground);
                                        });
                                }
                                ui.column().w_fill().gap(2).children(|ui| {
                                    ui.text(&track.title)
                                        .w_fill()
                                        .truncate()
                                        .font_medium()
                                        .text_color(if is_current {
                                            theme.accent
                                        } else {
                                            theme.foreground
                                        });
                                    ui.text(&track.artist).text_sm().muted().w_fill().truncate();
                                });
                                ui.text(&track.album).text_sm().muted().w(180).truncate();
                            });
                        if response.clicked() {
                            play = Some(track.id);
                        }
                    }
                }

                if !artists.is_empty() {
                    self.result_heading(ui, "Artists", artists.len());
                    for name in &artists {
                        let route = format!("/artists/{name}");
                        if self.result_row(ui, IconName::User, name, "Artist") {
                            open = Some(route);
                        }
                    }
                }

                if !albums.is_empty() {
                    self.result_heading(ui, "Albums", albums.len());
                    for name in &albums {
                        let route = format!("/albums/{name}");
                        if self.result_row(ui, IconName::Headphones, name, "Album") {
                            open = Some(route);
                        }
                    }
                }

                if !playlists.is_empty() {
                    self.result_heading(ui, "Playlists", playlists.len());
                    for playlist in &playlists {
                        let route = format!("/playlists/{}", playlist.id);
                        let subtitle = format!("{} tracks", playlist.track_count);
                        if self.result_row(ui, IconName::List, &playlist.name, &subtitle) {
                            open = Some(route);
                        }
                    }
                }

                if !genres.is_empty() {
                    self.result_heading(ui, "Genres", genres.len());
                    for name in &genres {
                        let route = format!("/genres/{name}");
                        if self.result_row(ui, IconName::Tag, name, "Genre") {
                            open = Some(route);
                        }
                    }
                }
            });
        });

        if let Some(id) = play
            && let Some(index) = self.songs.iter().position(|track| track.id == id)
        {
            let tracks = self.songs.clone();
            self.queue.reset(tracks, index);
            self.start_current();
        }
        if let Some(route) = open {
            self.finish_search();
            use_navigate(ui).push(&route);
        }
    }

    /// Clears the query so the destination page is shown after following a result.
    pub(crate) fn finish_search(&mut self) {
        self.search.clear();
        self.rebuild_visible();
    }

    /// A small section label with the number of matches.
    fn result_heading(&self, ui: &mut Ui<'_>, title: &str, count: usize) {
        ui.row()
            .w_fill()
            .items_center()
            .gap(gap::SM)
            .children(|ui| {
                ui.text(title).font_medium();
                ui.text(count.to_string()).text_sm().muted();
            });
    }

    /// A compact navigation row: icon, title, subtitle. Returns whether it was clicked.
    fn result_row(&self, ui: &mut Ui<'_>, icon: IconName, title: &str, subtitle: &str) -> bool {
        let theme = ui.theme();
        let (_, response) = ui
            .row()
            .fill()
            .h(52)
            .px(10)
            .gap(gap::MD)
            .items_center()
            .rounded(radius::SM)
            .hover(|style| style.bg(theme.muted))
            .children_with_response(|ui| {
                ui.column()
                    .size(40, 40)
                    .bg(theme.muted)
                    .rounded(radius::SM)
                    .items_center()
                    .justify_center()
                    .children(|ui| {
                        ui.icon(icon).size(18).text_color(theme.muted_foreground);
                    });
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(title).w_fill().truncate().font_medium();
                    ui.text(subtitle).text_sm().muted();
                });
                ui.icon(IconName::ChevronRight)
                    .size(16)
                    .text_color(theme.muted_foreground);
            });
        response.clicked()
    }
}

/// Case-insensitive substring match against one field.
fn matches(field: &str, needle: &str) -> bool {
    needle.is_empty() || field.to_lowercase().contains(needle)
}
