use super::*;

impl App {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        if self.settings_open {
            let mut open = true;
            egui::Window::new("Settings")
                .open(&mut open)
                .default_width(650.0)
                .default_height(560.0)
                .min_height(320.0)
                .max_height((ctx.content_rect().height() - 100.0).max(240.0))
                .show(ctx, |ui| {
                    theme::group(ui, |ui| {
                        for (tab, label) in [(0, "Review"), (1, "Performance"), (2, "Shortcuts"), (3, "AI culling")] {
                            if theme::tab(ui, self.settings_tab == tab, label).clicked() { self.settings_tab = tab; }
                        }
                    });
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .id_salt(("settings-content", self.settings_tab))
                        .auto_shrink([false, false])
                        .max_height((ui.available_height() - 90.0).clamp(80.0, 500.0))
                        .show(ui, |ui| {
                            match self.settings_tab {
                                3 => self.ai_settings(ui),
                                0 => {
                                    ui.label(egui::RichText::new("Decision colours").strong());
                                    ui.checkbox(&mut self.draft_settings.colourblind, "Colourblind-friendly colours");
                                    let palette = theme::DecisionPalette::new(self.draft_settings.colourblind);
                                    ui.horizontal(|ui| {
                                        for decision in [Decision::Keep, Decision::Reject, Decision::Unreviewed] {
                                            ui.colored_label(palette.color(decision), decision.label());
                                        }
                                    });
                                    ui.label(egui::RichText::new("When enabled, Keep is blue, Reject orange and Unreviewed gray. Editing selection uses white outlines. Labels and decision icons remain visible.").small().color(theme::MUTED));
                                    ui.separator();
                                    ui.checkbox(&mut self.draft_settings.link_raw, "Link JPEG selections to matching RAW files");
                                    ui.horizontal(|ui| {
                                        ui.label("Pairing pattern").on_hover_text("Regular expression applied to each file name without its extension. Files with the same match (or first capture group) and relative folder form one shot. Empty: exact names only.");
                                        ui.add(egui::TextEdit::singleline(&mut self.draft_settings.pairing_pattern).font(egui::TextStyle::Monospace).desired_width(160.0));
                                        if self.draft_settings.pairing_pattern != crate::mtp_worker::DEFAULT_PAIRING_PATTERN && ui.small_button("Default").clicked() {
                                            self.draft_settings.pairing_pattern = crate::mtp_worker::DEFAULT_PAIRING_PATTERN.into();
                                        }
                                    });
                                    let example = PairingRule::new(&self.draft_settings.pairing_pattern).map(|rule| rule.key("PXL_20261207_094048233.RAW-01.COVER").to_owned());
                                    ui.label(egui::RichText::new(match &example {
                                        Ok(key) => format!("Example: PXL_20261207_094048233.RAW-01.COVER.jpg pairs as \"{key}\". The default ignores everything after the first dot. Applies the next time a source is opened."),
                                        Err(error) => error.to_string(),
                                    }).small().color(if example.is_ok() { theme::MUTED } else { theme::REJECT }));
                                    ui.label(egui::RichText::new("Independent RAW choices return when linking is turned off.").small().color(theme::MUTED));
                                    ui.checkbox(&mut self.draft_settings.include_videos, "Include videos in import");
                                    ui.checkbox(&mut self.draft_settings.confirm_unreviewed,"Confirm before skipping unreviewed files");
                                    ui.checkbox(&mut self.draft_settings.auto_advance, "Advance after deciding candidate B");
                                    ui.add_space(8.0);
                                    ui.separator();
                                    ui.checkbox(&mut self.draft_settings.group_bursts, "Group similar captures into bursts");
                                    ui.add(egui::Slider::new(&mut self.draft_settings.burst_window_ms, 100..=10000).text("Burst interval (ms)"));
                                    ui.add(egui::Slider::new(&mut self.draft_settings.burst_distance, 0..=32).text("Similarity distance"));
                                    ui.separator();
                                    ui.label(egui::RichText::new("Film reel").strong());
                                    ui.horizontal(|ui| {
                                        ui.label("Position");
                                        egui::ComboBox::from_id_salt("reel-position-setting")
                                            .selected_text(self.draft_settings.reel_position.label())
                                            .show_ui(ui, |ui| {
                                                for position in Position::ALL {
                                                    ui.selectable_value(&mut self.draft_settings.reel_position, position, position.label());
                                                }
                                            });
                                    });
                                    ui.checkbox(&mut self.draft_settings.reel_grid, "Show a grid instead of a single strip");
                                    ui.add(egui::Slider::new(&mut self.draft_settings.reel_thumbnail_size, crate::reel::MIN_THUMBNAIL_WIDTH..=crate::reel::MAX_THUMBNAIL_WIDTH).text("Preferred thumbnail width"));
                                    ui.label(egui::RichText::new("Grids fill the reel width while keeping thumbnails near this size. Adjust Size above the reel to change it while reviewing.").small().color(theme::MUTED));
                                    ui.add(egui::Slider::new(&mut self.draft_settings.reel_scroll_speed, 0.25..=8.0).text("Reel scroll speed"));
                                    ui.label(egui::RichText::new("Drag the edge beside the viewer to resize. The single strip scrolls horizontally at the bottom and vertically at either side. Ctrl-click selects a batch; Shift-click selects a range.").small().color(theme::MUTED));
                                    if let Some(session) = &self.session {
                                        ui.label(egui::RichText::new(format!("{} assets selected for import with these settings", session.selected_ids(&self.draft_settings).len())).small().color(theme::MUTED));
                                    }
                                }
                                1 => {
                                    ui.label(egui::RichText::new("Preview memory and camera staging").strong());
                                    ui.label(egui::RichText::new("Larger caches keep more nearby images ready for inspection.").small().color(theme::MUTED));
                                    ui.add_space(8.0);
                                    ui.add(egui::Slider::new(&mut self.draft_settings.cpu_cache_mib, 256..=16384).text("CPU cache (MiB)"));
                                    ui.add(egui::Slider::new(&mut self.draft_settings.gpu_cache_mib, 128..=2048).text("GPU cache (MiB)"));
                                    ui.add(egui::Slider::new(&mut self.draft_settings.disk_cache_gib, 1..=128).text("Staging quota (GiB)"));
                                    ui.label(egui::RichText::new("Staged JPEG originals stay on disk for the next review. Older inactive caches can be evicted to make room.").small().color(theme::MUTED));
                                    ui.separator();
                                    ui.label(egui::RichText::new("Image sampling").strong());
                                    egui::ComboBox::from_id_salt("preview-sampling")
                                        .selected_text(self.draft_settings.sampling.label())
                                        .show_ui(ui, |ui| {
                                            for sampling in [crate::viewer::Sampling::Smooth, crate::viewer::Sampling::Linear, crate::viewer::Sampling::Nearest] {
                                                ui.selectable_value(&mut self.draft_settings.sampling, sampling, sampling.label());
                                            }
                                        });
                                    ui.label(egui::RichText::new("Smooth uses mipmaps to reduce moiré when zoomed out (about 33% extra image texture memory). Linear blends neighboring pixels using less memory, but can show moiré when zoomed out. Nearest neighbor shows pixels without interpolation.").small().color(theme::MUTED));
                                    ui.separator();
                                    ui.collapsing("Live diagnostics", |ui| {
                                        ui.label(format!("CPU cache {:.0} MiB · GPU cache {:.0} MiB", self.cache.bytes() as f64 / 1048576.0, self.canvas.bytes() as f64 / 1048576.0));
                                        ui.label(format!("UI {:.2} ms · mean decode {:.1} ms", self.frame_ms, self.cache.stats.decode_ms / self.cache.stats.decodes.max(1) as f64));
                                    });
                                }
                                _ => {
                                    ui.label(egui::RichText::new("Edit a binding, then save. Conflicts are highlighted below.").small().color(theme::MUTED));
                                    egui::Grid::new("shortcut-settings").num_columns(2).spacing(egui::vec2(16.0, 8.0)).striped(true).show(ui, |ui| {
                                        for spec in COMMANDS {
                                            ui.label(spec.label);
                                            let binding = self.draft_settings.bindings.entry(spec.id.into()).or_insert_with(|| spec.key.into());
                                            ui.add(egui::TextEdit::singleline(binding).desired_width(180.0));
                                            ui.end_row();
                                        }
                                    });
                                }
                            }
                        });
                    ui.separator();
                    let validation = review_commands::validate(&self.draft_settings.bindings).and_then(|()| {
                        if !self.draft_settings.ai.endpoint.trim().is_empty() {
                            self.draft_settings.ai.url().map_err(|error| error.to_string())?;
                        }
                        PairingRule::new(&self.draft_settings.pairing_pattern).map(|_| ()).map_err(|error| error.to_string())
                    });
                    if let Err(error) = &validation { ui.colored_label(theme::REJECT, error); }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(validation.is_ok(), egui::Button::new(egui::RichText::new("Save changes").color(theme::BACKGROUND).strong()).fill(theme::ACCENT)).clicked() {
                            self.api_key.clone_from(&self.draft_api_key);
                            if self.draft_settings.ai.saved_key.is_some() {
                                self.draft_settings.ai.saved_key = (!self.api_key.is_empty()).then(|| self.api_key.clone());
                            }
                            self.settings = self.draft_settings.clone();
                            self.save();
                            self.refresh_visible();
                            self.settings_open = false;
                            self.burst_groups.clear();self.workspace.compare=None;self.workspace.expanded.clear();self.refresh_visible();
                            self.bursts_dirty=true;
                        }
                        if ui.button("Cancel").clicked() { self.settings_open = false; }
                    });
                });
            if !open {
                self.settings_open = false;
            }
        }
        if self.help_open {
            let mut open = true;
            egui::Window::new("Keyboard and comparison help").open(&mut open).show(ctx,|ui|{
                ui.label("Wheel: zoom at cursor · Drag: shared pan · Alt+drag B: manual alignment");
                ui.label("Pin A, browse B; Tab selects which pane receives Keep/Reject.");
                ui.label("Ctrl-click reel thumbnails for a batch; Shift-click for a range. Ctrl+A selects visible images. Keep/Reject/Unreviewed apply to the batch, or to pinned A when A is active.");
                ui.label("Drag the reel edge to resize; Ctrl+G switches strip/grid. Ctrl+Shift+G cycles Bottom/Left/Right placement. Wheel scrolls the reel without Shift. Settings > Review sets placement and scroll speed; Performance sets sampling.");
                ui.label("Region mode: drag a crop. Focus scores are hints, not automatic decisions.");
                egui::ScrollArea::vertical().max_height(500.0).show(ui,|ui|{
                    for spec in COMMANDS{ui.horizontal(|ui|{ui.monospace(self.settings.bindings.get(spec.id).map_or(spec.key,String::as_str));ui.label(spec.label);});}
                });
            });
            self.help_open = open;
        }
        if self.palette_open {
            let mut chosen = None;
            let mut open = true;
            egui::Window::new("Commands")
                .open(&mut open)
                .show(ctx, |ui| {
                    let (submit, down, up) = ui.input(|i| {
                        (
                            i.key_pressed(egui::Key::Enter),
                            i.key_pressed(egui::Key::ArrowDown),
                            i.key_pressed(egui::Key::ArrowUp),
                        )
                    });
                    let response = ui.text_edit_singleline(&mut self.palette_query);
                    if self.palette_focus {
                        response.request_focus();
                        self.palette_focus = false;
                    }
                    if response.changed() {
                        self.palette_selection = 0;
                    }
                    let matching = COMMANDS
                        .iter()
                        .filter(|s| {
                            s.label
                                .to_lowercase()
                                .contains(&self.palette_query.to_lowercase())
                        })
                        .collect::<Vec<_>>();
                    if down {
                        self.palette_selection = self.palette_selection.saturating_add(1);
                    }
                    if up {
                        self.palette_selection = self.palette_selection.saturating_sub(1);
                    }
                    self.palette_selection =
                        self.palette_selection.min(matching.len().saturating_sub(1));
                    if submit {
                        chosen = matching.get(self.palette_selection).map(|s| s.command);
                    }
                    ui.small("Type to filter · Up/Down to choose · Enter to run · Escape to close");
                    egui::ScrollArea::vertical()
                        .max_height(420.0)
                        .show(ui, |ui| {
                            for (index, spec) in matching.iter().enumerate() {
                                if ui
                                    .selectable_label(
                                        index == self.palette_selection,
                                        format!(
                                            "{}    {}",
                                            spec.label,
                                            self.settings
                                                .bindings
                                                .get(spec.id)
                                                .map_or(spec.key, String::as_str)
                                        ),
                                    )
                                    .clicked()
                                {
                                    chosen = Some(spec.command);
                                }
                            }
                        });
                });
            self.palette_open = open;
            if let Some(command) = chosen {
                self.palette_open = false;
                self.command(command);
            }
        }
        self.camera_dialog(ctx);
        let was_open = self.import_open;
        self.import_dialog(ctx);
        if was_open && !self.import_open {
            self.check = Default::default();
        }
        self.presets_dialog(ctx);
    }
    pub(super) fn camera_dialog(&mut self, ctx: &egui::Context) {
        if !self.camera_picker {
            return;
        }
        let mut open = true;
        egui::Window::new("Camera source")
            .open(&mut open)
            .default_width(440.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Connected devices");
                    if ui
                        .add_enabled(!self.camera_busy, egui::Button::new("Refresh"))
                        .clicked()
                    {
                        self.open_camera(self.pending_camera.clone());
                    }
                });
                for device in self.devices.clone() {
                    if ui
                        .add_enabled(
                            !self.camera_busy,
                            egui::Button::new(&device.name)
                                .selected(self.device.as_ref() == Some(&device.id)),
                        )
                        .clicked()
                    {
                        self.pending_camera = self
                            .settings
                            .recent_sources
                            .iter()
                            .find(|source| {
                                source
                                    .device(&self.devices)
                                    .is_some_and(|item| item.id == device.id)
                            })
                            .cloned()
                            .map(|source| (source, false));
                        self.select_camera(device.id);
                    }
                }
                ui.separator();
                if !self.folders.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "Ctrl-click to add more folders, such as a camera app's separate RAW folder. Files pair across folders by name.",
                        )
                        .small()
                        .color(theme::MUTED),
                    );
                }
                let toggle = ui.input(|input| input.modifiers.command);
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for folder in &self.folders {
                            let label = if folder.path.is_empty() {
                                "Device root"
                            } else {
                                &folder.path
                            };
                            let selected = self.selected_folders.contains(&folder.id);
                            if ui
                                .add_enabled(
                                    !self.camera_busy,
                                    egui::Button::new(label).selected(selected),
                                )
                                .clicked()
                            {
                                if !toggle {
                                    self.selected_folders = vec![folder.id.clone()];
                                } else if selected {
                                    self.selected_folders.retain(|id| *id != folder.id);
                                } else {
                                    self.selected_folders.push(folder.id.clone());
                                }
                            }
                        }
                    });
                if self.selected_folders.len() > 1 {
                    ui.label(format!(
                        "{} folders selected · reviewed together",
                        self.selected_folders.len()
                    ));
                }
                ui.horizontal(|ui| {
                    if self.camera_busy {
                        ui.spinner();
                    }
                    if let Some(message) = &self.message {
                        ui.weak(message);
                    }
                });
                if ui
                    .add_enabled(
                        !self.camera_busy
                            && self.device.is_some()
                            && !self.selected_folders.is_empty(),
                        egui::Button::new("Start review"),
                    )
                    .clicked()
                {
                    self.start_camera_review();
                }
            });
        if !open {
            self.command(Command::Cancel);
        }
    }
}
