use super::*;

impl App {
    pub(super) fn home_presets(&mut self, ui: &mut egui::Ui) {
        ui.add_space(20.0);
        ui.label(
            egui::RichText::new("Import without reviewing")
                .small()
                .color(theme::MUTED),
        );
        ui.add_space(8.0);
        if self.presets.is_empty() {
            if ui.button("Add import preset").clicked() {
                self.command(Command::Presets);
            }
        } else {
            let mut chosen = None;
            ui.allocate_ui_with_layout(
                egui::vec2(
                    ui.available_width().min(440.0),
                    (self.presets.len() as f32 * 42.0).min(170.0),
                ),
                egui::Layout::top_down(egui::Align::Center),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("home-presets")
                        .max_height(170.0)
                        .show(ui, |ui| {
                            for preset in &self.presets {
                                if ui
                                    .add_enabled(
                                        self.can_run_preset(),
                                        egui::Button::new(format!("Import · {}", preset.name))
                                            .min_size(egui::vec2(ui.available_width(), 30.0))
                                            .truncate(),
                                    )
                                    .on_hover_text(preset.detail())
                                    .clicked()
                                {
                                    chosen = Some(preset.clone());
                                }
                                ui.add_space(4.0);
                            }
                        });
                },
            );
            if let Some(preset) = chosen {
                self.start_preset(&preset);
            }
            ui.add_space(6.0);
            if ui.small_button("Manage import presets").clicked() {
                self.command(Command::Presets);
            }
        }
        if let Some(error) = &self.preset_error {
            ui.colored_label(theme::REJECT, "Could not load import presets")
                .on_hover_text(error);
        }
    }

    /// Full-window progress and summary for a preset import.
    pub(super) fn preset_import_view(&mut self, ui: &mut egui::Ui) {
        use crate::quick_import::{Outcome, Phase, format_remaining};
        let Some(run) = &self.quick_import else {
            return;
        };
        if run.running() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        let bytes = |value: u64| size::Size::from_bytes(value).to_string();
        let width = ui.available_width().min(560.0);
        let mut done = false;
        let mut cancel = false;
        let mut again = None;
        ui.add_space(((ui.available_height() - 420.0) * 0.4).max(16.0));
        ui.vertical_centered(|ui| {
            ui.set_max_width(width);
            let (title, colour) = match &run.outcome {
                None => (format!("Importing · {}", run.name), theme::TEXT),
                Some(Outcome::Finished(result)) if result.errors.is_empty() => {
                    ("Import complete".to_owned(), theme::ACCENT)
                }
                Some(Outcome::Finished(_)) => {
                    ("Import finished with errors".to_owned(), theme::REJECT)
                }
                Some(Outcome::Cancelled) => ("Import cancelled".to_owned(), theme::TEXT),
                Some(Outcome::Failed(_)) => ("Import failed".to_owned(), theme::REJECT),
            };
            ui.heading(egui::RichText::new(title).color(colour));
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!(
                    "{} · {}",
                    run.device,
                    if run.sources.is_empty() {
                        "Device root".to_owned()
                    } else {
                        run.sources.join(" + ")
                    }
                ))
                .color(theme::MUTED),
            );
            ui.add_space(18.0);

            // Step indicator: find the device, list files, copy.
            let reached = match run.phase {
                Phase::Devices => 0,
                Phase::Files => 1,
                Phase::Copying => 2,
                Phase::Finished => 3,
            };
            let failed_at = (!matches!(run.outcome, None | Some(Outcome::Finished(_))))
                .then_some(reached.min(2));
            let steps = ["Find device", "List files", "Copy"];
            let step_width = width / steps.len() as f32;
            ui.allocate_ui_with_layout(
                egui::vec2(width, 20.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (index, step) in steps.iter().enumerate() {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(step_width, 20.0),
                            egui::Sense::hover(),
                        );
                        let painter = ui.painter();
                        let galley = painter.layout_no_wrap(
                            (*step).into(),
                            egui::TextStyle::Body.resolve(ui.style()),
                            theme::TEXT,
                        );
                        let start = rect.center().x - (galley.size().x + 22.0) * 0.5;
                        let dot = egui::pos2(start + 8.0, rect.center().y);
                        let colour = if failed_at == Some(index) {
                            painter.circle_filled(dot, 8.0, theme::REJECT);
                            theme::icon(painter, dot, theme::Icon::Reject, theme::BACKGROUND);
                            theme::REJECT
                        } else if index < reached {
                            painter.circle_filled(dot, 8.0, theme::ACCENT);
                            theme::icon(painter, dot, theme::Icon::Keep, theme::BACKGROUND);
                            theme::ACCENT
                        } else if index == reached {
                            painter.circle_stroke(dot, 7.0, egui::Stroke::new(1.5, theme::TEXT));
                            painter.circle_filled(dot, 3.0, theme::TEXT);
                            theme::TEXT
                        } else {
                            painter.circle_stroke(dot, 7.0, egui::Stroke::new(1.0, theme::MUTED));
                            theme::MUTED
                        };
                        painter.galley(
                            egui::pos2(start + 22.0, rect.center().y - galley.size().y * 0.5),
                            galley,
                            colour,
                        );
                    }
                },
            );
            ui.add_space(12.0);

            let fraction = run.fraction();
            let mut bar = egui::ProgressBar::new(fraction)
                .desired_width(width)
                .desired_height(22.0);
            bar = match run.phase {
                Phase::Devices | Phase::Files if run.running() => bar.animate(true).text(
                    if run.phase == Phase::Devices {
                        "Looking for the device…".to_owned()
                    } else {
                        format!("Listing files… {} found", run.found)
                    },
                ),
                _ => bar.text(format!("{:.0}%", fraction * 100.0)),
            };
            ui.scope(|ui| {
                // The default track colour matches this page's background.
                ui.visuals_mut().extreme_bg_color = theme::SURFACE;
                ui.add(bar);
            });
            ui.add_space(12.0);

            let (files_done, current) = run.position();
            let total_files = run.total_files();
            let mut rows: Vec<(&str, String)> = Vec::new();
            if matches!(run.phase, Phase::Copying | Phase::Finished) && total_files > 0 {
                rows.push((
                    "Files",
                    format!("{} of {total_files}", files_done.min(total_files)),
                ));
                rows.push((
                    "Data",
                    format!("{} of {}", bytes(run.done_bytes), bytes(run.total_bytes)),
                ));
            }
            if let Some(speed) = run.speed() {
                rows.push((
                    if run.running() { "Speed" } else { "Average speed" },
                    format!("{}/s", bytes(speed as u64)),
                ));
            }
            if run.phase == Phase::Copying {
                rows.push((
                    "Time remaining",
                    run.remaining()
                        .map(format_remaining)
                        .unwrap_or_else(|| "Estimating…".into()),
                ));
            }
            rows.push(("Elapsed", format_remaining(run.elapsed())));
            if let Some(Outcome::Finished(result)) = &run.outcome {
                rows.push(("Copied", result.copied_files.to_string()));
                rows.push(("Already present", result.skipped_files.to_string()));
                if !result.errors.is_empty() {
                    rows.push(("Failed", result.errors.len().to_string()));
                }
            }
            egui::Grid::new("preset-import-stats")
                .num_columns(2)
                .spacing(egui::vec2(24.0, 6.0))
                .show(ui, |ui| {
                    for (label, value) in rows {
                        ui.label(egui::RichText::new(label).color(theme::MUTED));
                        ui.label(value);
                        ui.end_row();
                    }
                });
            if run.running()
                && run.phase == Phase::Copying
                && let Some(item) = current
            {
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("Copying {}", item.source_path))
                            .small()
                            .color(theme::MUTED),
                    )
                    .truncate(),
                )
                .on_hover_text(item.destination.display().to_string());
            }

            let errors: Vec<String> = match &run.outcome {
                Some(Outcome::Failed(message)) => vec![message.clone()],
                Some(Outcome::Finished(result)) => result
                    .errors
                    .iter()
                    .map(|error| format!("{}: {}", error.source_path, error.message))
                    .collect(),
                _ => Vec::new(),
            };
            if !errors.is_empty() {
                ui.add_space(10.0);
                egui::ScrollArea::vertical()
                    .id_salt("preset-import-errors")
                    .max_height(120.0)
                    .show(ui, |ui| {
                        for error in &errors {
                            ui.colored_label(theme::REJECT, error);
                        }
                    });
            }

            ui.add_space(14.0);
            egui::Frame::new()
                .fill(theme::SURFACE)
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(width - 24.0);
                    egui::Grid::new("preset-import-destinations")
                        .num_columns(2)
                        .spacing(egui::vec2(14.0, 4.0))
                        .show(ui, |ui| {
                            for (label, path) in &run.destinations {
                                ui.label(egui::RichText::new(*label).small().color(theme::MUTED));
                                ui.add(
                                    egui::Label::new(egui::RichText::new(path.as_str()).small())
                                        .truncate(),
                                );
                                ui.end_row();
                            }
                        });
                });
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(if run.running() {
                    "Files already in the destination are skipped. Cancelling keeps completed files."
                } else {
                    "Files already in the destination were skipped. Completed files are kept."
                })
                .small()
                .color(theme::MUTED),
            );
            ui.add_space(14.0);
            if run.running() {
                cancel = ui
                    .add(egui::Button::new("Cancel import").min_size(egui::vec2(140.0, 30.0)))
                    .clicked();
            } else {
                ui.horizontal(|ui| {
                    let buttons = 2.0 * 140.0 + ui.spacing().item_spacing.x;
                    ui.add_space(((ui.available_width() - buttons) * 0.5).max(0.0));
                    done = ui
                        .add(egui::Button::new("Done").min_size(egui::vec2(140.0, 30.0)))
                        .clicked();
                    if ui
                        .add(egui::Button::new("Run again").min_size(egui::vec2(140.0, 30.0)))
                        .on_hover_text("Copies anything new; existing files are skipped")
                        .clicked()
                    {
                        again = self
                            .presets
                            .iter()
                            .find(|preset| preset.name == run.name)
                            .cloned();
                    }
                });
            }
        });
        if cancel {
            self.command(Command::Cancel);
        }
        if done {
            self.quick_import = None;
        }
        if let Some(preset) = again {
            self.quick_import = None;
            self.start_preset(&preset);
        }
    }

    fn write_presets(&mut self, presets: Vec<ImportPreset>) -> bool {
        match import_presets::save(&self.presets_path, &presets) {
            Ok(()) => {
                self.presets = presets;
                self.preset_error = None;
                true
            }
            Err(error) => {
                self.preset_error = Some(format!("{error:#}"));
                false
            }
        }
    }

    pub(super) fn presets_dialog(&mut self, ctx: &egui::Context) {
        if !self.presets_open {
            if std::mem::take(&mut self.preset_from_review) && self.session.is_some() {
                self.import_open = true;
            }
            return;
        }
        let mut open = true;
        egui::Window::new("Import presets")
            .open(&mut open)
            .default_width(680.0)
            .default_height(640.0)
            .min_height(360.0)
            .default_pos(ctx.content_rect().center() - egui::vec2(350.0, 320.0))
            .max_height((ctx.content_rect().height() - 90.0).max(300.0))
            .show(ctx, |ui| {
                ui.label("Copy all supported photos, RAW files and videos without culling.");
                ui.weak("During review, choose a preset in Import to reuse its destinations and album. Device and source settings only affect imports without reviewing.");
                ui.label(
                    egui::RichText::new("Files go to destination / year / date album / filename.")
                        .small()
                        .color(theme::MUTED),
                );
                ui.horizontal(|ui| {
                    if ui.button("New preset").clicked() {
                        self.preset_edit = Some((None, ImportPreset::default()));
                    }
                    if ui.button("Reload file").clicked() {
                        match import_presets::load(&self.presets_path) {
                            Ok(presets) => {
                                self.presets = presets;
                                self.preset_error = None;
                                self.preset_edit = None;
                            }
                            Err(error) => self.preset_error = Some(format!("{error:#}")),
                        }
                    }
                });
                if let Some(error) = &self.preset_error {
                    ui.colored_label(theme::REJECT, error);
                }
                ui.separator();
                let mut edit = self.preset_edit.take();
                egui::ScrollArea::vertical()
                    .id_salt("preset-editor")
                    .auto_shrink([false, false])
                    .max_height((ui.available_height() - 120.0).clamp(180.0, 540.0))
                    .show(ui, |ui| {
                        let mut run = None;
                        let mut remove = None;
                        egui::ScrollArea::vertical()
                            .id_salt("saved-presets-list")
                            .max_height(if edit.is_some() { 100.0 } else { 280.0 })
                            .show(ui, |ui| {
                                for (index, preset) in self.presets.clone().iter().enumerate() {
                                    ui.push_id(index, |ui| {
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add_enabled(
                                                    self.can_run_preset(),
                                                    egui::Button::new("Import"),
                                                )
                                                .on_hover_text(preset.detail())
                                                .clicked()
                                            {
                                                run = Some(preset.clone());
                                            }
                                            ui.label(egui::RichText::new(&preset.name).strong())
                                                .on_hover_text(preset.detail());
                                            if ui.small_button("Edit").clicked() {
                                                edit = Some((Some(index), preset.clone()));
                                            }
                                            if ui.small_button("Duplicate").clicked() {
                                                let mut draft = preset.clone();
                                                draft.name = format!("{} copy", draft.name);
                                                edit = Some((None, draft));
                                            }
                                            if ui.small_button("Delete").clicked() {
                                                remove = Some(index);
                                            }
                                        });
                                    });
                                }
                            });
                        if let Some(index) = remove {
                            let mut presets = self.presets.clone();
                            presets.remove(index);
                            if self.write_presets(presets) {
                                edit = None;
                            }
                        }
                        if let Some(preset) = run {
                            self.start_preset(&preset);
                            self.presets_open = false;
                        }
                        if self.session.is_some() {
                            ui.weak("Close the review session to run a preset from the home page.");
                        }
                        if let Some((index, mut draft)) = edit.take() {
                            ui.add_space(8.0);
                            ui.separator();
                            ui.strong(if index.is_some() {
                                "Edit preset"
                            } else {
                                "New preset"
                            });
                            if !self.settings.recent_sources.is_empty() {
                                ui.menu_button("Use a recent camera or phone", |ui| {
                                    for source in &self.settings.recent_sources {
                                        if let Some((device, paths)) = source.preset_source()
                                            && ui
                                                .button(source.label())
                                                .on_hover_text(source.detail())
                                                .clicked()
                                        {
                                            draft.device = device;
                                            draft.source_paths = paths;
                                            ui.close();
                                        }
                                    }
                                });
                            }
                            egui::Grid::new("preset-fields")
                                .num_columns(2)
                                .spacing(egui::vec2(14.0, 8.0))
                                .show(ui, |ui| {
                                    for (label, value, hint) in [
                                        ("Preset name", &mut draft.name, "Phone / photographer"),
                                        (
                                            "Device",
                                            &mut draft.device,
                                            "Blank: first connected device",
                                        ),
                                    ] {
                                        ui.label(label);
                                        ui.add(
                                            egui::TextEdit::singleline(value)
                                                .hint_text(hint)
                                                .desired_width(410.0),
                                        );
                                        ui.end_row();
                                    }
                                    ui.label("Source folders")
                                        .on_hover_text("Each folder is copied with its subfolders. Add a camera app's separate RAW or video folder on its own line.");
                                    let mut sources = draft.source_paths.join("\n");
                                    ui.vertical(|ui| {
                                        if ui
                                            .add(
                                                egui::TextEdit::multiline(&mut sources)
                                                    .hint_text("Blank: device root\nOne folder per line, e.g.\nInternal shared storage/DCIM/Camera\nInternal shared storage/Pictures/Raw")
                                                    .desired_rows(2)
                                                    .desired_width(410.0),
                                            )
                                            .changed()
                                        {
                                            // Keep blank lines while typing; they are
                                            // dropped when the preset is saved.
                                            draft.source_paths =
                                                sources.split('\n').map(str::to_owned).collect();
                                        }
                                        ui.label(
                                            egui::RichText::new("One folder per line, copied with subfolders.")
                                                .small()
                                                .color(theme::MUTED),
                                        );
                                    });
                                    ui.end_row();
                                    for (label, value) in [
                                        ("Photo destination", &mut draft.pictures_path),
                                        ("Video destination", &mut draft.videos_path),
                                        ("RAW destination", &mut draft.raw_path),
                                    ] {
                                        ui.label(label);
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(value)
                                                    .desired_width(335.0),
                                            );
                                            if ui.button("Browse").clicked()
                                                && let Some(path) =
                                                    rfd::FileDialog::new().pick_folder()
                                            {
                                                *value = path.display().to_string();
                                            }
                                        });
                                        ui.end_row();
                                    }
                                    for (label, value, hint) in [
                                        ("Date", &mut draft.date, "Blank: today. Or YYYY-MM-DD"),
                                        ("Album", &mut draft.album_name, "Optional album name"),
                                    ] {
                                        ui.label(label);
                                        ui.add(
                                            egui::TextEdit::singleline(value)
                                                .hint_text(hint)
                                                .desired_width(410.0),
                                        );
                                        ui.end_row();
                                    }
                                });
                            ui.checkbox(
                                &mut draft.keep_going,
                                "Continue if an individual file fails",
                            );
                            edit = Some((index, draft));
                        }
                    });
                ui.separator();
                if let Some((index, mut draft)) = edit {
                    let validation = draft.args(Local::now().date_naive()).and_then(|_| {
                        if self.presets.iter().enumerate().any(|(i, preset)| {
                            Some(i) != index
                                && preset.name.trim().eq_ignore_ascii_case(draft.name.trim())
                        }) {
                            color_eyre::eyre::bail!("A preset with that name already exists");
                        }
                        Ok(())
                    });
                    if let Err(error) = &validation {
                        ui.weak(error.to_string());
                    }
                    let mut save = false;
                    let mut cancel = false;
                    ui.horizontal(|ui| {
                        save = ui
                            .add_enabled(validation.is_ok(), egui::Button::new("Save preset"))
                            .clicked();
                        cancel = ui.button("Cancel edit").clicked();
                    });
                    if save {
                        draft = draft.normalized();
                        let mut presets = self.presets.clone();
                        if let Some(index) = index {
                            presets[index] = draft.clone();
                        } else {
                            presets.push(draft.clone());
                        }
                        cancel = self.write_presets(presets);
                        if cancel && self.preset_from_review {
                            self.presets_open = false;
                        }
                    }
                    if !cancel {
                        self.preset_edit = Some((index, draft));
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(self.presets_path.display().to_string())
                                .small()
                                .color(theme::MUTED),
                        )
                        .truncate(),
                    )
                    .on_hover_text(self.presets_path.display().to_string());
                    if ui.small_button("Copy path").clicked() {
                        ctx.copy_text(self.presets_path.display().to_string());
                    }
                });
            });
        if !open {
            self.presets_open = false;
            self.preset_edit = None;
        }
        if !self.presets_open
            && std::mem::take(&mut self.preset_from_review)
            && self.session.is_some()
        {
            self.import_open = true;
        }
    }
}
