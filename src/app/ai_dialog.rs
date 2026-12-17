use super::{App, Command, Decision, Kind, egui, theme};
use crate::ai::{self, Changes, Event, Job, Policy, Strength};
use std::{path::PathBuf, sync::mpsc::TryRecvError, time::Duration};

pub(super) struct Scan {
    job: Option<Job>,
    pending: Vec<usize>,
    options: ai::Options,
    config: ai::Config,
    key: String,
    grouping: (i64, u32),
    started: std::time::Instant,
    completed: usize,
    wait_for: usize,
    total: usize,
    revision: Option<u64>,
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
        ui.label("Photographer preferences");
        ui.add(
            egui::TextEdit::multiline(&mut config.instructions)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text("Prefer candid expressions and sharp eyes…"),
        );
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
        self.ai_targets()
            .into_iter()
            .filter_map(|i| Some((i, self.session.as_ref()?.shots[i].preview()?.to_owned())))
            .collect()
    }
    fn ai_targets(&self) -> Vec<usize> {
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
                    || !shot.has(Kind::Jpeg)
                    || (!self.include_scored
                        && shot
                            .review_asset(self.media_filter, self.settings.link_raw)?
                            .ai
                            .is_some())
                    || shot.conflict()
                    || shot.decision(kind, self.settings.link_raw) != Decision::Unreviewed
                {
                    return None;
                }
                Some(i)
            })
            .collect()
    }

    pub(super) fn ai_setup_panel(&mut self, ui: &mut egui::Ui) {
        let Some(mut options) = self.ai_setup.take() else {
            return;
        };
        ui.checkbox(
            &mut self.include_scored,
            "Rescan previously scored unreviewed photos",
        )
        .on_hover_text("Leave off to resume. Completed groups are saved as the scan progresses.");
        let photos = self.ai_photos();
        let targets = self.ai_targets();
        let config = &self.settings.ai;
        let ready = config.url().is_ok() && !config.model.trim().is_empty();
        let mut close = false;
        let mut start = false;
        let mut settings = false;
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong("AI culling");
            ui.label(format!("{} eligible · {} ready",targets.len(),photos.len()))
                .on_hover_text("Selected unreviewed targets with JPEGs and no pairing conflicts. Camera previews join as they arrive. One burst waits for the full selection.");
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
            start=ui.add_enabled(ready&&!targets.is_empty(),egui::Button::new("Start scan")).clicked();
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
            options.reject_minimum = self.settings.ai_options.reject_minimum;
            self.settings.ai_options = options;
            self.draft_settings.ai_options = options;
            self.store.save_settings(&self.settings);
            self.ai_scan = Some(Scan {
                job: None,
                total: targets.len(),
                pending: targets,
                completed: 0,
                wait_for: ai::BATCH,
                started: std::time::Instant::now(),
                revision: None,
                options,
                config: self.settings.ai.clone(),
                key: self.api_key.clone(),
                grouping: (self.settings.burst_window_ms, self.settings.burst_distance),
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
        let Some(mut scan) = self.ai_scan.take() else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(150));
        if self.history.adjusting() || self.import_open {
            self.ai_scan = Some(scan);
            return;
        }
        if let Some(job) = &mut scan.job {
            loop {
                match job.events.try_recv() {
                    Ok(Event::Phase(phase)) => job.phase = phase,
                    Ok(Event::Progress(done)) => job.done = done,
                    Ok(Event::Scored(changes)) => {
                        scan.completed += changes.len();
                        let before = self.history.revision;
                        self.apply_scan(changes, scan.filter, scan.linked, &scan.edited);
                        if self.history.revision != before {
                            self.history.merge_scan(scan.revision);
                            scan.revision = Some(self.history.revision);
                        }
                        self.message = None;
                    }
                    Ok(Event::Done(Ok(results))) => {
                        let finished: std::collections::HashSet<_> =
                            results.iter().map(|(i, _)| *i).collect();
                        scan.pending.retain(|i| !finished.contains(i));
                        let deferred = job.total - results.len();
                        scan.wait_for = deferred + ai::BATCH.max(deferred);
                        scan.job = None;
                        break;
                    }
                    Ok(Event::Done(Err(error))) => {
                        self.error = Some(format!(
                            "AI scan stopped. {} scores saved. {error}",
                            scan.completed
                        ));
                        return;
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.error = Some("AI worker stopped. Completed scores retained.".into());
                        return;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
        }
        if scan.job.is_none() {
            let Some(session) = self.session.as_ref() else {
                return;
            };
            if scan.pending.is_empty() {
                self.message = Some(format!(
                    "AI scan complete · {} scored · Select photos to adjust confidence",
                    scan.completed
                ));
                return;
            }
            if scan
                .pending
                .iter()
                .any(|&i| self.preview_failures.contains(&session.shots[i].id))
            {
                self.error=Some("AI scan stopped at an unavailable JPEG. Retry previews, then resume on unscored photos.".into());
                return;
            }
            // Keep selection order stable while the camera prioritizes the current viewport.
            let photos: Vec<_> = scan
                .pending
                .iter()
                .map_while(|&i| Some((i, session.shots[i].preview()?.to_owned())))
                .collect();
            let more_coming = photos.len() != scan.pending.len();
            if !more_coming || (!scan.options.one_burst && photos.len() >= scan.wait_for) {
                scan.job = Some(Job::start(
                    scan.config.clone(),
                    scan.key.clone(),
                    scan.options,
                    photos,
                    ai::Grouping {
                        limits: scan.grouping,
                        more_coming,
                    },
                ));
            }
        }
        self.ai_scan = Some(scan);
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
        let options = self.settings.ai_options;
        let mut marked = 0;
        let choices: Vec<_> = changes
            .into_iter()
            .filter_map(|(i, rating)| {
                let asset = session.shots.get(i)?.review_asset(filter, linked)?;
                let manual = edited.contains(&asset.id)
                    || asset.decision != Decision::Unreviewed
                    || asset.ai.as_ref().is_some_and(|c| c.manual);
                let choice = crate::review::AiChoice {
                    minimum: options.threshold(rating.decision),
                    rating,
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

    pub(super) fn ai_diagnostics(&self) -> String {
        self.ai_scan.as_ref().map_or_else(
            || "AI idle".into(),
            |s| {
                format!(
                    "AI · {} / {} images · {:.1}s elapsed",
                    s.completed,
                    s.total,
                    s.started.elapsed().as_secs_f64()
                )
            },
        )
    }
    pub(super) fn ai_progress(&mut self, ui: &mut egui::Ui) {
        let Some(scan) = &self.ai_scan else { return };
        let phase = scan.job.as_ref().map_or_else(
            || "Waiting for camera JPEGs".to_owned(),
            |j| format!("{} · {}/{}", j.phase, j.done, j.total),
        );
        let elapsed = scan.started.elapsed().as_secs_f32();
        let eta = if scan.completed > 0 {
            format!(
                " · {:.1} photos/min · ~{:.0}s left",
                60.0 * scan.completed as f32 / elapsed,
                elapsed * (scan.total - scan.completed) as f32 / scan.completed as f32
            )
        } else {
            String::new()
        };
        let cancel = ui
            .horizontal(|ui| {
                ui.add(
                    egui::ProgressBar::new(scan.completed as f32 / scan.total as f32)
                        .desired_width((ui.available_width() - 105.0).max(80.0))
                        .desired_height(18.0)
                        .text(format!("AI · {} / {} · {phase}{eta}", scan.completed, scan.total)),
                );
                ui.button("Cancel scan")
                    .on_hover_text("Keep completed groups and stop scanning. A request already sent may finish.")
                    .clicked()
            })
            .inner;
        if cancel {
            self.ai_scan = None;
            self.message = Some("AI scan cancelled · completed scores saved".into());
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
        let mut decisions = [0; 3];
        let mut sliders = [
            (Decision::Keep, None, false),
            (Decision::Reject, None, false),
        ];
        for &index in selected {
            if let Some(choice) = session.shots[index]
                .review_asset(filter, linked)
                .and_then(|a| a.ai.as_ref())
                .filter(|a| !a.manual)
            {
                decisions[match choice.decision() {
                    Decision::Keep => 0,
                    Decision::Reject => 1,
                    Decision::Unreviewed => 2,
                }] += 1;
                for (decision, first, mixed) in &mut sliders {
                    if choice.rating.decision == *decision {
                        *mixed |= *first.get_or_insert(choice.minimum) != choice.minimum;
                    }
                }
            }
        }
        if decisions.iter().sum::<usize>() == 0 {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for (decision,minimum,mixed) in sliders {
                let Some(mut value)=minimum else {continue};
                ui.label(format!("AI {}",decision.label()));
                let response=ui.add(egui::Slider::new(&mut value,0..=100).suffix("%")).on_hover_text("Only selected AI suggestions in this category change. Undo reverses the whole drag.");
                if response.changed() {
                    let targets:Vec<_>=selected.iter().copied().filter(|&i|session.shots[i].review_asset(filter,linked).and_then(|a|a.ai.as_ref()).is_some_and(|c|c.rating.decision==decision)).collect();
                    self.history.adjust(session,targets.into_iter(),filter,linked,value);
                    let opts=&mut self.settings.ai_options;
                    opts.reject_minimum.get_or_insert(opts.minimum);
                    if decision==Decision::Keep {opts.minimum=value;} else {opts.reject_minimum=Some(value);}
                    self.draft_settings.ai_options = *opts;
                } else if mixed { ui.weak("Mixed"); }
            }
            ui.label(format!("{} Keep · {} Reject · {} Unreviewed",decisions[0],decisions[1],decisions[2]));
        });
        if self.history.adjusting() && !ui.input(|i| i.pointer.primary_down()) {
            self.history.finish();
            self.save();
            self.refresh_visible();
        }
    }
}
