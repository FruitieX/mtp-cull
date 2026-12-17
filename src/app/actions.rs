use super::*;

impl App {
    pub(super) fn decide(&mut self, decision: Decision, bulk: bool) {
        if self.visible.is_empty() {
            return;
        }
        let indices = if bulk {
            self.visible.clone()
        } else if !self.canvas.active_a && !self.reel_selection.indices.is_empty() {
            self.reel_selection.indices.iter().copied().collect()
        } else {
            vec![if self.canvas.active_a {
                self.pinned.unwrap_or(self.selected)
            } else {
                self.selected
            }]
        };
        if let Some(session) = &mut self.session {
            if let Some(scan) = &mut self.ai_scan {
                for &i in &indices {
                    if let Some(a) =
                        session.shots[i].review_asset(self.media_filter, self.settings.link_raw)
                    {
                        scan.edited.insert(a.id.clone());
                    }
                }
            }
            self.history.apply(
                session,
                &indices,
                self.media_filter,
                self.settings.link_raw,
                decision,
            );
        }
        self.save();
        if self.settings.auto_advance && indices.len() == 1 && !bulk && !self.canvas.active_a {
            self.navigate(1);
        }
        self.refresh_visible();
    }
    pub(super) fn command(&mut self, command: Command) {
        match command {
            Command::Fullscreen => {
                self.workspace.fullscreen = !self.workspace.fullscreen;
                self.workspace.reveal_until = 0.;
            }
            Command::Bursts => {
                self.settings.group_bursts = !self.settings.group_bursts;
                self.draft_settings.group_bursts = self.settings.group_bursts;
                self.bursts_dirty = true;
                if !self.settings.group_bursts {
                    self.burst_groups.clear();
                    self.end_burst_comparison();
                    self.workspace.expanded.clear();
                    self.refresh_visible();
                }
                self.store.save_settings(&self.settings);
            }
            Command::NextBurst | Command::PreviousBurst => {
                let current = self.burst_groups.get(&self.selected).copied();
                let direction = if command == Command::NextBurst { 1 } else { -1 };
                while let Some(position) = self.visible.iter().position(|i| *i == self.selected) {
                    if (direction == 1 && position + 1 == self.visible.len())
                        || (direction == -1 && position == 0)
                    {
                        break;
                    }
                    self.navigate(direction);
                    if self.burst_groups.get(&self.selected).copied() != current
                        || current.is_none()
                    {
                        break;
                    }
                }
            }
            Command::FilterUnreviewed
            | Command::FilterKeep
            | Command::FilterReject
            | Command::FilterAll => {
                self.decision_filter = match command {
                    Command::FilterUnreviewed => Some(Decision::Unreviewed),
                    Command::FilterKeep => Some(Decision::Keep),
                    Command::FilterReject => Some(Decision::Reject),
                    _ => None,
                };
                self.refresh_visible();
            }
            Command::PanLeft | Command::PanRight | Command::PanUp | Command::PanDown => {
                let delta = match command {
                    Command::PanLeft => egui::vec2(-0.02, 0.0),
                    Command::PanRight => egui::vec2(0.02, 0.0),
                    Command::PanUp => egui::vec2(0.0, -0.02),
                    _ => egui::vec2(0.0, 0.02),
                };
                self.canvas.viewport.center += delta;
            }
            Command::CenterRegion => {
                self.canvas.center_region_on_load = true;
            }
            Command::RegionLeft
            | Command::RegionRight
            | Command::RegionUp
            | Command::RegionDown => {
                let delta = match command {
                    Command::RegionLeft => egui::vec2(-16.0, 0.0),
                    Command::RegionRight => egui::vec2(16.0, 0.0),
                    Command::RegionUp => egui::vec2(0.0, -16.0),
                    _ => egui::vec2(0.0, 16.0),
                };
                self.canvas.region = self.canvas.region.map(|r| r.translate(delta));
            }
            Command::RegionGrow | Command::RegionShrink => {
                self.canvas.region = self.canvas.region.map(|r| {
                    egui::Rect::from_center_size(
                        r.center(),
                        (r.size()
                            * if command == Command::RegionGrow {
                                1.2
                            } else {
                                1.0 / 1.2
                            })
                        .max(egui::vec2(4.0, 4.0)),
                    )
                });
            }
            Command::ThresholdUp => self.canvas.threshold = self.canvas.threshold.saturating_add(2),
            Command::ThresholdDown => {
                self.canvas.threshold = self.canvas.threshold.saturating_sub(2).max(1)
            }
            Command::OpacityUp => self.canvas.opacity = self.canvas.opacity.saturating_add(16),
            Command::OpacityDown => self.canvas.opacity = self.canvas.opacity.saturating_sub(16),
            Command::AlignLeft | Command::AlignRight | Command::AlignUp | Command::AlignDown => {
                let delta = match command {
                    Command::AlignLeft => egui::vec2(-8.0, 0.0),
                    Command::AlignRight => egui::vec2(8.0, 0.0),
                    Command::AlignUp => egui::vec2(0.0, -8.0),
                    _ => egui::vec2(0.0, 8.0),
                };
                self.canvas.viewport.alignment += delta;
            }
            Command::Close => {
                if self.import.is_some() || self.camera_busy || self.loader.is_some() {
                    return;
                }
                self.save();
                self.send(MtpRequest::CloseSession);
                self.ai_setup = None;
                self.ai_scan = None;
                self.playback = Default::default();
                self.session = None;
                self.loader = None;
                self.cache.clear();
                self.canvas.reset();
                self.thumbnails.clear();
                self.visible.clear();
                self.reel_selection = crate::reel::Selection::default();
                self.staging_text.clear();
                self.staging_active = false;
                self.staging_request = None;
            }
            Command::RawFolder => {
                if !self.can_open_source() {
                    return;
                }
                if let Some(Session {
                    source: Source::Local { root, raw },
                    ..
                }) = &self.session
                {
                    let root = root.clone();
                    let dialog = rfd::FileDialog::new()
                        .set_title("Companion RAW folder")
                        .set_directory(raw.as_ref().unwrap_or(&root));
                    if let Some(raw) = dialog.pick_folder() {
                        self.open_local(root, Some(raw));
                    }
                }
            }
            Command::Open => {
                if !self.can_open_source() {
                    return;
                }
                let mut dialog =
                    rfd::FileDialog::new().set_title("JPEG album or camera staging folder");
                if let Some(root) =
                    self.settings
                        .recent_sources
                        .iter()
                        .find_map(|source| match source {
                            RecentSource::Local { root, .. } => Some(root),
                            _ => None,
                        })
                {
                    dialog = dialog.set_directory(root);
                }
                if let Some(root) = dialog.pick_folder() {
                    self.open_local(root, None);
                }
            }
            Command::Camera => {
                let recent = self
                    .settings
                    .recent_sources
                    .iter()
                    .find(|source| matches!(source, RecentSource::Camera { .. }))
                    .cloned();
                self.open_camera(recent.map(|source| (source, false)));
            }
            Command::Previous => self.navigate(-1),
            Command::Next => self.navigate(1),
            Command::RowUp => self.navigate_row(-1),
            Command::RowDown => self.navigate_row(1),
            Command::NextUnreviewed => {
                if let Some(session) = &self.session
                    && let Some(index) = self
                        .visible
                        .iter()
                        .copied()
                        .cycle()
                        .skip_while(|i| *i != self.selected)
                        .skip(1)
                        .take(self.visible.len())
                        .find(|i| {
                            session.shots[*i].decision(
                                session.shots[*i].review_kind(self.media_filter),
                                self.settings.link_raw,
                            ) == Decision::Unreviewed
                        })
                {
                    self.selected = index;
                    self.reel_selection.single(index);
                    self.reel_follow = true;
                }
            }
            Command::Reject => self.decide(Decision::Reject, false),
            Command::Keep => self.decide(Decision::Keep, false),
            Command::Clear => self.decide(Decision::Unreviewed, false),
            Command::ToggleKeep => {
                let index = if self.canvas.active_a {
                    self.pinned.unwrap_or(self.selected)
                } else {
                    self.selected
                };
                let keep = self
                    .session
                    .as_ref()
                    .and_then(|s| s.shots.get(index))
                    .is_some_and(|s| {
                        s.decision(s.review_kind(self.media_filter), self.settings.link_raw)
                            == Decision::Keep
                    });
                self.decide(
                    if keep {
                        Decision::Unreviewed
                    } else {
                        Decision::Keep
                    },
                    false,
                );
            }
            Command::Zoom => {
                if self.canvas.viewport.zoom.is_some() {
                    self.canvas.viewport.fit();
                } else {
                    self.canvas.viewport.zoom = Some(1.0);
                }
            }
            Command::Pin => {
                self.pinned = Some(self.selected);
                self.navigate(1);
                if self.canvas.mode == Mode::Single {
                    self.canvas.mode = Mode::SideBySide;
                }
            }
            Command::Compare => {
                if self.pinned.is_none() {
                    self.pinned = Some(self.selected);
                    self.navigate(1);
                }
                self.canvas.mode = self.canvas.mode.next();
            }
            Command::Blink => {}
            Command::Swap => {
                let source = self
                    .session
                    .as_ref()
                    .and_then(|s| s.shots.get(self.selected))
                    .and_then(|s| s.display_preview())
                    .and_then(|p| self.cache.source_size(p));
                if let Some(source) = source {
                    let alignment = self.canvas.viewport.alignment;
                    self.canvas.region = self.canvas.region.map(|r| r.translate(alignment));
                    self.canvas
                        .viewport
                        .swap(egui::vec2(source[0] as f32, source[1] as f32));
                }
                if let Some(a) = self.pinned.replace(self.selected) {
                    self.selected = a;
                    self.reel_selection.single(a);
                    self.reel_follow = true;
                    self.canvas.active_a = !self.canvas.active_a;
                }
            }
            Command::ActivePane => {
                if self.pinned.is_some() {
                    self.canvas.active_a = !self.canvas.active_a;
                }
            }
            Command::Peaking => self.canvas.peaking = !self.canvas.peaking,
            Command::Region => self.canvas.region_tool = !self.canvas.region_tool,
            Command::ClearRegion => {
                self.canvas.region = None;
                self.canvas.region_tool = false;
                self.canvas.center_region_on_load = false;
            }
            Command::DividerLeft => self.canvas.divider = (self.canvas.divider - 0.05).max(0.0),
            Command::DividerRight => self.canvas.divider = (self.canvas.divider + 0.05).min(1.0),
            Command::DividerCenter => self.canvas.divider = 0.5,
            Command::ResetAlignment => self.canvas.viewport.alignment = egui::Vec2::ZERO,
            Command::Undo | Command::Redo => {
                if let Some(session) = &mut self.session {
                    if command == Command::Undo {
                        self.history.undo(session);
                    } else {
                        self.history.redo(session);
                    }
                }
                self.save();
                self.refresh_visible();
            }
            Command::Jpeg => {
                self.media_filter = Some(Kind::Jpeg);
                self.refresh_visible();
            }
            Command::Raw => {
                self.media_filter = Some(Kind::Raw);
                self.refresh_visible();
            }
            Command::Video => {
                self.media_filter = Some(Kind::Video);
                self.refresh_visible();
            }
            Command::All => {
                self.media_filter = None;
                self.refresh_visible();
            }
            Command::BulkKeep => self.decide(Decision::Keep, true),
            Command::BulkReject => self.decide(Decision::Reject, true),
            Command::SelectAll => {
                self.reel_selection.indices = self.visible.iter().copied().collect();
                self.canvas.active_a = false;
            }
            Command::DeselectAll => self.reel_selection = crate::reel::Selection::default(),
            Command::ToggleReelSelection => {
                if self.visible.contains(&self.selected) {
                    self.reel_selection
                        .click(self.selected, &self.visible, true, false);
                    self.canvas.active_a = false;
                }
            }
            Command::ReelMode => {
                self.settings.reel_grid = !self.settings.reel_grid;
                self.draft_settings.reel_grid = self.settings.reel_grid;
                self.reel_follow = true;
                self.store.save_settings(&self.settings);
            }
            Command::ReelPosition => self.set_reel_position(self.settings.reel_position.next()),
            Command::ReelSmaller => self.resize_reel_thumbnails(-20.0),
            Command::ReelLarger => self.resize_reel_thumbnails(20.0),
            Command::Import => {
                if self.import.is_none() && !self.camera_busy && self.loader.is_none() {
                    self.check = Default::default();
                    self.import_open = true;
                }
            }
            Command::Settings => {
                self.draft_api_key.clone_from(&self.api_key);
                self.draft_settings = self.settings.clone();
                self.settings_open = true;
            }
            Command::Help => self.help_open = !self.help_open,
            Command::Palette => {
                self.palette_open = !self.palette_open;
                self.palette_query.clear();
                self.palette_selection = 0;
                self.palette_focus = true;
            }
            Command::Retry => {
                self.cache.retry();
                self.mtp_pending.clear();
                self.preview_failures.clear();
                self.error = None;
                self.send(MtpRequest::Retry);
                self.staging_paused = false;
                self.staging_request = None;
            }
            Command::Pause => {
                self.staging_paused = !self.staging_paused;
                self.staging_request = None;
            }
            Command::Presets => {
                self.presets_open = true;
                if self.presets.is_empty() && self.preset_error.is_none() {
                    self.preset_edit = Some((None, ImportPreset::default()));
                }
            }
            Command::Cancel => {
                if let Some(run) = &mut self.quick_import {
                    if run.running() {
                        run.stop(quick_import::Outcome::Cancelled);
                        self.send(MtpRequest::CloseSession);
                        self.camera_busy = false;
                    } else if !self.presets_open {
                        // Escape on the summary returns to the home screen.
                        self.quick_import = None;
                    }
                }
                let modal = self.settings_open
                    || self.presets_open
                    || self.import_open
                    || self.help_open
                    || self.palette_open
                    || self.camera_picker;
                if !modal || self.camera_busy || self.import.is_some() {
                    if let Some(import) = &self.import {
                        import.cancel.store(true, Ordering::Relaxed);
                    }
                    self.staging_paused = self
                        .session
                        .as_ref()
                        .is_some_and(|s| matches!(s.source, Source::Mtp { .. }));
                    if self.camera_picker && self.camera_busy {
                        self.send(MtpRequest::CloseSession);
                        self.camera_busy = false;
                    } else {
                        self.send(MtpRequest::Cancel);
                    }
                }
                self.settings_open = false;
                self.presets_open = false;
                self.preset_edit = None;
                self.import_open = false;
                self.help_open = false;
                self.palette_open = false;
                self.camera_picker = false;
                self.pending_camera = None;
            }
        }
    }
}
