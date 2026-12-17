use super::*;

impl App {
    pub(super) fn command_button(&mut self, ui: &mut egui::Ui, label: &str, command: Command) {
        let response = if let Some(icon) = theme::command_icon(command) {
            theme::icon_button(ui, label, icon)
        } else {
            ui.button(label)
        };
        if response
            .on_hover_text(self.button_text(label, command))
            .clicked()
        {
            self.command(command);
        }
    }
    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(25.0, 25.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, 7, theme::ACCENT_BG);
            painter.rect_stroke(
                rect.shrink(6.0),
                3,
                egui::Stroke::new(1.5, theme::ACCENT),
                egui::StrokeKind::Inside,
            );
            painter.circle_stroke(rect.center(), 3.0, egui::Stroke::new(1.5, theme::ACCENT));
            ui.label(egui::RichText::new("mtp-cull").size(17.0).strong());
            ui.add_space(14.0);
            self.command_button(ui, "Open folder", Command::Open);
            self.command_button(ui, "Camera", Command::Camera);
            if !self.settings.recent_sources.is_empty() {
                ui.menu_button("Recent", |ui| {
                    self.recent_sources_ui(ui, recent_sources::LIMIT, false);
                    ui.separator();
                    if ui.button("Clear recent sources").clicked() {
                        self.settings.recent_sources.clear();
                        self.draft_settings.recent_sources.clear();
                        self.store.save_settings(&self.settings);
                        ui.close();
                    }
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("More", |ui| {
                    if ui.button("Performance and cache…").clicked() {
                        self.tasks.diagnostics = true;
                        ui.close();
                    }
                    if ui.button("Review history…").clicked() {
                        self.workspace.history = true;
                        ui.close();
                    }

                    for (label, command) in [
                        ("Fullscreen", Command::Fullscreen),
                        ("Settings", Command::Settings),
                        ("Import presets", Command::Presets),
                        ("Keyboard shortcuts", Command::Help),
                        ("Command palette", Command::Palette),
                    ] {
                        if ui.button(self.button_text(label, command)).clicked() {
                            self.command(command);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui
                        .add_enabled(self.session.is_some(), egui::Button::new("Close session"))
                        .clicked()
                    {
                        self.command(Command::Close);
                        ui.close();
                    }
                });
                if ui
                    .add_enabled(
                        self.session.is_some() && !self.camera_busy && self.import.is_none(),
                        egui::Button::new(
                            egui::RichText::new("Import")
                                .color(theme::BACKGROUND)
                                .strong(),
                        )
                        .fill(theme::ACCENT)
                        .stroke(egui::Stroke::NONE),
                    )
                    .on_hover_text(
                        self.button_text(
                            "Copy kept originals to your destinations",
                            Command::Import,
                        ),
                    )
                    .clicked()
                {
                    self.command(Command::Import);
                }
            });
        });
        if self.session.is_none() {
            return;
        }
        ui.add_space(5.0);
        if self.workspace.compare.is_some() && ui.button("End burst comparison").clicked() {
            self.end_burst_comparison();
            self.refresh_visible();
        }
        let palette = theme::DecisionPalette::new(self.settings.colourblind);
        ui.add_enabled_ui(self.session.is_some(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                theme::group(ui, |ui| {
                    for (label, command, color, fill) in [
                        ("Keep", Command::Keep, palette.keep, palette.keep_bg),
                        ("Reject", Command::Reject, palette.reject, palette.reject_bg),
                    ] {
                        let binding = COMMANDS
                            .iter()
                            .find(|s| s.command == command)
                            .map(|s| {
                                self.settings
                                    .bindings
                                    .get(s.id)
                                    .map_or(s.key, String::as_str)
                            })
                            .unwrap_or_default();
                        let response = ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(format!("     {label}"))
                                        .color(color)
                                        .strong(),
                                )
                                .fill(fill)
                                .stroke(egui::Stroke::NONE)
                                .shortcut_text(binding),
                            )
                            .on_hover_text(self.button_text(label, command));
                        theme::button_icon(
                            ui,
                            &response,
                            theme::command_icon(command).unwrap(),
                            color,
                        );
                        if response.clicked() {
                            self.command(command);
                        }
                    }
                    self.command_button(ui, "Unreviewed", Command::Clear);
                    self.command_button(ui, "Undo", Command::Undo);
                });
                theme::group(ui, |ui| {
                    self.command_button(ui, "Pin A", Command::Pin);
                    if self.pinned.is_some() {
                        self.command_button(ui, "Swap", Command::Swap);
                    }
                });
                if self.pinned.is_some() {
                    theme::group(ui, |ui| {
                        for (mode, label) in [
                            (Mode::Single, "Single"),
                            (Mode::SideBySide, "Side by side"),
                            (Mode::Wipe, "Wipe"),
                        ] {
                            let response =
                                theme::tab(ui, self.canvas.mode == mode, &format!("     {label}"))
                                    .on_hover_text(
                                        self.button_text("Cycle comparison mode", Command::Compare),
                                    );
                            theme::button_icon(
                                ui,
                                &response,
                                match mode {
                                    Mode::Single => theme::Icon::Single,
                                    Mode::SideBySide => theme::Icon::Compare,
                                    Mode::Wipe => theme::Icon::Wipe,
                                },
                                theme::TEXT,
                            );
                            if response.clicked() {
                                if mode != Mode::Single && self.pinned.is_none() {
                                    self.command(Command::Pin);
                                }
                                self.canvas.mode = mode;
                            }
                        }
                    });
                }
                theme::group(ui, |ui| {
                    let label = match self.canvas.viewport.zoom {
                        Some(zoom) => format!("{:.0}%", zoom * 100.0),
                        None => "Fit".into(),
                    };
                    self.command_button(ui, &label, Command::Zoom);
                    ui.menu_button(
                        if self.canvas.peaking || self.canvas.region_tool {
                            "Focus •"
                        } else {
                            "Focus"
                        },
                        |ui| {
                            ui.set_min_width(230.0);
                            ui.strong("Focus inspection");
                            ui.checkbox(&mut self.canvas.peaking, "Sharpness overlay")
                                .on_hover_text(
                                    self.button_text("Toggle focus peaking", Command::Peaking),
                                );
                            ui.checkbox(&mut self.canvas.region_tool, "Compare a region")
                                .on_hover_text(
                                    self.button_text("Toggle comparison region", Command::Region),
                                );
                            ui.separator();
                            ui.add(
                                egui::Slider::new(&mut self.canvas.threshold, 1..=100)
                                    .text("Threshold"),
                            );
                            ui.add(
                                egui::Slider::new(&mut self.canvas.opacity, 20..=240)
                                    .text("Opacity"),
                            );
                            ui.separator();
                            self.command_button(ui, "Clear region", Command::ClearRegion);
                            ui.label(
                                egui::RichText::new("Hold the blink shortcut to alternate A / B.")
                                    .small()
                                    .color(theme::MUTED),
                            )
                            .on_hover_text(self.button_text("Hold to blink", Command::Blink));
                        },
                    );
                });
            });
        });
    }
    pub(super) fn filters(&mut self, ui: &mut egui::Ui, position: Position) {
        if position.is_side() {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                ui.spacing_mut().button_padding = egui::vec2(7.0, 5.0);
                ui.horizontal(|ui| {
                    let before = self.media_filter;
                    egui::ComboBox::from_id_salt("reel-media")
                        .width(65.0)
                        .selected_text(self.media_filter.map_or("All media", Kind::label))
                        .show_ui(ui, |ui| {
                            for (kind, label) in [
                                (Some(Kind::Jpeg), "JPEG"),
                                (Some(Kind::Raw), "RAW"),
                                (Some(Kind::Video), "Video"),
                                (None, "All media"),
                            ] {
                                ui.selectable_value(&mut self.media_filter, kind, label);
                            }
                        })
                        .response
                        .on_hover_text("Media filter");
                    if before != self.media_filter {
                        self.refresh_visible();
                    }
                    self.decision_filter_control(ui);
                    self.reel_mode_control(ui, true);
                });
                ui.horizontal_wrapped(|ui| {
                    self.reel_position_control(ui);
                    self.burst_control(ui);
                    if self.settings.reel_grid {
                        self.reel_thumbnail_control(ui);
                    }
                });
            });
        } else {
            ui.horizontal(|ui| {
                self.media_filters(ui);
                self.decision_filter_control(ui);
                self.burst_control(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.reel_layout_controls(ui, position);
                    if self.settings.reel_grid {
                        self.reel_thumbnail_control(ui);
                    }
                });
            });
        }
    }
    pub(super) fn burst_control(&mut self, ui: &mut egui::Ui) {
        self.queue_control(ui);
        let mut enabled = self.settings.group_bursts;
        if ui.checkbox(&mut enabled,"Bursts")
            .on_hover_text(self.button_text("Group similar shots locally. Right-click a grouped shot to select its visible burst.",Command::Bursts))
            .changed(){
            self.command(Command::Bursts);
            ui.ctx().request_repaint();
        }
        if enabled
            && ui
                .checkbox(&mut self.workspace.collapse, "Collapse")
                .on_hover_text("One representative per burst. Double-click to expand or collapse.")
                .changed()
        {
            self.workspace.expanded.clear();
            self.refresh_visible();
        }
    }

    pub(super) fn select_burst(&mut self, index: usize) {
        let Some(&id) = self.burst_groups.get(&index) else {
            return;
        };
        if !self.visible.contains(&index) {
            return;
        }
        if self.workspace.collapse && self.workspace.expanded.insert(id) {
            self.refresh_visible();
        }
        self.reel_selection.single(index);
        self.reel_selection.indices.extend(
            self.visible
                .iter()
                .copied()
                .filter(|i| self.burst_groups.get(i) == Some(&id)),
        );
        self.selected = index;
        self.canvas.active_a = false;
    }

    pub(super) fn media_filters(&mut self, ui: &mut egui::Ui) {
        theme::group(ui, |ui| {
            for (kind, label) in [
                (Some(Kind::Jpeg), "JPEG"),
                (Some(Kind::Raw), "RAW"),
                (Some(Kind::Video), "Video"),
                (None, "All"),
            ] {
                if theme::tab(ui, self.media_filter == kind, label).clicked() {
                    self.media_filter = kind;
                    self.refresh_visible();
                }
            }
        });
    }
    pub(super) fn decision_filter_control(&mut self, ui: &mut egui::Ui) {
        let before = self.decision_filter;
        egui::ComboBox::from_id_salt("decision-filter")
            .selected_text(match self.decision_filter {
                None => "All decisions",
                Some(Decision::Keep) => "Kept",
                Some(Decision::Reject) => "Rejected",
                Some(Decision::Unreviewed) => "Unreviewed",
            })
            .width(if self.settings.reel_position.is_side() {
                115.0
            } else {
                125.0
            })
            .show_ui(ui, |ui| {
                for (filter, label) in [
                    (None, "All decisions"),
                    (Some(Decision::Unreviewed), "Unreviewed"),
                    (Some(Decision::Keep), "Kept"),
                    (Some(Decision::Reject), "Rejected"),
                ] {
                    ui.selectable_value(&mut self.decision_filter, filter, label);
                }
            });
        if self.decision_filter != before {
            self.refresh_visible();
        }
    }
    pub(super) fn reel_layout_controls(&mut self, ui: &mut egui::Ui, position: Position) {
        self.reel_mode_control(ui, position.is_side());
        self.reel_position_control(ui);
    }
    pub(super) fn reel_mode_control(&mut self, ui: &mut egui::Ui, compact: bool) {
        let glyph = if self.settings.reel_grid {
            theme::Icon::Grid
        } else {
            theme::Icon::Row
        };
        let response = if compact {
            theme::compact_icon_button(ui, glyph, self.settings.reel_grid)
        } else {
            theme::icon_button(
                ui,
                if self.settings.reel_grid {
                    "Strip"
                } else {
                    "Grid"
                },
                if self.settings.reel_grid {
                    theme::Icon::Row
                } else {
                    theme::Icon::Grid
                },
            )
        };
        if response
            .on_hover_text(
                self.button_text("Switch between a single strip and grid", Command::ReelMode),
            )
            .clicked()
        {
            self.command(Command::ReelMode);
        }
    }
    pub(super) fn reel_position_control(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Position", |ui| {
            ui.label("Reel position");
            for next in Position::ALL {
                if ui
                    .selectable_label(self.settings.reel_position == next, next.label())
                    .clicked()
                {
                    self.set_reel_position(next);
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text(self.button_text(
            &format!("Reel position: {}", self.settings.reel_position.label()),
            Command::ReelPosition,
        ));
    }
    pub(super) fn reel_thumbnail_control(&mut self, ui: &mut egui::Ui) {
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 45.0).clamp(55.0, 150.0);
            let response = ui
                .add(
                    egui::Slider::new(
                        &mut self.settings.reel_thumbnail_size,
                        crate::reel::MIN_THUMBNAIL_WIDTH..=crate::reel::MAX_THUMBNAIL_WIDTH,
                    )
                    .show_value(false)
                    .text("Size"),
                )
                .on_hover_text(format!(
                    "Preferred thumbnail width. Grids fill the reel width.\n{}\n{}",
                    self.button_text("Smaller", Command::ReelSmaller),
                    self.button_text("Larger", Command::ReelLarger)
                ));
            #[cfg(feature = "ui-smoke")]
            {
                self.reel_size_slider = response.rect;
            }
            if response.changed() {
                self.draft_settings.reel_thumbnail_size = self.settings.reel_thumbnail_size;
            }
            if response.drag_stopped() {
                // Return mouse users to the culling shortcuts after adjusting size.
                // Tab-focused keyboard users can still edit the slider with arrows.
                response.surrender_focus();
            }
            if response.drag_stopped() || (response.changed() && !response.dragged()) {
                self.store.save_settings(&self.settings);
            }
        });
    }
    pub(super) fn reel_counts(&self, ui: &mut egui::Ui) {
        let palette = theme::DecisionPalette::new(self.settings.colourblind);
        if self.reel_selection.indices.len() > 1 {
            ui.label(
                egui::RichText::new(format!("{} selected", self.reel_selection.indices.len()))
                    .color(palette.selection),
            );
        }
        let position = self
            .visible
            .iter()
            .position(|i| *i == self.selected)
            .map_or(0, |p| p + 1);
        ui.label(
            egui::RichText::new(format!("{position} / {}", self.visible.len())).color(theme::MUTED),
        );
        if let Some(session) = &self.session {
            let kept = session
                .shots
                .iter()
                .filter(|shot| {
                    shot.decision(shot.review_kind(self.media_filter), self.settings.link_raw)
                        == Decision::Keep
                })
                .count();
            ui.label(egui::RichText::new(format!("{kept} kept")).color(palette.keep));
        }
    }
    pub(super) fn status_bar(&mut self, ui: &mut egui::Ui) {
        self.tasks(ui);
        if !self.camera_busy
            && self.import.is_none()
            && let Some(message) = &self.message
        {
            ui.add(
                egui::Label::new(egui::RichText::new(message).small().color(theme::MUTED))
                    .truncate(),
            )
            .on_hover_text(message);
        }
        if let Some(error) = self.error.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(theme::REJECT, error);
                if ui.small_button("Dismiss").clicked() {
                    self.error = None;
                }
            });
        }
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.camera_busy
                    && (self.cache.has_failures() || !self.preview_failures.is_empty())
                {
                    self.command_button(ui, "Retry previews", Command::Retry);
                }
                if self.session.is_some() {
                    self.reel_counts(ui);
                    self.review_progress(ui);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let source = self.session.as_ref().map(|session| match &session.source {
                        Source::Local { root, raw } => (
                            root.file_name()
                                .unwrap_or(root.as_os_str())
                                .to_string_lossy()
                                .into_owned(),
                            format!(
                                "{}{}",
                                root.display(),
                                raw.as_ref()
                                    .map(|p| format!(" · RAW {}", p.display()))
                                    .unwrap_or_default()
                            ),
                        ),
                        Source::Mtp { device, folders } => {
                            let name = self
                                .devices
                                .iter()
                                .find(|d| d.id == *device)
                                .map_or("Camera", |d| d.name.as_str());
                            let path = folders
                                .iter()
                                .map(|id| {
                                    self.folders.iter().find(|f| f.id == *id).map_or(
                                        "Selected folder",
                                        |f| {
                                            if f.path.is_empty() {
                                                "Device root"
                                            } else {
                                                f.path.as_str()
                                            }
                                        },
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(" + ");
                            (name.into(), format!("{name} · {path}"))
                        }
                    });
                    if self.loader.is_some() {
                        ui.spinner();
                        ui.weak("Opening photos…");
                    } else if let Some((name, detail)) = source {
                        ui.add(
                            egui::Label::new(egui::RichText::new(name).small().color(theme::MUTED))
                                .truncate(),
                        )
                        .on_hover_text(detail);
                        if !self.staging_active
                            && !self.staging_paused
                            && !self.staging_text.is_empty()
                        {
                            ui.add_space(10.0);
                            ui.label(egui::RichText::new(&self.staging_text).small().color(
                                if self.staging_active {
                                    theme::ACCENT
                                } else {
                                    theme::MUTED
                                },
                            ));
                        }
                    } else {
                        ui.weak("Ready to review");
                    }
                });
            });
        });
    }
}
