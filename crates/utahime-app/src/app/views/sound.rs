//! View methods for the sound screens.
//! Split out of `app.rs` so each screen stays small and reviewable.

use cpui::Color;

use crate::app::*;
use crate::design::{gap, radius, tone_accent};

impl Utahime {
    /// The equalizer and playback controls, shared by the sound sheet and the EQ page.
    pub(crate) fn equalizer_controls(&mut self, ui: &mut Ui<'_>) {
        self.eq_preset_select(ui);
        self.eq_band_sliders(ui);
        self.tone_and_space(ui);
        self.playback_speed(ui);
        self.sleep_timer(ui);
    }

    /// The full equalizer page, following the reference design: a cover-tinted glow, the
    /// preset chips, the vertical 10-band rack, and the remaining sound settings below it.
    pub(crate) fn equalizer_screen(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let dark = self.appearance != Appearance::Light;
        let base = theme.muted;
        // The header wash comes from the current dynamic theme, not a fixed orange.
        let glow = base.mix(
            Color::hex(tone_accent(self.palette.accent, dark).to_hex()),
            0.30,
        );
        let mut reset = false;
        let mut toggle = false;

        ui.column()
            .fill()
            .bg(base)
            .border(1, theme.border)
            .rounded(radius::MD)
            .children(|ui| {
                ui.column()
                    .w_fill()
                    .p(gap::LG)
                    .gap(gap::MD)
                    .bg(glow)
                    .children(|ui| {
                        ui.row()
                            .w_fill()
                            .items_center()
                            .gap(gap::MD)
                            .children(|ui| {
                                ui.heading("Equalizer");
                                ui.text("10-band parametric · 48kHz local DSP")
                                    .text_sm()
                                    .muted();
                                ui.spacer();
                                if eq_pill(ui, "Reset flat", None, false) {
                                    reset = true;
                                }
                                if eq_pill(
                                    ui,
                                    if self.eq_enabled {
                                        "EQ Active"
                                    } else {
                                        "EQ Off"
                                    },
                                    Some(IconName::Power),
                                    self.eq_enabled,
                                ) {
                                    toggle = true;
                                }
                            });
                    });
                // No gradients in CPUI: a few fading bands blend the wash into the panel.
                for step in (0..8).rev() {
                    let t = step as f32 / 8.0;
                    ui.column().w_fill().h(3).bg(glow.mix(base, 1.0 - t));
                }

                self.eq_preset_chips(ui);

                ui.scroll().fill().children(|ui| {
                    ui.column().w_fill().p(gap::LG).gap(gap::LG).children(|ui| {
                        self.eq_rack(ui);
                        ui.column()
                            .w_fill()
                            .p(gap::LG)
                            .gap(gap::MD)
                            .bg(theme.surface)
                            .border(1, theme.border)
                            .rounded(radius::MD)
                            .children(|ui| {
                                self.tone_and_space(ui);
                                ui.separator();
                                self.playback_speed(ui);
                                ui.separator();
                                self.sleep_timer(ui);
                            });
                    });
                });
            });

        if reset {
            self.equalizer_preset = Some(EqualizerPreset::Flat);
            self.dsp.equalizer = [0.0; BANDS];
            self.apply_dsp();
        }
        if toggle {
            self.eq_enabled = !self.eq_enabled;
            self.library
                .set_setting("eq_enabled", if self.eq_enabled { "on" } else { "off" });
            self.apply_dsp();
        }
    }

    /// The preset dropdown used by the compact sound sheet.
    fn eq_preset_select(&mut self, ui: &mut Ui<'_>) {
        ui.text("Equalizer").font_medium();
        let mut preset = self.equalizer_preset;
        if ui
            .select(&mut preset, &self.preset_options)
            .w_fill()
            .changed()
        {
            self.equalizer_preset = preset;
            if let Some(preset) = preset {
                self.dsp.equalizer = preset.gains();
            }
            self.apply_dsp();
        }
    }

    /// The horizontal band sliders used by the compact sound sheet.
    fn eq_band_sliders(&mut self, ui: &mut Ui<'_>) {
        let mut changed = false;
        for (index, label) in BAND_LABELS.iter().enumerate() {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                ui.text(*label).text_sm().muted().w(36);
                if ui
                    .slider(&mut self.dsp.equalizer[index], -MAX_GAIN_DB..=MAX_GAIN_DB)
                    .changed()
                {
                    changed = true;
                }
                ui.text(format!("{:+.0} dB", self.dsp.equalizer[index]))
                    .text_sm()
                    .w(52)
                    .text_align(Align::End);
            });
        }
        if changed {
            self.equalizer_preset = None;
            self.apply_dsp();
        }
    }

    /// The preset chips above the rack, with the active preset named beside them.
    fn eq_preset_chips(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let mut chosen = None;
        ui.row()
            .w_fill()
            .px(gap::LG)
            .pb(gap::MD)
            .items_center()
            .gap(gap::MD)
            .children(|ui| {
                ui.flow().gap(gap::SM).children(|ui| {
                    for preset in EqualizerPreset::ALL {
                        let active = self.equalizer_preset == Some(preset);
                        let (_, response) = ui
                            .row()
                            .px(12)
                            .py(4)
                            .rounded_full()
                            .bg(if active {
                                theme.foreground
                            } else {
                                theme.surface
                            })
                            .border(
                                1,
                                if active {
                                    theme.foreground
                                } else {
                                    theme.border
                                },
                            )
                            .hover(|style| style.bg(theme.secondary))
                            .children_with_response(|ui| {
                                ui.text(preset.name()).text_sm().text_color(if active {
                                    theme.background
                                } else {
                                    theme.muted_foreground
                                });
                            });
                        if response.clicked() {
                            chosen = Some(preset);
                        }
                    }
                });
                ui.spacer();
                ui.text(format!(
                    "Preset: {}",
                    self.equalizer_preset
                        .map(EqualizerPreset::name)
                        .unwrap_or("Custom")
                ))
                .text_sm()
                .text_color(theme.accent);
            });
        if let Some(preset) = chosen {
            self.equalizer_preset = Some(preset);
            self.dsp.equalizer = preset.gains();
            self.apply_dsp();
        }
    }

    /// The vertical 10-band rack with the preamp, crossfade, and ReplayGain strip.
    fn eq_rack(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let mut changed = false;
        ui.column()
            .w_fill()
            .p(gap::LG)
            .gap(gap::MD)
            .bg(theme.surface)
            .border(1, theme.border)
            .rounded(radius::MD)
            .children(|ui| {
                ui.row().w_fill().gap(gap::SM).children(|ui| {
                    for (index, label) in BAND_LABELS.iter().enumerate() {
                        if band_fader(ui, label, &mut self.dsp.equalizer[index]) {
                            changed = true;
                        }
                    }
                });
                ui.separator();
                ui.row()
                    .w_fill()
                    .gap(gap::MD)
                    .items_center()
                    .children(|ui| {
                        ui.text("Preamp").text_sm().muted();
                        if ui
                            .slider(&mut self.dsp.preamp, -12.0..=12.0)
                            .w_fill()
                            .changed()
                        {
                            changed = true;
                        }
                        ui.text(format!("{:+.1} dB", self.dsp.preamp))
                            .text_sm()
                            .muted()
                            .w(56)
                            .text_align(Align::End);

                        ui.text("Crossfade").text_sm().muted();
                        let mut crossfade = self.crossfade_secs;
                        if ui.select(&mut crossfade, &CROSSFADE_OPTIONS).changed() {
                            self.crossfade_secs = crossfade;
                            self.library.set_setting("crossfade", crossfade.to_string());
                            self.player.set_crossfade(crossfade);
                        }

                        ui.text("ReplayGain").text_sm().muted();
                        let mut replay = self.replay_gain;
                        if ui.select(&mut replay, &REPLAY_GAIN_OPTIONS).changed() {
                            self.replay_gain = replay;
                            self.library
                                .set_setting("replay_gain", replay_gain_key(replay));
                            self.player.set_replay_gain(replay);
                        }
                    });
            });
        if changed {
            self.equalizer_preset = EqualizerPreset::ALL
                .into_iter()
                .find(|preset| preset.matches(&self.dsp.equalizer));
            self.apply_dsp();
        }
    }

    /// Bass boost, reverb, and stereo width.
    pub(crate) fn tone_and_space(&mut self, ui: &mut Ui<'_>) {
        ui.text("Tone and space").font_medium();
        let mut changed = false;
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text("Bass boost").text_sm().muted().w(90);
            if ui.slider(&mut self.dsp.bass_boost, 0.0..=1.0).changed() {
                changed = true;
            }
            ui.text(format!("{:.0}%", self.dsp.bass_boost * 100.0))
                .text_sm()
                .w(44)
                .text_align(Align::End);
        });
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text("Reverb").text_sm().muted().w(90);
            if ui.slider(&mut self.dsp.reverb, 0.0..=1.0).changed() {
                changed = true;
            }
            ui.text(format!("{:.0}%", self.dsp.reverb * 100.0))
                .text_sm()
                .w(44)
                .text_align(Align::End);
        });
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text("Sound field").text_sm().muted().w(90);
            if ui.slider(&mut self.dsp.sound_field, 0.0..=2.0).changed() {
                changed = true;
            }
            ui.text(format!("{:.2}", self.dsp.sound_field))
                .text_sm()
                .w(44)
                .text_align(Align::End);
        });
        if changed {
            self.apply_dsp();
        }
    }

    /// The playback speed slider.
    pub(crate) fn playback_speed(&mut self, ui: &mut Ui<'_>) {
        ui.text("Playback speed").font_medium();
        let mut changed = false;
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            ui.text("Speed").text_sm().muted().w(90);
            if ui
                .slider(&mut self.dsp.speed, MIN_SPEED..=MAX_SPEED)
                .step(0.05)
                .changed()
            {
                changed = true;
            }
            ui.text(format!("{:.2}×", self.dsp.speed))
                .text_sm()
                .w(44)
                .text_align(Align::End);
        });
        if changed {
            self.apply_dsp();
        }
        ui.text("Speed shifts pitch, like a record player.")
            .text_sm()
            .muted();
    }

    /// The sleep timer choice.
    pub(crate) fn sleep_timer(&mut self, ui: &mut Ui<'_>) {
        ui.text("Sleep timer").font_medium();
        let mut sleep = self.sleep_minutes;
        if ui.select(&mut sleep, &SLEEP_OPTIONS).w_fill().changed() {
            self.sleep_minutes = sleep;
            self.sleep_deadline =
                sleep.map(|minutes| Instant::now() + Duration::from_secs(u64::from(minutes) * 60));
        }
        if let Some(deadline) = self.sleep_deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let minutes = remaining.as_secs().div_ceil(60);
            ui.text(format!("Pauses playback in about {minutes} min"))
                .text_sm()
                .muted();
        }
    }

    pub(crate) fn sound_sheet(&mut self, ui: &mut Ui<'_>) {
        ui.sheet("sound").title("Sound").size(420).children(|ui| {
            ui.scroll()
                .fill()
                .children(|ui| self.equalizer_controls(ui));
        });
    }
}

/// A rounded pill action in the equalizer header. Returns whether it was clicked.
fn eq_pill(ui: &mut Ui<'_>, label: &str, icon: Option<IconName>, primary: bool) -> bool {
    let theme = ui.theme();
    let (_, response) = ui
        .row()
        .px(12)
        .py(5)
        .gap(6)
        .items_center()
        .rounded_full()
        .bg(if primary { theme.accent } else { theme.surface })
        .border(1, if primary { theme.accent } else { theme.border })
        .hover(|style| style.opacity(0.9))
        .children_with_response(|ui| {
            if let Some(icon) = icon {
                ui.icon(icon).size(16).text_color(if primary {
                    theme.accent_foreground
                } else {
                    theme.muted_foreground
                });
            }
            ui.text(label).text_sm().text_color(if primary {
                theme.accent_foreground
            } else {
                theme.foreground
            });
        });
    response.clicked()
}

/// One vertical equalizer band: the gain readout, a draggable track, and the frequency.
///
/// Returns whether the gain changed this frame.
fn band_fader(ui: &mut Ui<'_>, label: &str, value: &mut f32) -> bool {
    let theme = ui.theme();
    let height = 168.0;
    let fraction = ((*value + MAX_GAIN_DB) / (MAX_GAIN_DB * 2.0)).clamp(0.0, 1.0);
    let accent = theme.accent;
    let readout = if value.abs() > 0.05 {
        accent
    } else {
        theme.muted_foreground
    };
    let mut changed = false;
    ui.column().w_fill().items_center().gap(6).children(|ui| {
        ui.text(format!("{:+.1}", value))
            .text_sm()
            .text_color(readout);
        let (_, response) = ui
            .column()
            .w(18)
            .h(height)
            .items_center()
            .justify_end()
            .children_with_response(|ui| {
                ui.column()
                    .w(6)
                    .h_fill()
                    .bg(theme.secondary)
                    .rounded_full()
                    .justify_end()
                    .items_center()
                    .children(|ui| {
                        ui.column()
                            .w(6)
                            .h((fraction * height).max(14.0))
                            .bg(accent)
                            .rounded_full()
                            .justify_start()
                            .items_center()
                            .children(|ui| {
                                ui.column()
                                    .size(14, 14)
                                    .rounded_full()
                                    .bg(theme.foreground)
                                    .border(2, accent);
                            });
                    });
            });
        if response.pressed()
            && let Some((_, pointer_y)) = ui.pointer()
        {
            let rect = response.rect();
            if rect.h > 0.0 {
                let next = -MAX_GAIN_DB
                    + ((rect.y + rect.h - pointer_y) / rect.h).clamp(0.0, 1.0) * MAX_GAIN_DB * 2.0;
                if (next - *value).abs() > 0.01 {
                    *value = next;
                    changed = true;
                }
            }
        }
        ui.text(label).text_sm().muted();
    });
    changed
}
