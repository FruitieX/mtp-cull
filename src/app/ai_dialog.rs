use super::{App, Command, Decision, Kind, egui, theme};
use crate::ai::{self, Changes, Event, Job, Options, Policy, Strength};
use std::{path::PathBuf, sync::mpsc::TryRecvError, time::Duration};

enum Stage {
    Setup,
    Running(Job),
    Review(Review),
    Failed(String),
}
pub(super) struct Dialog {
    options: Options,
    stage: Stage,
}
impl Dialog {
    pub(super) fn new(options: Options) -> Self {
        Self {
            options,
            stage: Stage::Setup,
        }
    }
    fn poll(&mut self) {
        if let Stage::Running(job) = &mut self.stage {
            self.stage = loop {
                match job.events.try_recv() {
                    Ok(Event::Phase(phase)) => job.phase = phase,
                    Ok(Event::Progress(done)) => job.done = done,
                    Ok(Event::Done(Ok(changes))) => {
                        break Stage::Review(Review::new(changes, self.options.minimum));
                    }
                    Ok(Event::Done(Err(error))) => break Stage::Failed(error.to_string()),
                    Err(TryRecvError::Disconnected) => {
                        break Stage::Failed("AI worker stopped.".into());
                    }
                    Err(TryRecvError::Empty) => return,
                }
            };
        }
    }
}

struct Review {
    changes: Changes,
    minimum: u8,
    excluded: std::collections::HashSet<usize>,
}

impl Review {
    fn new(changes: Changes, minimum: u8) -> Self {
        Self {
            changes,
            minimum,
            excluded: Default::default(),
        }
    }

    fn visible(&self) -> impl Iterator<Item = (usize, ai::Rating)> + '_ {
        self.changes
            .iter()
            .copied()
            .filter(|(_, r)| r.confidence >= self.minimum)
    }

    fn accepted(&self) -> Vec<(usize, Decision)> {
        self.visible()
            .filter(|(index, _)| !self.excluded.contains(index))
            .map(|(index, r)| (index, r.decision))
            .collect()
    }
}

impl App {
    pub(super) fn ai_settings(&mut self, ui: &mut egui::Ui) {
        let config = &mut self.draft_settings.ai;
        ui.strong("OpenAI-compatible Chat Completions");
        ui.label("API base URL");
        if ui
            .add(
                egui::TextEdit::singleline(&mut config.endpoint)
                    .desired_width(f32::INFINITY)
                    .hint_text("https://example.com/v1"),
            )
            .changed()
        {
            self.draft_api_key.clear();
            config.saved_key = None;
        }
        if !config.endpoint.is_empty()
            && let Err(error) = config.url()
        {
            ui.colored_label(theme::REJECT, error.to_string());
        }
        ui.label("Vision model ID");
        ui.text_edit_singleline(&mut config.model);
        ui.label("API key (optional)");
        ui.add(egui::TextEdit::singleline(&mut self.draft_api_key).password(true));
        let mut remember = config.saved_key.is_some();
        if ui
            .checkbox(
                &mut remember,
                "Remember API key on this device (plain text)",
            )
            .changed()
        {
            config.saved_key = remember.then(String::new);
        }
        if remember {
            ui.label("Anyone who can read the settings database or its backups can read this key.");
        }
        ui.label("Changing the URL clears the key. Use a trusted endpoint that accepts multiple JPEG images and returns JSON. Only starting a pass sends photos.");
    }

    pub(super) fn ai_photos(&self) -> Vec<(usize, PathBuf)> {
        let Some(session) = &self.session else {
            return vec![];
        };
        self.visible
            .iter()
            .copied()
            .filter(|i| self.reel_selection.indices.contains(i))
            .filter_map(|i| {
                let shot = &session.shots[i];
                let kind = shot.review_kind(self.media_filter);
                if !matches!(kind, Kind::Jpeg | Kind::Raw)
                    || shot.conflict()
                    || shot.decision(kind, self.settings.link_raw) != Decision::Unreviewed
                {
                    return None;
                }
                Some((i, shot.preview()?.to_owned()))
            })
            .collect()
    }

    fn ai_setup(&mut self, ui: &mut egui::Ui, dialog: &mut Dialog) -> bool {
        ui.label(format!(
            "{} selected · Ctrl+A selects all visible shots in the reel",
            self.reel_selection.indices.len()
        ));
        let photos = self.ai_photos();
        let target = if self.media_filter == Some(Kind::Raw) && !self.settings.link_raw {
            "RAW via paired JPEG"
        } else if self.settings.link_raw {
            "JPEG + linked RAW"
        } else {
            "JPEG"
        };
        ui.strong(format!("{} eligible · {target}", photos.len()));
        ui.label("Only unreviewed shots with an available JPEG and no pairing conflicts. Wait for camera staging to include more photos.");
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for (policy, label) in [
                (Policy::Adaptive, "Adaptive"),
                (Policy::Best, "Best only"),
                (Policy::Few, "Best 2–3"),
                (Policy::RejectOnly, "Reject only"),
            ] {
                ui.selectable_value(&mut dialog.options.policy, policy, label);
            }
        });
        ui.label(match dialog.options.policy {
            Policy::Adaptive => "Pick one per burst, plus up to two distinct moments.",
            Policy::Best => "Pick at most one usable frame per burst.",
            Policy::Few => "Pick up to three strong frames per burst.",
            Policy::RejectOnly => "Leave the strongest candidates for manual selection.",
        });
        ui.checkbox(
            &mut dialog.options.one_burst,
            "Treat selection as one burst",
        );
        if !dialog.options.one_burst {
            ui.label("Auto groups similar captures using Review settings. Without capture times, only very similar neighbors are grouped.");
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut dialog.options.strength,
                Strength::Conservative,
                "Conservative",
            );
            ui.selectable_value(&mut dialog.options.strength, Strength::Balanced, "Balanced");
            ui.selectable_value(&mut dialog.options.strength, Strength::Strict, "Strict");
        });
        ui.label(match dialog.options.strength {
            Strength::Conservative => "Reject only obvious technical failures.",
            Strength::Balanced => "Also reject clear misses and weaker near-duplicates.",
            Strength::Strict => "Also reject weak compositions and redundant takes.",
        });
        ui.separator();
        ui.add(
            egui::Slider::new(&mut dialog.options.minimum, 0..=100)
                .suffix("%")
                .text("Minimum confidence"),
        );
        let config = &self.settings.ai;
        let ready = config.url().is_ok() && !config.model.trim().is_empty();
        if ready {
            ui.label(format!("{} · {}", config.model, config.endpoint));
            ui.label(format!(
                "Send {} resized JPEGs ({} px long edge) in groups of up to {}. Large bursts resend finalists for comparison. Provider charges may apply.",
                photos.len(), ai::EDGE, ai::BATCH
            ));
            if config.url().unwrap().starts_with("http:") {
                ui.colored_label(theme::REJECT, "HTTP sends images and any key unencrypted.");
            }
        } else {
            ui.label("Configure a vision model and endpoint before starting.");
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    ready && !photos.is_empty(),
                    egui::Button::new("Start AI pass"),
                )
                .clicked()
            {
                self.settings.ai_options = dialog.options;
                self.store.save_settings(&self.settings);
                dialog.stage = Stage::Running(Job::start(
                    self.settings.ai.clone(),
                    self.api_key.clone(),
                    dialog.options,
                    photos,
                    (self.settings.burst_window_ms, self.settings.burst_distance),
                ));
            }
            ui.button("AI settings…").clicked()
        })
        .inner
    }

    fn ai_review(&mut self, ui: &mut egui::Ui, review: &mut Review) -> bool {
        if review.changes.is_empty() {
            ui.label("The model left all photos unreviewed.");
            return false;
        }
        ui.add(
            egui::Slider::new(&mut review.minimum, 0..=100)
                .text("Minimum confidence")
                .suffix("%"),
        );
        ui.label("Model estimates only. Lower scores stay unreviewed.");
        let matches: Vec<_> = review.visible().collect();
        let rejects = matches
            .iter()
            .filter(|(_, r)| r.decision == Decision::Reject)
            .count();
        ui.strong(format!(
            "{rejects} Reject · {} Keep · {} below threshold",
            matches.len() - rejects,
            review.changes.len() - matches.len()
        ));
        ui.label("Uncheck to exclude a suggestion. After applying, adjust confidence on selected shots in the toolbar.");
        let session = self.session.as_mut().unwrap();
        let palette = theme::DecisionPalette::new(self.settings.colourblind);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height(ui.ctx().content_rect().height() * 0.45)
            .show_rows(ui, 84.0, matches.len(), |ui, rows| {
                for &(index, rating) in &matches[rows] {
                    let decision = rating.decision;
                    let shot = &session.shots[index];
                    ui.horizontal(|ui| {
                        ui.set_height(84.0);
                        let mut include = !review.excluded.contains(&index);
                        if ui.checkbox(&mut include, decision.label()).changed() {
                            if include {
                                review.excluded.remove(&index);
                            } else {
                                review.excluded.insert(index);
                            }
                        }
                        ui.label(format!("{}%", rating.confidence));
                        if let Some(path) = shot.preview() {
                            let key = super::Key::fit(path.to_owned(), 256);
                            self.demands.push((key.clone(), 2));
                            self.thumbnail_tick += 1;
                            self.thumbnail_ticks
                                .insert(key.clone(), self.thumbnail_tick);
                            if !self.thumbnails.contains_key(&key)
                                && let Some(pic) = self.cache.get(&key)
                            {
                                self.thumbnails.insert(
                                    key.clone(),
                                    ui.ctx().load_texture(
                                        "AI review",
                                        pic.image.clone(),
                                        egui::TextureOptions::LINEAR,
                                    ),
                                );
                            }
                            if let Some(texture) = self.thumbnails.get(&key) {
                                ui.add(egui::Image::new(texture).max_size(egui::vec2(128.0, 80.0)));
                            }
                        }
                        ui.colored_label(palette.color(decision), &shot.name);
                    });
                }
            });
        let accepted = review.accepted();
        let count = accepted.len();
        if ui
            .add_enabled(
                review.changes.len() > review.excluded.len(),
                egui::Button::new(if count == 0 {
                    "Use scores in reel".into()
                } else {
                    format!("Apply {count} suggestions")
                }),
            )
            .clicked()
        {
            let choices = review
                .changes
                .iter()
                .filter(|(index, _)| !review.excluded.contains(index))
                .map(|&(index, rating)| {
                    let choice = crate::review::AiChoice {
                        rating,
                        minimum: review.minimum,
                    };
                    (index, (choice.decision(), Some(choice)))
                });
            self.history
                .apply_batch(session, choices, self.media_filter, self.settings.link_raw);
            self.settings.ai_options.minimum = review.minimum;
            self.save();
            self.refresh_visible();
            return true;
        }
        false
    }

    pub(super) fn ai_threshold(&mut self, ui: &mut egui::Ui) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let selected = &self.reel_selection.indices;
        let filter = self.media_filter;
        let linked = self.settings.link_raw;
        let mut scores = selected
            .iter()
            .filter_map(|&index| session.shots[index].review_asset(filter, linked)?.ai);
        let Some(first) = scores.next() else { return };
        let mut minimum = first.minimum;
        let mixed = scores.any(|choice| choice.minimum != minimum);
        ui.horizontal_wrapped(|ui|{
            ui.label("AI confidence");
            let response=ui.add(egui::Slider::new(&mut minimum,0..=100).suffix("%"))
                .on_hover_text("Adjust selected AI decisions only. Lower scores return to Unreviewed. Undo reverses the whole drag.");
            if response.changed() {
                self.history.adjust(session,selected.iter().copied(),filter,linked,minimum);
            } else if mixed {
                ui.label("Mixed thresholds");
            }
            let mut keep=0;
            let mut reject=0;
            let mut total=0;
            for choice in selected.iter().filter_map(|&i| session.shots[i].review_asset(filter,linked)?.ai) {
                total+=1;
                match choice.decision() {
                    Decision::Keep=>keep+=1,
                    Decision::Reject=>reject+=1,
                    Decision::Unreviewed=>{}
                }
            }
            ui.label(format!("{total} scored in selection · {keep} Keep · {reject} Reject · {} Unreviewed",total-keep-reject));
        });
        // Keep the filtered reel stable until release, even as its badges change.
        if self.history.adjusting() && !ui.input(|i| i.pointer.primary_down()) {
            self.history.finish();
            self.settings.ai_options.minimum = minimum;
            self.save();
            self.refresh_visible();
        }
    }

    pub(super) fn ai_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.ai.take() else {
            return;
        };
        dialog.poll();
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("ai-cull")).show(ctx, |ui| {
            ui.set_width(440.0_f32.min(ctx.content_rect().width() - 48.0));
            ui.heading("AI culling");
            match &mut dialog.stage {
                Stage::Setup => {
                    if egui::ScrollArea::vertical()
                        .max_height((ctx.content_rect().height() - 110.0).max(120.0))
                        .show(ui, |ui| self.ai_setup(ui, &mut dialog))
                        .inner
                    {
                        self.command(Command::Settings);
                        self.settings_tab = 3;
                        close = true;
                    }
                }
                Stage::Running(job) => {
                    ui.label(&job.phase);
                    ui.label(format!("Completed {} of {} photos", job.done, job.total));
                    ui.add(egui::ProgressBar::new(job.done as f32 / job.total as f32));
                    ui.label("Cancel discards all suggestions. A request already sent may finish.");
                    ctx.request_repaint_after(Duration::from_millis(150));
                }
                Stage::Failed(message) => {
                    ui.colored_label(theme::REJECT, message.as_str());
                    ui.label("No decisions changed.");
                    if ui.button("Back to setup").clicked() {
                        dialog.stage = Stage::Setup;
                    }
                }
                Stage::Review(review) => close = self.ai_review(ui, review),
            }
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
        if !close && (!matches!(dialog.stage, Stage::Setup) || !response.should_close()) {
            self.ai = Some(dialog);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn threshold_is_inclusive_and_preserves_manual_exclusions() {
        let mut review = Review::new(
            vec![
                (
                    2,
                    ai::Rating {
                        decision: Decision::Keep,
                        confidence: 79,
                    },
                ),
                (
                    4,
                    ai::Rating {
                        decision: Decision::Reject,
                        confidence: 80,
                    },
                ),
                (
                    7,
                    ai::Rating {
                        decision: Decision::Keep,
                        confidence: 95,
                    },
                ),
            ],
            80,
        );
        assert_eq!(
            review.accepted(),
            [(4, Decision::Reject), (7, Decision::Keep)]
        );
        review.excluded.insert(4);
        review.minimum = 96;
        assert!(review.accepted().is_empty());
        review.minimum = 0;
        assert_eq!(review.visible().count(), 3);
        assert_eq!(
            review.accepted(),
            [(2, Decision::Keep), (7, Decision::Keep)]
        );
    }
}
