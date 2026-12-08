//! View methods for the sound screens.
//! Split out of `app.rs` so each screen stays small and reviewable.

use crate::app::*;

impl Utahime {
    pub(crate) fn sound_sheet(&mut self, ui: &mut Ui<'_>) {
        ui.sheet("sound").title("Sound").size(420).children(|ui| {
            ui.scroll().fill().children(|ui| {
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

                let mut equalizer_changed = false;
                for (index, label) in BAND_LABELS.iter().enumerate() {
                    ui.row().w_fill().items_center().gap(10).children(|ui| {
                        ui.text(*label).text_sm().muted().w(36);
                        if ui
                            .slider(&mut self.dsp.equalizer[index], -MAX_GAIN_DB..=MAX_GAIN_DB)
                            .changed()
                        {
                            equalizer_changed = true;
                        }
                        ui.text(format!("{:+.0} dB", self.dsp.equalizer[index]))
                            .text_sm()
                            .w(52)
                            .text_align(Align::End);
                    });
                }
                if equalizer_changed {
                    self.equalizer_preset = None;
                    self.apply_dsp();
                }

                ui.separator();
                ui.text("Tone and space").font_medium();
                let mut tone_changed = false;
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.text("Bass boost").text_sm().muted().w(90);
                    if ui.slider(&mut self.dsp.bass_boost, 0.0..=1.0).changed() {
                        tone_changed = true;
                    }
                    ui.text(format!("{:.0}%", self.dsp.bass_boost * 100.0))
                        .text_sm()
                        .w(44)
                        .text_align(Align::End);
                });
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.text("Reverb").text_sm().muted().w(90);
                    if ui.slider(&mut self.dsp.reverb, 0.0..=1.0).changed() {
                        tone_changed = true;
                    }
                    ui.text(format!("{:.0}%", self.dsp.reverb * 100.0))
                        .text_sm()
                        .w(44)
                        .text_align(Align::End);
                });
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.text("Sound field").text_sm().muted().w(90);
                    if ui.slider(&mut self.dsp.sound_field, 0.0..=2.0).changed() {
                        tone_changed = true;
                    }
                    ui.text(format!("{:.2}", self.dsp.sound_field))
                        .text_sm()
                        .w(44)
                        .text_align(Align::End);
                });
                if tone_changed {
                    self.apply_dsp();
                }

                ui.separator();
                ui.text("Playback speed").font_medium();
                let mut speed_changed = false;
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.text("Speed").text_sm().muted().w(90);
                    if ui
                        .slider(&mut self.dsp.speed, MIN_SPEED..=MAX_SPEED)
                        .step(0.05)
                        .changed()
                    {
                        speed_changed = true;
                    }
                    ui.text(format!("{:.2}×", self.dsp.speed))
                        .text_sm()
                        .w(44)
                        .text_align(Align::End);
                });
                if speed_changed {
                    self.apply_dsp();
                }
                ui.text("Speed shifts pitch, like a record player.")
                    .text_sm()
                    .muted();

                ui.separator();
                ui.text("Sleep timer").font_medium();
                let mut sleep = self.sleep_minutes;
                if ui.select(&mut sleep, &SLEEP_OPTIONS).w_fill().changed() {
                    self.sleep_minutes = sleep;
                    self.sleep_deadline = sleep.map(|minutes| {
                        Instant::now() + Duration::from_secs(u64::from(minutes) * 60)
                    });
                }
                if let Some(deadline) = self.sleep_deadline {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    let minutes = remaining.as_secs().div_ceil(60);
                    ui.text(format!("Pauses playback in about {minutes} min"))
                        .text_sm()
                        .muted();
                }
            });
        });
    }
}
