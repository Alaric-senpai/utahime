//! View methods for the lyrics screens.
//! Split out of `app.rs` so each screen stays small and reviewable.

use crate::app::*;

impl Utahime {
    pub(crate) fn lyrics_panel(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let track = self.now_playing.as_ref();
        let title = track.map(|track| track.title.clone());
        let artist = track.map(|track| track.artist.clone());
        let loading = self.lyrics.loading();
        let lyrics = self.lyrics.current();
        let position_ms = self.position_ms;
        let previous_line = self.lyric_line;
        let mut hide = false;
        let mut seek_to = None;
        let mut active_line = None;

        ui.column()
            .w(310)
            .h_fill()
            .p(14)
            .gap(10)
            .bg(theme.muted)
            .children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.heading("Lyrics");
                    ui.spacer();
                    if ui
                        .button("Hide lyrics")
                        .icon(IconName::ChevronRight)
                        .small()
                        .ghost()
                        .icon_only()
                        .tooltip("Hide the lyrics panel")
                        .clicked()
                    {
                        hide = true;
                    }
                });

                let (Some(title), Some(artist)) = (title.as_ref(), artist.as_ref()) else {
                    ui.text("Nothing playing")
                        .muted()
                        .w_fill()
                        .text_align(Align::Start);
                    ui.text("Pick a song to see its lyrics.")
                        .text_sm()
                        .muted()
                        .w_fill()
                        .text_align(Align::Start);
                    return;
                };
                ui.column().w_fill().gap(1).children(|ui| {
                    ui.text(title).font_medium().w_fill().truncate();
                    ui.text(artist).text_sm().muted().w_fill().truncate();
                });

                let Some(lyrics) = lyrics else {
                    if loading {
                        ui.text("Loading lyrics…").muted();
                    } else {
                        ui.text("No lyrics file next to this track.")
                            .muted()
                            .w_fill()
                            .text_align(Align::Start);
                        ui.text("Add a .lrc or .txt file with the same name as the song.")
                            .text_sm()
                            .muted()
                            .w_fill()
                            .text_align(Align::Start);
                    }
                    return;
                };

                if !lyrics.synced {
                    ui.text("Unsynced lyrics")
                        .text_sm()
                        .muted()
                        .w_fill()
                        .text_align(Align::Start);
                }
                active_line = lyrics.line_at(position_ms);
                let list = ui
                    .list(lyrics.lines.len())
                    .row_height(LYRIC_ROW_HEIGHT)
                    .fill()
                    .show(|ui, row| {
                        let line = &lyrics.lines[row];
                        let is_active = active_line == Some(row);
                        let emphasis = if lyrics.synced {
                            ui.animate(("lyric", row), lyric_emphasis(active_line, row))
                        } else {
                            0.0
                        };
                        let color = theme.muted_foreground.mix(theme.foreground, emphasis);
                        let size = theme.font_size_sm + emphasis * 2.0;
                        let (_, response) = ui
                            .row()
                            .fill()
                            .px(6)
                            .items_center()
                            .rounded(4)
                            .hover(|style| style.bg(theme.background.mix(theme.foreground, 0.05)))
                            .children_with_response(|ui| {
                                if is_active && lyrics.synced && !line.words.is_empty() {
                                    let current = lyrics.word_at(row, position_ms);
                                    ui.rich_text::<()>(|text| {
                                        for (index, word) in line.words.iter().enumerate() {
                                            let sung =
                                                current.is_some_and(|current| index <= current);
                                            let run = text.text(word.text.as_str());
                                            if sung {
                                                run.text_color(theme.foreground)
                                                    .font_bold()
                                                    .bg(theme.accent.alpha(0.16));
                                            } else {
                                                run.text_color(theme.muted_foreground);
                                            }
                                        }
                                    })
                                    .w_fill()
                                    .truncate()
                                    .text_size(size)
                                    .text_color(color);
                                } else {
                                    let text = ui
                                        .text(if line.text.is_empty() {
                                            " "
                                        } else {
                                            line.text.as_str()
                                        })
                                        .w_fill()
                                        .truncate()
                                        .text_size(size)
                                        .text_color(color);
                                    if is_active {
                                        text.font_medium();
                                    }
                                }
                            });
                        if response.clicked() && lyrics.synced {
                            seek_to = Some(line.at_ms);
                        }
                    });

                if lyrics.synced
                    && active_line != previous_line
                    && let Some(active) = active_line
                {
                    if theme.motion <= 0.0 {
                        ui.scroll_to_row(&list, active);
                        self.lyric_scroll = None;
                    } else {
                        self.lyric_scroll = Some(LyricScroll {
                            from: ui.scroll_offset(&list),
                            to: lyric_scroll_target(active),
                            started: Instant::now(),
                        });
                    }
                }
                if let Some(scroll) = self.lyric_scroll {
                    let progress = (scroll.started.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
                    let eased = 1.0 - (1.0 - progress).powi(3);
                    ui.set_scroll_offset(&list, scroll.from + (scroll.to - scroll.from) * eased);
                    if progress >= 1.0 {
                        self.lyric_scroll = None;
                    } else {
                        ui.request_repaint_after(Duration::from_millis(16));
                    }
                }
            });

        if hide {
            self.show_lyrics = false;
            self.lyric_line = None;
            self.lyric_scroll = None;
        } else if lyrics.is_some() {
            self.lyric_line = active_line;
        }
        if let Some(position) = seek_to {
            self.last_seek = Instant::now();
            self.position_ms = position;
            self.seek_ms = position as f64;
            self.player.seek(position);
        }
    }
}
