use super::*;

impl App {
    pub(super) fn review_unreviewed(&mut self, kind: Kind) {
        self.import_open = false;
        self.workspace.queue = workspace::Queue::All;
        self.workspace.collapse = false;
        self.end_burst_comparison();
        self.media_filter = Some(kind);
        self.decision_filter = Some(Decision::Unreviewed);
        self.canvas.active_a = false;
        self.refresh_visible();
        if let Some(&first) = self.visible.first() {
            self.selected = first;
            self.reel_selection.single(first);
        }
    }

    pub(super) fn import_dialog(&mut self, ctx: &egui::Context) {
        if !self.import_open {
            return;
        }
        let mut open = true;
        let _shown = egui::Window::new("Import originals")
            .open(&mut open)
            .default_width(650.0)
            .default_pos(ctx.content_rect().center() - egui::vec2(325.0, 230.0))
            .show(ctx, |ui| {
                #[cfg(feature = "ui-smoke")]
                { self.import_ui_state = (ui.is_visible(), ui.is_sizing_pass()); }
                let mut chosen = None;
                ui.horizontal(|ui| {
                    ui.label("Destination preset");
                    egui::ComboBox::from_id_salt("review-destination-preset")
                        .selected_text("Choose a saved preset...")
                        .show_ui(ui, |ui| {
                            for preset in &self.presets {
                                if ui.button(&preset.name).on_hover_text(preset.detail()).clicked() {
                                    chosen = Some(preset.clone());
                                }
                            }
                            if self.presets.is_empty() { ui.weak("No saved presets yet"); }
                        });
                    if ui.button("Save as preset...").clicked() {
                        self.preset_edit = Some((None, self.review_import_preset()));
                        self.presets_open = true;
                        self.preset_from_review = true;
                        self.import_open = false;
                    }
                });
                if let Some(preset) = chosen { self.apply_review_destinations(&preset); }
                ui.weak("Presets fill destinations and album; your date and review choices stay as set.");
                if let Some(error) = &self.preset_error { ui.colored_label(theme::REJECT, error); }
                ui.separator();
                folder_field(ui, "JPEG destination", &mut self.settings.picture_root);
                folder_field(ui, "RAW destination", &mut self.settings.raw_root);
                folder_field(ui, "Video destination", &mut self.settings.video_root);
                ui.horizontal(|ui| {
                    ui.label("Album");
                    ui.text_edit_singleline(&mut self.settings.album);
                });
                ui.horizontal(|ui| {
                    ui.label("Date");
                    ui.text_edit_singleline(&mut self.date);
                });
                ui.checkbox(&mut self.settings.include_videos, "Include videos");
                ui.weak("Layout: destination / year / date album / filename");
                let selected = self
                    .session
                    .as_ref()
                    .map(|s| s.selected_ids(&self.settings))
                    .unwrap_or_default();
                let selected_ids: HashSet<_> = selected.iter().collect();
                let mut counts = [0_usize; 4];
                let kinds = [Kind::Jpeg, Kind::Raw, Kind::Video, Kind::Other];
                let mut unreviewed = [0_usize; 4];
                if let Some(session) = &self.session {
                    let conflicts=session.shots.iter().filter(|s|s.conflict()).count();
                    let missing=session.shots.iter().filter(|s|s.has(Kind::Jpeg) && !s.has(Kind::Raw)).count();
                    if conflicts>0 {ui.colored_label(egui::Color32::YELLOW,format!("{conflicts} ambiguous JPEG/RAW pairs excluded. Resolve duplicate stems in the source folders before importing."));}
                    if self.settings.link_raw && missing>0 {ui.label(format!("{missing} JPEGs have no RAW companion."));}
                    for shot in &session.shots {
                        for asset in &shot.assets {
                            let index = kinds.iter().position(|&kind| kind == asset.kind).unwrap();
                            if selected_ids.contains(&asset.id) {
                                counts[index] += 1;
                            }
                            if shot.decision(asset.kind, self.settings.link_raw) == Decision::Unreviewed {
                                unreviewed[index] += 1;
                            }
                        }
                    }
                }
                ui.label(format!(
                    "{} JPEG · {} RAW · {} video · {} other",
                    counts[0], counts[1], counts[2], counts[3]
                ));
                let remaining: usize = unreviewed.iter().sum();
                if remaining > 0 {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.label(egui::RichText::new(format!("Unreviewed files will be skipped ({remaining})")).strong().color(egui::Color32::YELLOW));
                        ui.horizontal_wrapped(|ui| {
                            for (kind, count) in kinds.into_iter().zip(unreviewed) {
                                if count > 0 && ui.button(format!("Review {} ({count})", kind.label())).clicked() {
                                    self.review_unreviewed(kind);
                                }
                            }
                        });
                    });
                }
                if !selected.is_empty() {self.check_import(ui,&selected);}
                let confirm=self.settings.confirm_unreviewed && remaining>0;
                if confirm {ui.checkbox(&mut self.check.acknowledged,"I want to skip the unreviewed files");}
                ui.weak("Originals on the source remain intact.");
                if ui
                    .add_enabled(
                        (!confirm || self.check.acknowledged) && !selected.is_empty() && self.import.is_none() && !self.camera_busy && self.loader.is_none(),
                        egui::Button::new("Copy kept files"),
                    )
                    .clicked()
                {
                    self.start_import(selected);
                    self.import_open = false;
                }
            });
        #[cfg(feature = "ui-smoke")]
        {
            self.import_area = _shown.map(|shown| (shown.response.rect, shown.response.layer_id));
        }
        if !open {
            self.import_open = false;
        }
    }
    pub(super) fn apply_review_destinations(&mut self, preset: &ImportPreset) {
        self.settings.picture_root = preset.pictures_path.clone();
        self.settings.raw_root = preset.raw_path.clone();
        self.settings.video_root = preset.videos_path.clone();
        self.settings.album = preset.album_name.clone();
    }
    pub(super) fn review_import_preset(&self) -> ImportPreset {
        let mut preset = ImportPreset {
            pictures_path: self.settings.picture_root.clone(),
            raw_path: self.settings.raw_root.clone(),
            videos_path: self.settings.video_root.clone(),
            album_name: self.settings.album.clone(),
            // A reusable profile should not lock future sessions to this date.
            ..Default::default()
        };
        if let Some(session) = &self.session
            && let Source::Mtp { device, folders } = &session.source
            && let Some((name, paths)) = self
                .settings
                .recent_sources
                .iter()
                .find(|source| {
                    matches!(source,
                        RecentSource::Camera { device_id, folder_id, extra_folder_paths, .. }
                            if device_id == device
                                && Some(folder_id) == folders.first()
                                && extra_folder_paths.len() + 1 == folders.len())
                })
                .and_then(RecentSource::preset_source)
        {
            preset.device = name;
            preset.source_paths = paths;
        }
        preset
    }
    pub(super) fn start_import(&mut self, selected: Vec<String>) {
        self.save();
        let destinations = match self.destinations() {
            Ok(d) => d,
            Err(error) => {
                self.error = Some(error.to_string());
                return;
            }
        };
        let Some(session) = &self.session else {
            return;
        };
        if matches!(session.source, Source::Mtp { .. }) {
            self.camera_busy = true;
            self.send(MtpRequest::ImportAssets {
                object_ids: selected,
                destinations,
            });
            return;
        }
        let assets = session
            .shots
            .iter()
            .flat_map(|s| &s.assets)
            .filter(|a| selected.contains(&a.id))
            .cloned()
            .collect::<Vec<_>>();
        self.import = Some(crate::imports::start(assets, destinations));
    }

    pub(super) fn destinations(&self) -> Result<ImportPaths> {
        let date = NaiveDate::parse_from_str(&self.date, "%Y-%m-%d")?;
        Ok(ImportPaths {
            pictures: optional_path(&self.settings.picture_root),
            raw: optional_path(&self.settings.raw_root),
            videos: optional_path(&self.settings.video_root),
            date,
            album_name: (!self.settings.album.trim().is_empty())
                .then(|| self.settings.album.trim().to_owned()),
        })
    }
}
