//! View methods for the browse screens.
//! Split out of `app.rs` so each screen stays small and reviewable.

use cpui_router::use_navigate;

use crate::app::*;
use crate::design::{gap, radius};

impl Utahime {
    pub(crate) fn content(&mut self, ui: &mut Ui<'_>) {
        if self.view == View::Songs && self.drill.is_none() && self.songs.is_empty() {
            self.empty_library(ui);
            return;
        }
        let theme = ui.theme();
        ui.column()
            .fill()
            .p(16)
            .gap(12)
            .children(|ui| match self.view {
                View::Songs => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Songs");
                    } else {
                        let count = self.songs.len();
                        self.header(ui, "Songs", count, "Search songs");
                    }
                    self.track_list(ui);
                }
                View::Favourites => {
                    let count = self.favourites.len();
                    self.header(ui, LIKED_SONGS_NAME, count, "Search Liked Songs");
                    self.track_list(ui);
                }
                View::Artists => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Artists");
                        self.track_list(ui);
                    } else {
                        let count = self.artists.len();
                        self.header(ui, "Artists", count, "");
                        let names = self.artists.clone();
                        self.group_grid(ui, GridKind::Artist, &names);
                    }
                }
                View::Albums => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Albums");
                        self.track_list(ui);
                    } else {
                        let count = self.albums.len();
                        self.header(ui, "Albums", count, "");
                        let names = self.albums.clone();
                        self.group_grid(ui, GridKind::Album, &names);
                    }
                }
                View::Genres => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Genres");
                        self.track_list(ui);
                    } else {
                        let count = self.genres.len();
                        self.header(ui, "Genres", count, "");
                        let names = self.genres.clone();
                        self.group_grid(ui, GridKind::Genre, &names);
                    }
                }
                View::Playlists => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Playlists");
                        self.track_list(ui);
                    } else {
                        self.playlists_page(ui);
                    }
                }
                View::Folders => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Folders");
                        self.track_list(ui);
                    } else {
                        let count = self.folders.len();
                        self.header(ui, "Folders", count, "");
                        let folders = self.folders.clone();
                        let confirming = self.confirm_remove_folder.clone();
                        let mut open = None;
                        let mut remove = None;
                        ui.list(folders.len())
                            .row_height(46)
                            .fill()
                            .show(|ui, row| {
                                let path = &folders[row];
                                let name = display_name(path);
                                let parent = path
                                    .parent()
                                    .map(|parent| parent.display().to_string())
                                    .unwrap_or_default();
                                let confirming_this = confirming.as_ref() == Some(path);
                                let (remove_clicked, response) = ui
                                    .row()
                                    .fill()
                                    .px(10)
                                    .gap(10)
                                    .items_center()
                                    .rounded(6)
                                    .hover(|style| {
                                        style.bg(theme.background.mix(theme.foreground, 0.05))
                                    })
                                    .children_with_response(|ui| {
                                        ui.icon(IconName::Folder)
                                            .size(18)
                                            .text_color(theme.muted_foreground);
                                        ui.column().w_fill().gap(1).children(|ui| {
                                            ui.text(&name).w_fill().truncate().font_medium();
                                            ui.text(&parent).text_sm().muted().w_fill().truncate();
                                        });
                                        ui.button("Remove folder")
                                            .icon(IconName::Trash)
                                            .small()
                                            .ghost()
                                            .icon_only()
                                            .tooltip(if confirming_this {
                                                "Press again to remove it from the library"
                                            } else {
                                                "Remove this folder from the library"
                                            })
                                            .clicked()
                                    });
                                if remove_clicked {
                                    remove = Some(path.clone());
                                } else if response.clicked() || response.double_clicked() {
                                    open = Some(Group::Folder(path.clone()));
                                }
                            });
                        if let Some(group) = open {
                            self.open_group(group);
                        }
                        if let Some(path) = remove {
                            if self.confirm_remove_folder.as_ref() == Some(&path) {
                                self.library.remove_folder(path);
                                self.confirm_remove_folder = None;
                                self.notify("Removing the folder from the library…");
                            } else {
                                self.confirm_remove_folder = Some(path);
                                self.notify(
                                    "Press the bin again to remove the folder from the library. \
                                     Files stay on disk.",
                                );
                            }
                        }
                    }
                }
            });
    }

    pub(crate) fn header(&mut self, ui: &mut Ui<'_>, title: &str, count: usize, search_hint: &str) {
        ui.row().w_fill().gap(12).items_center().children(|ui| {
            ui.heading(title);
            ui.text(count_label(count)).text_sm().muted();
            ui.spacer();
            if !search_hint.is_empty()
                && ui
                    .text_input(&mut self.search)
                    .placeholder(search_hint)
                    .w(240)
                    .changed()
            {
                self.rebuild_visible();
            }
        });
        if self.visible.is_empty() && !self.songs.is_empty() && !self.search.trim().is_empty() {
            ui.text("No tracks match the search.").muted();
        }
    }

    pub(crate) fn drill_header(&mut self, ui: &mut Ui<'_>, fallback: &str) {
        let theme = ui.theme();
        let title = match &self.drill {
            Some(Group::Artist(name)) | Some(Group::Album(name)) | Some(Group::Genre(name)) => {
                name.clone()
            }
            Some(Group::Playlist { name, .. }) => name.clone(),
            Some(Group::Folder(path)) => display_name(path),
            None => fallback.to_owned(),
        };
        let section = match &self.drill {
            Some(Group::Artist(_)) => "Artists",
            Some(Group::Album(_)) => "Albums",
            Some(Group::Genre(_)) => "Genres",
            Some(Group::Playlist { .. }) => "Playlists",
            Some(Group::Folder(_)) => "Folders",
            None => fallback,
        };
        let playlist = match &self.drill {
            Some(Group::Playlist { id, name }) => Some((*id, name.clone())),
            _ => None,
        };
        let count = self.drill_tracks.len();
        let total_ms: u64 = self
            .drill_tracks
            .iter()
            .map(|track| track.duration_ms)
            .sum();
        let cover_path = self.drill_tracks.first().map(|track| track.path.clone());
        if let Some(path) = cover_path.as_ref() {
            self.covers.request(path);
        }
        let cover = cover_path
            .as_ref()
            .and_then(|path| self.covers.get(path))
            .cloned();
        let mut back = false;
        let mut play_all = false;
        let mut shuffle = false;
        let mut add_songs = false;
        let mut delete = false;
        ui.row()
            .w_fill()
            .p(gap::LG)
            .gap(gap::LG)
            .items_center()
            .bg(theme.surface)
            .rounded(radius::MD)
            .children(|ui| {
                if let Some(bitmap) = cover {
                    ui.image(&bitmap).size(120, 120);
                } else {
                    ui.column()
                        .size(120, 120)
                        .bg(theme.muted)
                        .rounded(radius::MD)
                        .items_center()
                        .justify_center()
                        .children(|ui| {
                            ui.icon(IconName::MusicNote)
                                .size(40)
                                .text_color(theme.muted_foreground);
                        });
                }
                ui.column().w_fill().gap(gap::SM).children(|ui| {
                    ui.text(section.to_uppercase()).text_sm().muted();
                    ui.heading(&title);
                    ui.text(format!("{count} tracks · {}", format_duration(total_ms)))
                        .text_sm()
                        .muted();
                    ui.row()
                        .w_fill()
                        .gap(gap::SM)
                        .items_center()
                        .children(|ui| {
                            if ui
                                .button("Play all")
                                .icon(IconName::Play)
                                .primary()
                                .clicked()
                            {
                                play_all = true;
                            }
                            if ui.button("Shuffle").icon(IconName::Shuffle).clicked() {
                                shuffle = true;
                            }
                            if playlist.is_some() {
                                if ui.button("Add songs").icon(IconName::Plus).clicked() {
                                    add_songs = true;
                                }
                                let label = if self.confirm_delete
                                    == playlist.as_ref().map(|&(id, _)| id)
                                {
                                    "Confirm delete"
                                } else {
                                    "Delete"
                                };
                                if ui.button(label).icon(IconName::Trash).ghost().clicked() {
                                    delete = true;
                                }
                            }
                            ui.spacer();
                            if ui
                                .button("Back to")
                                .icon(IconName::ChevronLeft)
                                .ghost()
                                .clicked()
                            {
                                back = true;
                            }
                        });
                });
            });
        if back {
            let parent = match section {
                "Artists" => "/artists",
                "Albums" => "/albums",
                "Genres" => "/genres",
                "Playlists" => "/playlists",
                "Folders" => "/folders",
                _ => "/",
            };
            use_navigate(ui).push(parent);
        }
        if play_all {
            self.close_search_and_play_all();
        }
        if shuffle {
            if !self.queue.shuffle() {
                self.queue.toggle_shuffle();
            }
            self.close_search_and_play_all();
        }
        if add_songs {
            ui.open_dialog("add-songs");
        }
        if delete && let Some((id, name)) = playlist {
            if self.confirm_delete == Some(id) {
                self.library.remove_playlist(id);
                self.notify(format!("Deleted “{name}”"));
                use_navigate(ui).push("/playlists");
            } else {
                self.confirm_delete = Some(id);
            }
        }
    }

    pub(crate) fn close_search_and_play_all(&mut self) {
        self.search.clear();
        self.rebuild_visible();
        if let Some(&first) = self.visible.first() {
            self.play_base_index(first);
        }
    }

    pub(crate) fn playlists_page(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.row().w_fill().gap(12).items_center().children(|ui| {
            ui.heading("Playlists");
            let count = self.playlists.len();
            ui.text(playlist_count_label(count)).text_sm().muted();
            ui.spacer();
            ui.text_input(&mut self.new_playlist)
                .placeholder("New playlist name")
                .w(220);
        });

        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui
                .button("Create playlist")
                .icon(IconName::Plus)
                .primary()
                .clicked()
            {
                ui.open_dialog("create-playlist");
            }
            ui.text("Choose a playlist above a track list to add songs to it.")
                .text_sm()
                .muted();
        });

        if self.playlists.is_empty() {
            ui.text("No playlists yet.")
                .muted()
                .w_fill()
                .text_align(Align::Start);
            return;
        }

        let playlists = self.playlists.clone();
        let mut open = None;
        let mut play = None;
        ui.list(playlists.len())
            .row_height(46)
            .fill()
            .show(|ui, row| {
                let playlist = &playlists[row];
                let (start, response) = ui
                    .row()
                    .fill()
                    .px(10)
                    .gap(10)
                    .items_center()
                    .rounded(6)
                    .hover(|style| style.bg(theme.background.mix(theme.foreground, 0.05)))
                    .children_with_response(|ui| {
                        let cover_track =
                            self.index.latest_playlist_track(playlist.id).ok().flatten();
                        if let Some(track) = &cover_track {
                            self.covers.request(&track.path);
                        }
                        if let Some(bitmap) = cover_track
                            .as_ref()
                            .and_then(|track| self.covers.get(&track.path))
                        {
                            ui.image(bitmap).size(36, 36);
                        } else {
                            ui.icon(IconName::List)
                                .size(18)
                                .text_color(theme.muted_foreground);
                        }
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.text(&playlist.name).w_fill().truncate().font_medium();
                            ui.text(count_label(playlist.track_count)).text_sm().muted();
                        });
                        ui.button("Play")
                            .icon(IconName::Play)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Play this playlist")
                            .clicked()
                    });
                if start {
                    play = Some(playlist.id);
                } else if response.clicked() || response.double_clicked() {
                    open = Some((playlist.id, playlist.name.clone()));
                }
            });

        if let Some(id) = play {
            match self.index.playlist_tracks(id) {
                Ok(tracks) if !tracks.is_empty() => {
                    self.queue.reset(tracks, 0);
                    self.start_current();
                }
                Ok(_) => self.report("This playlist has no tracks yet."),
                Err(error) => self.report(error.to_string()),
            }
        }
        if let Some((id, _)) = open {
            self.router.push(format!("/playlists/{id}"));
        }
    }

    /// The first-run state from the reference design.
    pub(crate) fn empty_library(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.column()
            .fill()
            .items_center()
            .justify_center()
            .gap(gap::LG)
            .children(|ui| {
                ui.column()
                    .w(128)
                    .h(128)
                    .bg(theme.muted)
                    .rounded(radius::MD)
                    .items_center()
                    .justify_center()
                    .children(|ui| {
                        ui.icon(IconName::MusicNote)
                            .size(64)
                            .text_color(theme.muted_foreground);
                    });
                ui.heading("Your local library is empty");
                ui.text(
                    "Point Utahime to a folder on your drive to index FLAC, ALAC, MP3, OGG, \
                     and synced .lrc lyrics—100% offline.",
                )
                .muted()
                .w(420);
                if ui
                    .button("Add folder")
                    .icon(IconName::Plus)
                    .primary()
                    .clicked()
                {
                    ui.show_file_dialog(
                        "add-folder",
                        FileDialog::open_folder().title("Add a music folder"),
                    );
                }
                ui.text("Tip: Drag & drop a music folder anywhere in this window")
                    .text_sm()
                    .muted();
            });
    }

    /// The track table from the reference design: cover, title, album, format, duration.
    pub(crate) fn track_list(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        if self.visible.is_empty() {
            let no_music = self.songs.is_empty();
            let favourites = self.view == View::Favourites && self.drill.is_none();
            ui.column()
                .fill()
                .items_center()
                .justify_center()
                .gap(8)
                .children(|ui| {
                    ui.icon(if favourites {
                        IconName::Heart
                    } else {
                        IconName::Music
                    })
                    .size(44)
                    .text_color(theme.muted_foreground);
                    ui.heading(if no_music {
                        "No music yet"
                    } else if self.search.trim().is_empty() && favourites {
                        "No favourites yet"
                    } else if self.search.trim().is_empty() {
                        "Nothing here"
                    } else {
                        "No matches"
                    });
                    if no_music {
                        ui.text("Add a folder to start building your library.")
                            .muted();
                        if ui
                            .button("Add folder")
                            .icon(IconName::Plus)
                            .primary()
                            .clicked()
                        {
                            ui.show_file_dialog(
                                "add-folder",
                                FileDialog::open_folder().title("Add a music folder"),
                            );
                        }
                    }
                });
            return;
        }

        ui.row()
            .w_fill()
            .px(10)
            .gap(10)
            .items_center()
            .children(|ui| {
                ui.text("#").text_sm().muted().w(28);
                ui.text("Title").text_sm().muted().w_fill();
                ui.text("Album").text_sm().muted().w(180);
                ui.text("Format").text_sm().muted().w(80);
                ui.text("Duration")
                    .text_sm()
                    .muted()
                    .w(56)
                    .text_align(Align::End);
            });

        let base: Vec<_> = self.base_tracks().to_vec();
        let visible = self.visible.clone();
        let current_id = self.now_playing.as_ref().map(|track| track.id);
        let mut play = None;
        ui.list(visible.len())
            .row_height(52)
            .fill()
            .show(|ui, row| {
                let base_index = visible[row];
                let track = &base[base_index];
                self.covers.request(&track.path);
                let bitmap = self.covers.get(&track.path).cloned();
                let is_current = current_id == Some(track.id);
                let background = if is_current {
                    theme.background.mix(theme.accent, 0.16)
                } else {
                    theme.background
                };
                let format = track
                    .path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                let (_, response) = ui
                    .row()
                    .fill()
                    .px(10)
                    .gap(10)
                    .items_center()
                    .rounded(6)
                    .bg(background)
                    .hover(|style| style.bg(theme.background.mix(theme.foreground, 0.05)))
                    .children_with_response(|ui| {
                        if let Some(bitmap) = bitmap {
                            ui.image(&bitmap).size(40, 40);
                        } else {
                            ui.column()
                                .size(40, 40)
                                .bg(theme.muted)
                                .rounded(4)
                                .items_center()
                                .justify_center()
                                .children(|ui| {
                                    ui.icon(IconName::MusicNote)
                                        .size(18)
                                        .text_color(theme.muted_foreground);
                                });
                        }
                        ui.text((row + 1).to_string())
                            .text_sm()
                            .muted()
                            .w(28)
                            .text_align(Align::End);
                        ui.column().w_fill().gap(1).children(|ui| {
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
                        ui.text(format).text_sm().muted().w(80);
                        ui.text(format_duration(track.duration_ms))
                            .text_sm()
                            .muted()
                            .w(56)
                            .text_align(Align::End);
                    });
                if response.clicked() || response.double_clicked() {
                    play = Some(base_index);
                }
            });
        if let Some(index) = play {
            self.play_base_index(index);
        }
    }
}

/// The kind of group shown in a browse grid.
#[derive(Debug, Clone, Copy)]
pub(crate) enum GridKind {
    /// Artist cards use a circular crop.
    Artist,
    /// Album cards use square cover art.
    Album,
    /// Genre cards use a tag glyph until a cover is available.
    Genre,
}

impl Utahime {
    /// A compact card grid matching the reference design's browse pages.
    pub(crate) fn group_grid(&mut self, ui: &mut Ui<'_>, kind: GridKind, names: &[String]) {
        let theme = ui.theme();
        if names.is_empty() {
            ui.text("Nothing indexed yet.").muted();
            return;
        }
        ui.scroll().fill().children(|ui| {
            for row in names.chunks(3) {
                ui.row().w_fill().gap(gap::MD).children(|ui| {
                    for name in row {
                        let tracks = match kind {
                            GridKind::Artist => self.index.tracks_by_artist(name).ok(),
                            GridKind::Album => self.index.tracks_by_album(name).ok(),
                            GridKind::Genre => self.index.tracks_by_genre(name).ok(),
                        };
                        let cover_path = tracks
                            .as_ref()
                            .and_then(|tracks| tracks.first())
                            .map(|track| track.path.clone());
                        if let Some(path) = cover_path.as_ref() {
                            self.covers.request(path);
                        }
                        let bitmap = cover_path.as_ref().and_then(|path| self.covers.get(path));
                        let subtitle = tracks
                            .as_ref()
                            .map(|tracks| format!("{} tracks", tracks.len()))
                            .unwrap_or_default();
                        let route = match kind {
                            GridKind::Artist => format!("/artists/{name}"),
                            GridKind::Album => format!("/albums/{name}"),
                            GridKind::Genre => format!("/genres/{name}"),
                        };
                        let icon = match kind {
                            GridKind::Artist => IconName::User,
                            GridKind::Album => IconName::Headphones,
                            GridKind::Genre => IconName::Tag,
                        };
                        let (_, response) = ui
                            .column()
                            .w_fill()
                            .p(gap::MD)
                            .gap(gap::SM)
                            .bg(theme.surface)
                            .rounded(radius::MD)
                            .children_with_response(|ui| {
                                ui.column()
                                    .w_fill()
                                    .h(220)
                                    .bg(theme.muted)
                                    .rounded(if matches!(kind, GridKind::Artist) {
                                        120.0
                                    } else {
                                        radius::SM
                                    })
                                    .items_center()
                                    .justify_center()
                                    .children(|ui| {
                                        if let Some(bitmap) = bitmap {
                                            ui.image(bitmap).w(216).h(216);
                                        } else {
                                            ui.icon(icon)
                                                .size(56)
                                                .text_color(theme.muted_foreground);
                                        }
                                    });
                                ui.text(name).w_fill().truncate().font_medium();
                                ui.text(subtitle).text_sm().muted();
                            });
                        if response.clicked() {
                            use_navigate(ui).push(&route);
                        }
                    }
                });
            }
        });
    }
}
