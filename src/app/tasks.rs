use super::*;

#[derive(Default)]
pub(super) struct Rate {
    start: Option<Instant>,
    initial: u64,
    elapsed: Duration,
    pub done: u64,
    pub total: u64,
}
impl Rate {
    pub fn update(&mut self, done: u64, total: u64) {
        if self.start.is_none() || done < self.done || total != self.total {
            self.start = Some(Instant::now());
            self.initial = done;
        }
        self.elapsed = self.start.unwrap().elapsed();
        self.done = done;
        self.total = total;
    }
    fn text(&self) -> String {
        if self.start.is_none() {
            return String::new();
        };
        let rate =
            self.done.saturating_sub(self.initial) as f64 / self.elapsed.as_secs_f64().max(0.01);
        if rate <= 0. {
            return String::new();
        }
        format!(
            " · {:.1} MiB/s · ~{:.0}s left",
            rate / 1048576.,
            self.total.saturating_sub(self.done) as f64 / rate
        )
    }
}

#[derive(Default)]
pub(super) struct Tasks {
    pub transfer: Rate,
    pub staging: Rate,
    pub diagnostics: bool,
    pub staged_bytes: u64,
    pub stage_progress: f32,
    disk: Option<mpsc::Receiver<Result<[u64; 3]>>>,
    usage: Option<Result<[u64; 3]>>,
}
impl App {
    pub(super) fn tasks(&mut self, ui: &mut egui::Ui) {
        let import = self.import.is_some() || self.camera_busy && self.quick_import.is_none();
        let staging = (self.staging_active || self.staging_paused)
            && self
                .session
                .as_ref()
                .is_some_and(|s| matches!(s.source, Source::Mtp { .. }));
        let count =
            usize::from(import) + usize::from(staging) + usize::from(self.ai_scan.is_some());
        if count == 0 {
            return;
        }
        egui::CollapsingHeader::new(format!("Background tasks ({count})"))
            .id_salt("tasks")
            .default_open(true)
            .show(ui, |ui| {
                self.ai_progress(ui);
                if import {
                    let (progress, name) = self
                        .import
                        .as_ref()
                        .map(|i| (i.progress, i.text.clone()))
                        .unwrap_or_else(|| {
                            (
                                self.camera_progress,
                                self.message
                                    .clone()
                                    .unwrap_or_else(|| "Connecting to camera…".into()),
                            )
                        });
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::ProgressBar::new(progress)
                                .desired_width((ui.available_width() - 100.).max(60.))
                                .text(format!("{name}{}", self.tasks.transfer.text())),
                        );
                        self.command_button(ui, "Cancel", Command::Cancel);
                    });
                }
                if staging {
                    ui.horizontal(|ui| {
                        let rate = if self.staging_active {
                            self.tasks.staging.text()
                        } else {
                            String::new()
                        };
                        ui.add(
                            egui::ProgressBar::new(self.tasks.stage_progress)
                                .desired_width((ui.available_width() - 150.).max(60.))
                                .text(format!("{}{rate}", self.staging_text)),
                        );
                        self.command_button(
                            ui,
                            if self.staging_paused {
                                "Resume staging"
                            } else {
                                "Pause staging"
                            },
                            Command::Pause,
                        );
                    });
                }
            });
    }
    pub(super) fn diagnostics(&mut self, ctx: &egui::Context) {
        if !self.tasks.diagnostics {
            return;
        }
        let mut open = true;
        egui::Window::new("Performance and cache")
            .open(&mut open)
            .default_width(430.)
            .show(ctx, |ui| {
                let stats = &self.cache.stats;
                ui.strong("Viewer");
                ui.label(format!(
                    "{:.1} ms per frame · {} decodes · {:.1} ms average",
                    self.frame_ms,
                    stats.decodes,
                    stats.decode_ms / stats.decodes.max(1) as f64
                ));
                ui.label(format!(
                    "{} cache hits · {} misses",
                    stats.hits, stats.misses
                ));
                for (name, bytes, limit) in [
                    ("CPU", self.cache.bytes(), self.settings.cpu_cache_mib),
                    ("GPU", self.canvas.bytes(), self.settings.gpu_cache_mib),
                ] {
                    let mib = bytes as f32 / 1048576.;
                    ui.add(
                        egui::ProgressBar::new(mib / limit.max(1) as f32)
                            .text(format!("{name} · {mib:.1} / {limit} MiB")),
                    );
                }
                ui.separator();
                ui.strong("Camera cache");
                if self.tasks.disk.is_none()
                    && (self.tasks.usage.is_none() || ui.button("Refresh disk usage").clicked())
                {
                    let (tx, rx) = mpsc::channel();
                    self.tasks.disk = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::mtp_worker::cache_usage());
                    });
                }
                if let Some(rx) = &self.tasks.disk {
                    if let Ok(usage) = rx.try_recv() {
                        self.tasks.usage = Some(usage);
                        self.tasks.disk = None;
                    } else {
                        ui.spinner();
                        ctx.request_repaint_after(Duration::from_millis(100));
                    }
                }
                if let Some(usage) = &self.tasks.usage {
                    match usage {
                        Ok(bytes) => {
                            let sum = bytes.iter().sum::<u64>();
                            ui.label(format!(
                                "{:.2} GiB used · {} GiB quota",
                                sum as f64 / 1073741824.,
                                self.settings.disk_cache_gib
                            ));
                            for (label, b) in ["JPEG originals", "Video thumbnails", "Metadata"]
                                .into_iter()
                                .zip(bytes)
                            {
                                ui.add(
                                    egui::ProgressBar::new(*b as f32 / sum.max(1) as f32)
                                        .text(format!("{label} · {:.2} MiB", *b as f64 / 1048576.)),
                                );
                            }
                        }
                        Err(e) => {
                            ui.colored_label(theme::REJECT, e.to_string());
                        }
                    }
                }
                ui.separator();
                ui.label(format!("Latest transfer{}", self.tasks.transfer.text()));
                ui.label(format!("JPEG staging{}", self.tasks.staging.text()));
                ui.label(self.ai_diagnostics());
            });
        self.tasks.diagnostics = open;
        ctx.request_repaint_after(Duration::from_millis(300));
    }
}
