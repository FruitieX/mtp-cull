use super::{App, Command, Decision, Kind, egui, theme};
use crate::ai::{self, Changes, Event, Job, Policy, Strength};
use std::{path::PathBuf, sync::mpsc::TryRecvError, time::Duration};

pub(super) struct Scan {
    job: Job,
    filter: Option<Kind>,
    linked: bool,
    pub(super) edited: std::collections::HashSet<String>,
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

    pub(super) fn ai_setup_panel(&mut self, ui: &mut egui::Ui) {
        let Some(mut options) = self.ai_setup.take() else {
            return;
        };
        let photos = self.ai_photos();
        let config = &self.settings.ai;
        let ready = config.url().is_ok() && !config.model.trim().is_empty();
        let mut close = false;
        let mut start = false;
        let mut settings = false;
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong("AI culling");
            ui.label(format!("{} eligible of {} selected",photos.len(),self.reel_selection.indices.len()))
                .on_hover_text("Unreviewed targets with available JPEGs and no pairing conflicts. Wait for staging to include more photos.");
            for (policy,label,help) in [
                (Policy::Adaptive,"Adaptive","One best frame, plus up to two distinct moments per burst"),
                (Policy::Best,"Best only","At most one usable frame per burst"),
                (Policy::Few,"Best 2–3","Up to three strong frames per burst"),
                (Policy::RejectOnly,"Reject only","Leave contenders for manual selection"),
            ] {
                ui.selectable_value(&mut options.policy,policy,label).on_hover_text(help);
            }
            ui.checkbox(&mut options.one_burst,"One burst").on_hover_text("Compare all selected photos together. Otherwise group similar captures automatically.");
            ui.separator();
            for (level,label) in [(Strength::Conservative,"Conservative"),(Strength::Balanced,"Balanced"),(Strength::Strict,"Strict")]{
                ui.selectable_value(&mut options.strength,level,label);
            }
        });
        ui.horizontal_wrapped(|ui| {
            start=ui.add_enabled(ready&&!photos.is_empty(),egui::Button::new("Start scan")).clicked();
            close=ui.button("Close").clicked();
            settings=ui.button("AI settings…").clicked();
            if ready {
                let target=if self.media_filter==Some(Kind::Raw) && !self.settings.link_raw {"RAW via paired JPEG"} else if self.settings.link_raw {"JPEG + linked RAW"} else {"JPEG"};
                ui.label(format!("{target} · Send {} px previews to {} · {}",ai::EDGE,config.model,config.endpoint))
                    .on_hover_text(format!("Up to {} previews per request. Large bursts resend finalists. Provider charges may apply. Results update automatically and can be undone.",ai::BATCH));
                if config.url().unwrap().starts_with("http:"){ui.colored_label(theme::REJECT,"Unencrypted HTTP");}
            } else {ui.label("Configure a vision model and endpoint first.");}
        });
        if start {
            self.message = None;
            options.minimum = self.settings.ai_options.minimum;
            self.settings.ai_options = options;
            self.draft_settings.ai_options = options;
            self.store.save_settings(&self.settings);
            self.ai_scan = Some(Scan {
                job: Job::start(
                    self.settings.ai.clone(),
                    self.api_key.clone(),
                    options,
                    photos,
                    (self.settings.burst_window_ms, self.settings.burst_distance),
                ),
                filter: self.media_filter,
                linked: self.settings.link_raw,
                edited: Default::default(),
            });
        } else if !close {
            self.ai_setup = Some(options);
            if settings {
                self.command(Command::Settings);
                self.settings_tab = 3;
            }
        }
    }

    pub(super) fn poll_ai(&mut self, ctx: &egui::Context) {
        let Some(scan) = &mut self.ai_scan else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(150));
        // A completion must never join a slider transaction or change a pending import.
        if self.history.adjusting() || self.import_open {
            return;
        }
        let result = loop {
            match scan.job.events.try_recv() {
                Ok(Event::Phase(phase)) => scan.job.phase = phase,
                Ok(Event::Progress(done)) => scan.job.done = done,
                Ok(Event::Done(result)) => break result,
                Err(TryRecvError::Disconnected) => {
                    break Err(color_eyre::eyre::eyre!("AI worker stopped."));
                }
                Err(TryRecvError::Empty) => return,
            }
        };
        let scan = self.ai_scan.take().unwrap();
        match result {
            Err(error) => self.error = Some(format!("AI scan failed. No results applied. {error}")),
            Ok(changes) => self.apply_scan(changes, scan.filter, scan.linked, &scan.edited),
        }
    }

    pub(super) fn apply_scan(
        &mut self,
        changes: Changes,
        filter: Option<Kind>,
        linked: bool,
        edited: &std::collections::HashSet<String>,
    ) {
        let Some(session) = &mut self.session else {
            return;
        };
        let minimum = self.settings.ai_options.minimum;
        let mut marked = 0;
        let choices: Vec<_> = changes
            .into_iter()
            .filter_map(|(i, rating)| {
                let asset = session.shots.get(i)?.review_asset(filter, linked)?;
                let manual = edited.contains(&asset.id)
                    || asset.decision != Decision::Unreviewed
                    || asset.ai.as_ref().is_some_and(|c| c.manual);
                let choice = crate::review::AiChoice {
                    rating,
                    minimum,
                    manual,
                };
                let decision = if manual {
                    asset.decision
                } else {
                    choice.decision()
                };
                if !manual && decision != Decision::Unreviewed {
                    marked += 1;
                }
                Some((i, (decision, Some(choice))))
            })
            .collect();
        let count = choices.len();
        self.history.apply_batch(session, choices, filter, linked);
        self.message = Some(format!(
            "AI scan complete · {count} scored · {marked} marked · Select scored shots to adjust confidence"
        ));
        self.save();
        self.refresh_visible();
    }

    pub(super) fn ai_progress(&mut self, ui: &mut egui::Ui) {
        let Some(scan) = &self.ai_scan else { return };
        let job = &scan.job;
        let cancel = ui
            .horizontal(|ui| {
                ui.add(
                    egui::ProgressBar::new(job.done as f32 / job.total as f32)
                        .desired_width((ui.available_width() - 105.0).max(80.0))
                        .desired_height(18.0)
                        .text(format!("AI · {} / {} · {}", job.done, job.total, job.phase)),
                );
                ui.button("Cancel scan")
                    .on_hover_text("Discard this scan. A request already sent may finish.")
                    .clicked()
            })
            .inner;
        if cancel {
            self.ai_scan = None;
            self.message = Some("AI scan cancelled".into());
        }
    }

    pub(super) fn restore_ai(&mut self) {
        let Some(session) = &mut self.session else {
            return;
        };
        let filter = self.media_filter;
        let linked = self.settings.link_raw;
        let choices: Vec<_> = self
            .reel_selection
            .indices
            .iter()
            .filter_map(|&i| {
                let mut choice = session.shots[i]
                    .review_asset(filter, linked)?
                    .ai
                    .clone()
                    .filter(|c| c.manual)?;
                choice.manual = false;
                Some((i, (choice.decision(), Some(choice))))
            })
            .collect();
        if !choices.is_empty() {
            self.history.apply_batch(session, choices, filter, linked);
            self.save();
            self.refresh_visible();
        }
    }

    pub(super) fn ai_threshold(&mut self, ui: &mut egui::Ui) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let selected = &self.reel_selection.indices;
        let filter = self.media_filter;
        let linked = self.settings.link_raw;
        let mut scores = selected.iter().filter_map(|&index| {
            session.shots[index]
                .review_asset(filter, linked)?
                .ai
                .as_ref()
                .filter(|c| !c.manual)
        });
        let Some(first) = scores.next() else { return };
        let mut minimum = first.minimum;
        let mixed = scores.any(|choice| choice.minimum != minimum);
        ui.horizontal_wrapped(|ui| {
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
            for choice in selected.iter().filter_map(|&i| session.shots[i].review_asset(filter,linked)?.ai.as_ref().filter(|c|!c.manual)) {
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
            self.draft_settings.ai_options.minimum = minimum;
            self.save();
            self.refresh_visible();
        }
    }
}
