//! Library tools: single-track and batch tag editing, cover changes, and playlist creation.

use std::path::PathBuf;

use cpui::FileDialog;
use utahime_library::TagEdit;

use crate::app::*;

impl Utahime {
    /// Fills the tag editor from the current selection and opens it.
    pub(crate) fn open_tag_editor(&mut self, ui: &mut Ui<'_>) {
        let track = self
            .now_playing
            .clone()
            .or_else(|| {
                self.selected
                    .and_then(|base| self.base_tracks().get(base).cloned())
            })
            .or_else(|| self.songs.first().cloned());
        let Some(track) = track else {
            self.notify("Select a track to edit its tags");
            return;
        };
        self.tag_paths = vec![track.path.clone()];
        let tags = read_tags(&track.path).unwrap_or_default();
        self.tag_title = tags.title.unwrap_or_default();
        self.tag_artist = tags.artist.unwrap_or_default();
        self.tag_album = tags.album.unwrap_or_default();
        self.tag_genre = tags.genre.unwrap_or_default();
        self.tag_lyrics = tags.lyrics.unwrap_or_default();
        self.cover_image = None;
        ui.open_dialog("edit-tags");
    }

    /// The tag editor sheet, including batch and cover actions.
    pub(crate) fn tag_sheet(&mut self, ui: &mut Ui<'_>) {
        ui.sheet("edit-tags")
            .title("Edit tags")
            .description("Changes are written to the local file; no network is used.")
            .size(460)
            .children(|ui| {
                ui.column().fill().gap(10).children(|ui| {
                    ui.text_input(&mut self.tag_title)
                        .placeholder("Title")
                        .w_fill();
                    ui.text_input(&mut self.tag_artist)
                        .placeholder("Artist")
                        .w_fill();
                    ui.text_input(&mut self.tag_album)
                        .placeholder("Album")
                        .w_fill();
                    ui.text_input(&mut self.tag_genre)
                        .placeholder("Genre")
                        .w_fill();
                    ui.text("Embedded lyrics").font_medium();
                    ui.text_input(&mut self.tag_lyrics)
                        .placeholder("[00:01.00]Lyrics go here")
                        .multiline(4)
                        .w_fill();
                    ui.separator();
                    if ui
                        .switch(&mut self.tag_batch, "Apply to every track in this list")
                        .changed()
                    {
                        self.tag_paths = self.visible_paths();
                    }
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        if ui.button("Choose cover").icon(IconName::Image).clicked() {
                            ui.show_file_dialog(
                                "cover-image",
                                FileDialog::open_file()
                                    .title("Choose a cover image")
                                    .filter("Images", &["png", "jpg", "jpeg"]),
                            );
                        }
                        if let Some(image) = self.cover_image.as_ref() {
                            ui.text(image.file_name().unwrap_or_default().to_string_lossy())
                                .text_sm()
                                .muted()
                                .truncate();
                        }
                    });
                    ui.row().w_fill().gap(8).justify_end().children(|ui| {
                        if ui.button("Cancel").ghost().clicked() {
                            self.tag_title.clear();
                            self.tag_artist.clear();
                            self.tag_album.clear();
                            self.tag_genre.clear();
                            self.tag_lyrics.clear();
                            self.tag_paths.clear();
                            ui.close_dialog("edit-tags");
                        }
                        if ui.button("Save tags").primary().clicked() {
                            self.save_tag_edit();
                            ui.close_dialog("edit-tags");
                        }
                    });
                });
            });
        if let Some(paths) = ui.file_dialog_result("cover-image") {
            self.cover_image = paths.iter().next().cloned();
        }
    }

    /// The create-playlist dialog, matched to the reference design's copy.
    pub(crate) fn playlist_dialog(&mut self, ui: &mut Ui<'_>) {
        ui.sheet("create-playlist")
            .title("Create new playlist")
            .description("Saved locally in your library — no account required.")
            .size(420)
            .children(|ui| {
                ui.column().fill().gap(10).children(|ui| {
                    ui.text("Playlist name").font_medium();
                    ui.text_input(&mut self.new_playlist)
                        .placeholder("Enter playlist title...")
                        .w_fill();
                    ui.row().w_fill().gap(8).justify_end().children(|ui| {
                        if ui.button("Cancel").ghost().clicked() {
                            self.new_playlist.clear();
                            ui.close_dialog("create-playlist");
                        }
                        if ui.button("Create").primary().clicked() {
                            let name = self.new_playlist.trim().to_owned();
                            if name.is_empty() {
                                self.report("A playlist needs a name.");
                            } else {
                                self.library.create_playlist(name.clone());
                                self.new_playlist.clear();
                                self.notify(format!("Created “{name}”"));
                                ui.close_dialog("create-playlist");
                            }
                        }
                    });
                });
            });
    }

    /// Sends the edit and optional cover to the library worker.
    fn save_tag_edit(&mut self) {
        let paths = std::mem::take(&mut self.tag_paths);
        let edit = TagEdit {
            title: Self::non_empty(&self.tag_title),
            artist: Self::non_empty(&self.tag_artist),
            album: Self::non_empty(&self.tag_album),
            genre: Self::non_empty(&self.tag_genre),
            lyrics: (!self.tag_lyrics.is_empty()).then(|| self.tag_lyrics.clone()),
        };
        let image = self.cover_image.take();
        if paths.is_empty() || (edit.is_empty() && image.is_none()) {
            self.notify("Nothing to save");
            return;
        }
        for path in &paths {
            if !edit.is_empty() {
                self.library.write_tags(path.clone(), edit.clone());
            }
            if let Some(image) = image.as_ref() {
                self.library.write_cover(path.clone(), image.clone());
            }
        }
        self.notify(format!("Updated {} track(s)", paths.len()));
    }

    fn non_empty(value: &str) -> Option<String> {
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_owned())
    }

    /// Paths of all visible tracks, for batch edits.
    fn visible_paths(&self) -> Vec<PathBuf> {
        self.visible
            .iter()
            .filter_map(|&index| self.base_tracks().get(index))
            .map(|track| track.path.clone())
            .collect()
    }

    /// The playlist detail screen's song picker: the only place songs are added or removed.
    pub(crate) fn add_songs_sheet(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let Some(Group::Playlist { id, .. }) = self.drill.clone() else {
            return;
        };
        let needle = self.playlist_picker_search.trim().to_lowercase();
        let candidates: Vec<_> = self
            .songs
            .iter()
            .filter(|track| {
                needle.is_empty()
                    || track.title.to_lowercase().contains(&needle)
                    || track.artist.to_lowercase().contains(&needle)
                    || track.album.to_lowercase().contains(&needle)
            })
            .take(80)
            .cloned()
            .collect();
        let members: std::collections::HashSet<i64> = if id == LIKED_SONGS_ID {
            self.favourite_ids.clone()
        } else {
            self.index
                .playlist_tracks(id)
                .unwrap_or_default()
                .into_iter()
                .map(|track| track.id.0)
                .collect()
        };
        ui.sheet("add-songs")
            .title("Add songs")
            .description("Search your local library and add tracks to this playlist.")
            .size(560)
            .children(|ui| {
                ui.column().fill().gap(8).children(|ui| {
                    ui.text_input(&mut self.playlist_picker_search)
                        .placeholder("Search songs, artists, albums")
                        .w_fill();
                    ui.scroll().fill().children(|ui| {
                        ui.list(candidates.len())
                            .row_height(52)
                            .fill()
                            .show(|ui, row| {
                                let track = &candidates[row];
                                self.covers.request(&track.path);
                                let bitmap = self.covers.get(&track.path).cloned();
                                let added = members.contains(&track.id.0);
                                let (_, response) = ui
                                    .row()
                                    .fill()
                                    .px(10)
                                    .gap(10)
                                    .items_center()
                                    .rounded(6)
                                    .children_with_response(|ui| {
                                        if let Some(bitmap) = bitmap {
                                            ui.image(&bitmap).size(40, 40);
                                        } else {
                                            ui.icon(IconName::MusicNote)
                                                .size(20)
                                                .text_color(theme.muted_foreground);
                                        }
                                        ui.column().w_fill().gap(2).children(|ui| {
                                            ui.text(&track.title).w_fill().truncate().font_medium();
                                            ui.text(&track.artist)
                                                .text_sm()
                                                .muted()
                                                .w_fill()
                                                .truncate();
                                        });
                                        let label = if added { "Remove" } else { "Add" };
                                        let _ = ui.button(label).small().primary().clicked();
                                    });
                                if response.clicked() {
                                    if id == LIKED_SONGS_ID {
                                        self.toggle_favourite(track.id, &track.title);
                                    } else if added {
                                        self.library.remove_from_playlist(id, track.id);
                                        self.notify(format!("Removed “{}”", track.title));
                                    } else {
                                        self.library.add_to_playlist(id, track.id);
                                        self.notify(format!("Added “{}”", track.title));
                                    }
                                }
                            });
                    });
                });
            });
    }
}
