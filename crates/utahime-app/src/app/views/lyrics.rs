//! View methods for the lyrics screens.
//! Split out of `app.rs` so each screen stays small and reviewable.

use crate::app::*;
use crate::design::{gap, radius};

impl Utahime {
    pub(crate) fn lyrics_panel(&mut self, ui: &mut Ui<'_>, width: f32) {
        let theme = ui.theme();
        let loading = self.lyrics.loading();
        let synced = self.lyrics.current().is_some_and(|lyrics| lyrics.synced);
        // The design names the sidecar file beside the header, so derive what lookup found.
        let sidecar = self
            .now_playing
            .as_ref()
            .and_then(|track| track.path.file_stem())
            .and_then(|stem| stem.to_str())
            .map(|stem| format!("{stem}.{}", if synced { "lrc" } else { "txt" }));
        let next_title = self.queue.peek_next(true).map(|track| track.title.clone());
        let lyrics = self.lyrics.current();
        let position_ms = self.position_ms;
        // Plain-text lyrics get an estimated timeline from the track length.
        let duration_ms = self.duration_ms;
        let previous_line = self.lyric_line;
        let mut hide = false;
        let mut seek_to = None;
        let mut active_line = None;

        ui.column()
            .w(width)
            .h_fill()
            .p(gap::MD)
            .gap(gap::MD)
            .bg(theme.muted)
            .rounded(radius::MD)
            .children(|ui| {
                ui.row()
                    .w_fill()
                    .items_center()
                    .gap(gap::SM)
                    .children(|ui| {
                        ui.column()
                            .w(26)
                            .h(26)
                            .items_center()
                            .justify_center()
                            .bg(theme.accent.alpha(0.16))
                            .rounded(radius::SM)
                            .children(|ui| {
                                ui.icon(IconName::Highlight)
                                    .size(14)
                                    .text_color(theme.accent);
                            });
                        ui.text(if synced {
                            "Synced Lyrics"
                        } else {
                            "Plain Lyrics"
                        })
                        .font_medium();
                        if let Some(name) = sidecar.as_ref() {
                            ui.text(name).text_sm().muted();
                        }
                        ui.spacer();
                        ui.text(if theme.motion > 0.0 {
                            "Auto-scroll: ON"
                        } else {
                            "Auto-scroll: OFF"
                        })
                        .text_sm()
                        .muted();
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
                ui.separator();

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

                active_line = if lyrics.synced {
                    lyrics.line_at(position_ms)
                } else {
                    pseudo_active_line(&lyrics.lines, position_ms, duration_ms)
                };
                let list = ui
                    .list(lyrics.lines.len())
                    .row_height(LYRIC_ROW_HEIGHT)
                    .fill()
                    .show(|ui, row| {
                        let line = &lyrics.lines[row];
                        let is_active = active_line == Some(row);
                        // Unsynced lines animate too, so plain text still breathes with the song
                        // instead of sitting dead in the panel.
                        let emphasis = ui.animate(("lyric", row), lyric_emphasis(active_line, row));
                        let color = if is_active {
                            theme.foreground.mix(theme.accent, 0.35)
                        } else {
                            theme.muted_foreground.mix(theme.foreground, emphasis)
                        };
                        let size = theme.font_size_sm + emphasis * 2.0;
                        let mut container = ui
                            .row()
                            .fill()
                            .px(gap::SM)
                            .gap(gap::SM)
                            .items_center()
                            .rounded(radius::MD)
                            .hover(|style| style.bg(theme.background.mix(theme.foreground, 0.05)));
                        // The design outlines the line being sung instead of only brightening it.
                        if is_active {
                            container = container
                                .bg(theme.background.mix(theme.foreground, 0.06))
                                .border(1, theme.accent.alpha(0.55));
                        }
                        let (_, response) = container.children_with_response(|ui| {
                            if lyrics.synced {
                                ui.text(format_duration(line.at_ms))
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .w(44);
                            }
                            if is_active && lyrics.synced && !line.words.is_empty() {
                                let current = lyrics.word_at(row, position_ms);
                                ui.rich_text::<()>(|text| {
                                    for (index, word) in line.words.iter().enumerate() {
                                        let sung = current.is_some_and(|current| index <= current);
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

                if active_line != previous_line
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
                ui.separator();
                ui.row()
                    .w_fill()
                    .items_center()
                    .gap(gap::SM)
                    .children(|ui| {
                        ui.text(
                            "Click any line to seek · Space Play/Pause · ←/→ 5s · \
                             Shift+←/→ change track",
                        )
                        .text_sm()
                        .muted();
                        ui.spacer();
                        if let Some(next) = next_title.as_ref() {
                            ui.text(format!("Next: {next}"))
                                .text_sm()
                                .muted()
                                .truncate();
                        }
                    });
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

/// Estimates which line is being sung in a file that has no timestamps.
///
/// Each line gets a share of the track proportional to its length, plus a small pause, so the
/// highlight and auto-scroll track the song even for plain-text lyrics. Returns `None` before a
/// duration is known.
fn pseudo_active_line(
    lines: &[utahime_lyrics::Line],
    position_ms: u64,
    duration_ms: u64,
) -> Option<usize> {
    if lines.is_empty() || duration_ms == 0 {
        return None;
    }
    let weight = |line: &utahime_lyrics::Line| (line.text.chars().count() as u64).max(1) + 6;
    let total: u64 = lines.iter().map(weight).sum();
    if total == 0 {
        return None;
    }
    let position = position_ms.min(duration_ms);
    let mut elapsed = 0_u64;
    let mut active = 0;
    for (index, line) in lines.iter().enumerate() {
        active = index;
        let span = duration_ms.saturating_mul(weight(line)) / total;
        if position < elapsed.saturating_add(span) {
            break;
        }
        elapsed = elapsed.saturating_add(span);
    }
    Some(active)
}
