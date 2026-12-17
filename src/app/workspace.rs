use super::*;

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Queue {
    #[default]
    All,
    Uncertain,
    Close,
    Disagree,
}

#[derive(Default)]
pub(super) struct Workspace {
    pub queue: Queue,
    pub collapse: bool,
    pub expanded: HashSet<u32>,
    pub members: HashMap<u32, Vec<usize>>,
    pub compare: Option<u32>,
    pub history: bool,
    pub fullscreen: bool,
    pub reveal_until: f64,
}

impl App {
    pub(super) fn arrange_bursts(&mut self) {
        let w = &mut self.workspace;
        w.members.clear();
        let Some(session) = &self.session else { return };
        if !self.settings.group_bursts {
            return;
        }
        for &i in &self.visible {
            if let Some(&group) = self.burst_groups.get(&i) {
                w.members.entry(group).or_default().push(i);
            }
        }
        for members in w.members.values_mut() {
            members.sort_by_key(|&i| {
                let s = &session.shots[i];
                let score = s
                    .review_asset(self.media_filter, self.settings.link_raw)
                    .and_then(|a| a.ai.as_ref());
                let decision = s.decision(s.review_kind(self.media_filter), self.settings.link_raw);
                std::cmp::Reverse((
                    decision == Decision::Keep,
                    decision != Decision::Reject,
                    score.is_some_and(|c| c.rating.decision == Decision::Keep),
                    score.and_then(|c| c.rating.quality),
                ))
            });
        }
        if let Some(id) = w.compare {
            if let Some(members) = w.members.get(&id) {
                self.visible = members.clone();
                return;
            }
            self.end_burst_comparison();
            return self.arrange_bursts();
        }
        let mut seen = HashSet::new();
        let mut result = Vec::with_capacity(self.visible.len());
        for &i in &self.visible {
            if let Some(&id) = self.burst_groups.get(&i) {
                if seen.insert(id) {
                    let members = &w.members[&id];
                    if w.collapse && !w.expanded.contains(&id) {
                        result.push(members[0]);
                    } else {
                        result.extend_from_slice(members);
                    }
                }
            } else {
                result.push(i);
            }
        }
        self.visible = result;
    }

    pub(super) fn queue_matches(&self, shot: &review::Shot) -> bool {
        let Some(asset) = shot.review_asset(self.media_filter, self.settings.link_raw) else {
            return false;
        };
        let Some(choice) = &asset.ai else {
            return self.workspace.queue == Queue::All;
        };
        match self.workspace.queue {
            Queue::All => true,
            Queue::Uncertain => !choice.manual && choice.decision() == Decision::Unreviewed,
            Queue::Close => {
                choice.rating.decision != Decision::Unreviewed
                    && choice.rating.confidence.abs_diff(choice.minimum) <= 5
            }
            Queue::Disagree => choice.manual && asset.decision != choice.rating.decision,
        }
    }

    pub(super) fn queue_control(&mut self, ui: &mut egui::Ui) {
        if self.workspace.queue == Queue::All
            && !self.session.as_ref().is_some_and(|s| {
                s.shots
                    .iter()
                    .any(|shot| shot.assets.iter().any(|a| a.ai.is_some()))
            })
        {
            return;
        }
        let before = self.workspace.queue;
        let items = [
            (Queue::All, "All scores"),
            (Queue::Uncertain, "Needs review"),
            (Queue::Close, "Close calls"),
            (Queue::Disagree, "Disagreements"),
        ];
        egui::ComboBox::from_id_salt("ai-queue").selected_text(items.iter().find(|(q,_)|*q==before).unwrap().1).show_ui(ui,|ui|{
            for (queue,label) in items {ui.selectable_value(&mut self.workspace.queue,queue,label);}
        }).response.on_hover_text("AI review queue · Close calls are within 5 points of the threshold. Disagreements compare your manual choice to the model.");
        if before != self.workspace.queue {
            self.decision_filter = None;
            self.end_burst_comparison();
            self.refresh_visible();
        }
    }

    pub(super) fn end_burst_comparison(&mut self) {
        if self.workspace.compare.take().is_some() {
            self.pinned = None;
            self.canvas.active_a = false;
            self.canvas.mode = Mode::Single;
            self.canvas.peaking = false;
            self.canvas.viewport.fit();
        }
    }

    pub(super) fn show_burst(&mut self, index: usize, compare: bool) {
        let Some(&id) = self.burst_groups.get(&index) else {
            return;
        };
        if compare {
            self.workspace.compare = Some(id);
            self.pinned = Some(index);
            self.canvas.active_a = false;
            self.canvas.mode = Mode::SideBySide;
            self.canvas.viewport.zoom = Some(1.0);
            self.canvas.peaking = true;
        } else if !self.workspace.expanded.remove(&id) {
            self.workspace.expanded.insert(id);
        }
        self.refresh_visible();
        if compare && let Some(&other) = self.visible.iter().find(|&&i| i != index) {
            self.selected = other;
            self.reel_selection.single(other);
        }
    }

    pub(super) fn clear_filters(&mut self) {
        self.media_filter = None;
        self.decision_filter = None;
        self.workspace.queue = Queue::All;
        self.end_burst_comparison();
        self.refresh_visible();
    }

    pub(super) fn review_progress(&mut self, ui: &mut egui::Ui) {
        let Some(session) = &self.session else { return };
        let palette = theme::DecisionPalette::new(self.settings.colourblind);
        let mut counts = [0usize; 3];
        for s in &session.shots {
            if self.media_filter.is_some_and(|k| !s.has(k)) {
                continue;
            }
            counts[match s.decision(s.review_kind(self.media_filter), self.settings.link_raw) {
                Decision::Keep => 0,
                Decision::Unreviewed => 1,
                Decision::Reject => 2,
            }] += 1;
        }
        let total = counts.iter().sum::<usize>();
        if total == 0 {
            return;
        }
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().clamp(90., 190.), 14.),
            egui::Sense::hover(),
        );
        let mut x = rect.left();
        let mut clicked = None;
        for ((decision, color), count) in [
            (Decision::Keep, palette.keep),
            (Decision::Unreviewed, theme::MUTED),
            (Decision::Reject, palette.reject),
        ]
        .into_iter()
        .zip(counts)
        {
            if count == 0 {
                continue;
            }
            let end = x + rect.width() * count as f32 / total as f32;
            let part =
                egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(end, rect.bottom()));
            let response = ui
                .interact(
                    part,
                    ui.scope_id().with(decision.label()),
                    egui::Sense::click(),
                )
                .on_hover_text(format!(
                    "{count} {} of {total} · Click to toggle filter",
                    decision.label()
                ));
            ui.painter().rect_filled(
                part.shrink2(egui::vec2(
                    0.,
                    if response.hovered() || self.decision_filter == Some(decision) {
                        0.
                    } else {
                        3.
                    },
                )),
                2.,
                color,
            );
            if response.clicked() {
                clicked = Some(decision);
            }
            x = end;
        }
        if let Some(d) = clicked {
            self.decision_filter = (self.decision_filter != Some(d)).then_some(d);
            self.workspace.queue = Queue::All;
            self.refresh_visible();
        }
    }

    pub(super) fn history_window(&mut self, ctx: &egui::Context) {
        if !self.workspace.history {
            return;
        }
        let mut steps = 0;
        let mut redo = false;
        egui::Window::new("Review history")
            .open(&mut self.workspace.history)
            .default_width(260.)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Undo").clicked() {
                        steps = 1;
                    }
                    redo = ui.button("Redo").clicked();
                });
                ui.weak("Newest first · Click to undo through that change.");
                egui::ScrollArea::vertical()
                    .max_height(380.)
                    .show(ui, |ui| {
                        for (n, label) in self.history.entries().enumerate() {
                            if ui
                                .selectable_label(false, format!("{}   {label}", n + 1))
                                .clicked()
                            {
                                steps = n + 1;
                            }
                        }
                    });
            });
        if redo {
            self.command(Command::Redo);
        }
        if steps > 0
            && let Some(s) = &mut self.session
        {
            for _ in 0..steps {
                self.history.undo(s);
            }
            self.save();
            self.refresh_visible();
        }
    }

    pub(super) fn controls_visible(&mut self, ctx: &egui::Context) -> bool {
        let w = &mut self.workspace;
        if !w.fullscreen
            || self.session.is_none()
            || self.ai_setup.is_some()
            || self.history.adjusting()
        {
            return true;
        }
        let rect = ctx.content_rect();
        let visible = ctx.input(|i| {
            if i.pointer
                .hover_pos()
                .is_some_and(|p| !rect.shrink(10.).contains(p))
                || i.pointer.any_down()
            {
                w.reveal_until = i.time + 2.5;
            }
            w.reveal_until > i.time
        });
        if visible {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        visible
    }
}
