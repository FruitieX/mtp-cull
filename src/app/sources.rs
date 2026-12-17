use super::*;

impl App {
    pub(super) fn send(&mut self, request: MtpRequest) {
        if let Some(worker) = &self.worker
            && let Err(error) = worker.send(request)
        {
            self.error = Some(error.to_string());
            self.camera_busy = false;
            if let Some(run) = &mut self.quick_import {
                run.stop(quick_import::Outcome::Failed(error.to_string()));
            }
        }
    }
    /// Long copies remain visible on the taskbar button while the window is
    /// in the background.
    pub(super) fn taskbar_progress(&self) -> crate::taskbar::Progress {
        use crate::taskbar::Progress;
        if let Some(run) = &self.quick_import {
            return match &run.outcome {
                None if run.phase == quick_import::Phase::Copying => {
                    Progress::Normal(run.fraction())
                }
                None => Progress::Indeterminate,
                Some(quick_import::Outcome::Failed(_)) => Progress::Error(1.0),
                Some(quick_import::Outcome::Finished(result)) if !result.errors.is_empty() => {
                    Progress::Error(1.0)
                }
                Some(_) => Progress::None,
            };
        }
        if let Some(import) = &self.import {
            return Progress::Normal(import.progress);
        }
        if self.camera_busy && self.session.is_some() {
            return Progress::Normal(self.camera_progress);
        }
        Progress::None
    }
    pub(super) fn can_run_preset(&self) -> bool {
        self.can_open_source() && self.session.is_none()
    }
    pub(super) fn start_preset(&mut self, preset: &ImportPreset) {
        if !self.can_run_preset() {
            return;
        }
        let run = match quick_import::Run::new(preset) {
            Ok(run) => run,
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                return;
            }
        };
        if self.worker.is_none() {
            match MtpWorker::spawn() {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    self.error = Some(format!("{error:#}"));
                    return;
                }
            }
        }
        self.send(MtpRequest::CloseSession);
        self.camera_picker = false;
        self.pending_camera = None;
        self.staging_text.clear();
        self.staging_active = false;
        self.camera_busy = true;
        self.camera_progress = 0.0;
        self.message = None;
        self.error = None;
        self.presets_open = false;
        self.preset_edit = None;
        self.quick_import = Some(run);
        self.send(MtpRequest::ListDevices);
    }
    pub(super) fn handle_quick_import(&mut self, event: &MtpEvent) {
        let Some(run) = &mut self.quick_import else {
            return;
        };
        match run.event(event) {
            Ok(quick_import::Action::None) => {}
            Ok(quick_import::Action::Request(request)) => self.send(request),
            Ok(quick_import::Action::Finished) => {
                self.camera_busy = false;
                self.send(MtpRequest::CloseSession);
            }
            Err(error) => {
                run.stop(quick_import::Outcome::Failed(format!("{error:#}")));
                self.camera_busy = false;
                self.send(MtpRequest::CloseSession);
            }
        }
    }
    pub(super) fn can_open_source(&self) -> bool {
        self.import.is_none() && !self.camera_busy && self.loader.is_none()
    }
    pub(super) fn open_local(&mut self, root: PathBuf, raw: Option<PathBuf>) {
        if !self.can_open_source() {
            return;
        }
        self.quick_import = None;
        self.save();
        self.send(MtpRequest::CloseSession);
        self.camera_picker = false;
        self.pending_camera = None;
        self.staging_text.clear();
        self.staging_active = false;
        self.error = None;
        let (sender, receiver) = mpsc::channel();
        self.loader = Some(receiver);
        let pattern = self.settings.pairing_pattern.clone();
        std::thread::spawn(move || {
            let _ = sender.send(scan_local(root, raw, &pattern));
        });
    }
    pub(super) fn open_recent(&mut self, source: RecentSource) {
        match source {
            RecentSource::Local { root, raw } => self.open_local(root, raw),
            camera => self.open_camera(Some((camera, true))),
        }
    }
    pub(super) fn open_camera(&mut self, recent: Option<(RecentSource, bool)>) {
        if !self.can_open_source() {
            return;
        }
        self.quick_import = None;
        if self.worker.is_none() {
            match MtpWorker::spawn() {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => {
                    self.error = Some(error.to_string());
                    return;
                }
            }
        }
        self.devices.clear();
        self.folders.clear();
        self.device = None;
        self.selected_folders.clear();
        self.pending_camera = recent;
        self.camera_picker = true;
        self.camera_busy = true;
        self.camera_progress = 0.0;
        self.error = None;
        self.message = Some("Looking for connected cameras...".into());
        self.send(MtpRequest::ListDevices);
    }
    pub(super) fn select_camera(&mut self, device_id: String) {
        self.device = Some(device_id.clone());
        self.selected_folders.clear();
        self.folders.clear();
        self.camera_busy = true;
        self.camera_progress = 0.0;
        self.message = Some("Reading camera folders...".into());
        self.send(MtpRequest::ListSourceFolders { device_id });
    }
    pub(super) fn start_camera_review(&mut self) {
        if self.camera_busy {
            return;
        }
        let Some(device_id) = self.device.clone() else {
            return;
        };
        let source_folder_ids = self.selected_folders.clone();
        if source_folder_ids.is_empty()
            || !source_folder_ids
                .iter()
                .all(|id| self.folders.iter().any(|folder| folder.id == *id))
        {
            return;
        }
        self.save();
        self.camera_busy = true;
        self.camera_progress = 0.0;
        self.error = None;
        self.message = Some("Indexing camera...".into());
        self.send(MtpRequest::StartSession {
            device_id,
            source_folder_ids,
            pairing_pattern: self.settings.pairing_pattern.clone(),
        });
    }
    pub(super) fn remember_source(&mut self, source: &Source) {
        let recent = match source {
            Source::Local { root, raw } => RecentSource::Local {
                root: root.clone(),
                raw: raw.clone(),
            },
            Source::Mtp { device, folders } => {
                let Some(device) = self.devices.iter().find(|item| item.id == *device) else {
                    return;
                };
                let Some(chosen) = folders
                    .iter()
                    .map(|id| self.folders.iter().find(|item| item.id == *id))
                    .collect::<Option<Vec<_>>>()
                else {
                    return;
                };
                let Some((primary, extra)) = chosen.split_first() else {
                    return;
                };
                if let Some((previous, _)) = self.pending_camera.take()
                    && previous
                        .device(&self.devices)
                        .is_some_and(|item| item.id == device.id)
                    && previous.folders(&self.folders).is_some_and(|resolved| {
                        resolved
                            .iter()
                            .map(|f| &f.id)
                            .eq(chosen.iter().map(|f| &f.id))
                    })
                {
                    self.settings
                        .recent_sources
                        .retain(|item| item != &previous);
                }
                RecentSource::Camera {
                    device_id: device.id.clone(),
                    device_name: device.name.clone(),
                    folder_id: primary.id.clone(),
                    folder_path: primary.path.clone(),
                    extra_folder_paths: extra.iter().map(|f| f.path.clone()).collect(),
                }
            }
        };
        recent_sources::remember(&mut self.settings.recent_sources, recent);
        self.draft_settings.recent_sources = self.settings.recent_sources.clone();
        self.store.save_settings(&self.settings);
    }
    pub(super) fn recent_sources_ui(&mut self, ui: &mut egui::Ui, limit: usize, centered: bool) {
        let sources: Vec<_> = self
            .settings
            .recent_sources
            .iter()
            .take(limit)
            .cloned()
            .collect();
        let mut chosen = None;
        for source in sources {
            let button = egui::Button::new(source.label()).truncate();
            let response = if centered {
                ui.add_enabled_ui(self.can_open_source(), |ui| {
                    ui.add_sized(egui::vec2(ui.available_width().min(440.0), 30.0), button)
                })
                .inner
            } else {
                ui.add_enabled(self.can_open_source(), button)
            };
            if response.on_hover_text(source.detail()).clicked() {
                chosen = Some(source);
            }
            if centered {
                ui.add_space(4.0);
            }
        }
        if let Some(source) = chosen {
            self.open_recent(source);
            if !centered {
                ui.close();
            }
        }
    }
    pub(super) fn poll(&mut self) {
        if let Some(loader) = &self.loader {
            match loader.try_recv() {
                Ok(Ok(session)) => {
                    self.loader = None;
                    self.install(session);
                }
                Ok(Err(error)) => {
                    self.loader = None;
                    self.error = Some(error);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loader = None;
                    self.error = Some("Folder indexer stopped".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let mut events = Vec::new();
        if let Some(worker) = &self.worker {
            while let Some(event) = worker.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            self.handle_quick_import(&event);
            match event {
                MtpEvent::FilesListed(_) | MtpEvent::CopyFinished(_) => {}
                MtpEvent::Devices(devices) => {
                    if self.camera_picker {
                        self.devices = devices;
                        self.camera_busy = false;
                        let suggested = self
                            .pending_camera
                            .as_ref()
                            .and_then(|(source, _)| source.device(&self.devices))
                            .or_else(|| {
                                (self.pending_camera.is_none() && self.devices.len() == 1)
                                    .then(|| &self.devices[0])
                            })
                            .map(|device| device.id.clone());
                        if let Some(device) = suggested {
                            self.select_camera(device);
                        } else {
                            self.message = Some(
                                "Connect your camera, then refresh or choose a connected device."
                                    .into(),
                            );
                        }
                    }
                }
                MtpEvent::SourceFolders { device_id, folders } => {
                    if self.camera_picker && self.device.as_ref() == Some(&device_id) {
                        self.folders = folders;
                        self.camera_busy = false;
                        if let Some((source, auto_start)) = &self.pending_camera {
                            if let Some(folders) = source.folders(&self.folders) {
                                self.selected_folders =
                                    folders.iter().map(|folder| folder.id.clone()).collect();
                                self.message = Some(if folders.len() > 1 {
                                    "Previously used camera folders selected.".into()
                                } else {
                                    "Previously used camera folder selected.".into()
                                });
                                if *auto_start {
                                    self.start_camera_review();
                                }
                            } else {
                                self.message = Some(
                                    "Previous folder is unavailable. Choose a camera folder below."
                                        .into(),
                                );
                            }
                        } else {
                            self.message =
                                Some("Choose a camera folder, then start review.".into());
                        }
                    }
                }
                MtpEvent::SessionScanned(session) => {
                    self.camera_busy = false;
                    self.camera_picker = false;
                    let jpeg_bytes = session
                        .shots
                        .iter()
                        .flat_map(|s| &s.assets)
                        .filter(|a| a.kind.is_jpeg())
                        .map(|a| a.size)
                        .sum();
                    self.tasks.staging = Default::default();
                    self.tasks.staging.total = jpeg_bytes;
                    self.tasks.staged_bytes = 0;
                    self.install(Session::from_remote(session));
                }
                MtpEvent::VideoReady { object_id, path } => {
                    self.camera_busy = false;
                    self.playback.ready(object_id, path);
                    self.message = None;
                }
                MtpEvent::VideoThumbnail {
                    shot_id,
                    path,
                    duration_ms,
                } => {
                    if let Some(session) = &mut self.session
                        && let Some(shot) = session.shots.iter_mut().find(|s| s.id == shot_id)
                    {
                        if path.is_none() {
                            self.preview_failures.insert(shot_id);
                        } else {
                            self.preview_failures.remove(&shot_id);
                        }
                        shot.duration_ms = duration_ms;
                        shot.video_thumbnail = path;
                    }
                }
                MtpEvent::PreviewCached {
                    shot_id,
                    preview_path,
                } => {
                    self.mtp_pending.remove(&shot_id);
                    self.preview_failures.remove(&shot_id);
                    if let Some(session) = &mut self.session
                        && let Some(shot) = session.shots.iter_mut().find(|s| s.id == shot_id)
                    {
                        for asset in shot.assets.iter_mut().filter(|a| a.kind == Kind::Jpeg) {
                            asset.path = preview_path.clone();
                        }
                    }
                }
                MtpEvent::PreviewFailed { shot_id, message } => {
                    self.mtp_pending.remove(&shot_id);
                    self.preview_failures.insert(shot_id);
                    self.error = Some(message);
                }
                MtpEvent::ImportFinished {
                    copied,
                    skipped_existing,
                } => {
                    self.camera_busy = false;
                    self.message = Some(format!(
                        "Imported {copied} files; {skipped_existing} already present"
                    ));
                }
                MtpEvent::Error { operation, message } => {
                    if operation == "video" {
                        self.playback.cancel();
                    }
                    self.camera_busy = false;
                    if let Some(run) = self.quick_import.as_mut().filter(|run| run.running()) {
                        run.stop(quick_import::Outcome::Failed(format!(
                            "{operation}: {message}"
                        )));
                        self.send(MtpRequest::CloseSession);
                    } else {
                        self.error = Some(format!("{operation}: {message}"));
                    }
                }
                MtpEvent::Progress {
                    operation,
                    name,
                    done,
                    total,
                } => {
                    if operation == "staging" {
                        let rate = &mut self.tasks.staging;
                        rate.update(self.tasks.staged_bytes.saturating_add(done), rate.total);
                    } else {
                        self.tasks.transfer.update(done, total);
                    }
                    self.camera_progress = if total == 0 {
                        1.0
                    } else {
                        done as f32 / total as f32
                    };
                    if operation != "staging" {
                        self.message = Some(format!("{operation}: {name}"));
                    }
                }
                MtpEvent::Staging {
                    video_pending,
                    ready,
                    total,
                    bytes,
                    paused,
                } => {
                    self.tasks.staged_bytes = bytes;
                    self.tasks.stage_progress =
                        ready as f32 / (total + video_pending).max(1) as f32;
                    self.staging_active = (ready < total || video_pending > 0) && !paused;
                    self.staging_text = format!(
                        "{ready}/{total} JPEGs staged · {:.1} GiB{}",
                        bytes as f64 / 1073741824.0,
                        if paused { " · paused" } else { "" }
                    );
                    if video_pending > 0 {
                        self.staging_text
                            .push_str(&format!(" · {video_pending} video thumbnails pending"));
                    }
                }
            }
        }
        if let Some(import) = &mut self.import {
            let mut finished = None;
            while let Ok(update) = import.receiver.try_recv() {
                match update {
                    ImportUpdate::Progress { name, done, total } => {
                        self.tasks.transfer.update(done, total);
                        import.text = name;
                        import.progress = if total == 0 {
                            1.0
                        } else {
                            done as f32 / total as f32
                        };
                    }
                    ImportUpdate::Finished(result) => finished = Some(result),
                }
            }
            if let Some(result) = finished {
                self.import = None;
                match result {
                    Ok((copied, skipped)) => {
                        self.message = Some(format!(
                            "Imported {copied} files; {skipped} already present"
                        ))
                    }
                    Err(error) => self.error = Some(error),
                }
            }
        }
        if let Some(error) = self.store.error() {
            self.error = Some(error);
        }
    }
}
