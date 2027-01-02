//! Nonblocking preset workflow using the same worker requests as CLI copy.
//!
//! Besides driving the device worker, a [`Run`] keeps the progress figures the
//! import view shows: phase, file and byte counts, throughput and time left.
use crate::cli::CopyArgs;
use crate::commands::plan_copy;
use crate::import_presets::ImportPreset;
use crate::mtp_worker::{MtpCopyItem, MtpCopyResult, MtpEvent, MtpRequest};
use color_eyre::eyre::{Result, bail, eyre};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Throughput is averaged over this trailing window so the estimate follows
/// speed changes (large videos, slow storage) without jumping on every chunk.
const SPEED_WINDOW: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Devices,
    Files,
    Copying,
    Finished,
}

#[derive(Clone, Debug)]
pub enum Outcome {
    Finished(MtpCopyResult),
    Failed(String),
    Cancelled,
}

pub struct Run {
    pub name: String,
    pub device: String,
    pub sources: Vec<String>,
    pub destinations: [(&'static str, String); 3],
    args: CopyArgs,
    pub phase: Phase,
    pub outcome: Option<Outcome>,
    started: Instant,
    copy_started: Option<Instant>,
    finished: Option<Instant>,
    /// Files found so far while listing.
    pub found: u64,
    plan: Vec<MtpCopyItem>,
    pub total_bytes: u64,
    pub done_bytes: u64,
    samples: VecDeque<(Instant, u64)>,
}

pub enum Action {
    None,
    Request(MtpRequest),
    Finished,
}

impl Run {
    pub fn new(preset: &ImportPreset) -> Result<Self> {
        let args = preset.args(chrono::Local::now().date_naive())?;
        Ok(Self {
            name: preset.name.clone(),
            device: args
                .device
                .clone()
                .unwrap_or_else(|| "First connected device".into()),
            sources: args.source_paths.clone(),
            destinations: [
                ("Photos", args.pictures_path.clone()),
                ("RAW", args.raw_path.clone()),
                ("Videos", args.videos_path.clone()),
            ],
            args,
            phase: Phase::Devices,
            outcome: None,
            started: Instant::now(),
            copy_started: None,
            finished: None,
            found: 0,
            plan: Vec::new(),
            total_bytes: 0,
            done_bytes: 0,
            samples: VecDeque::new(),
        })
    }

    pub fn running(&self) -> bool {
        self.outcome.is_none()
    }

    /// Stops the run, recording why. Later worker events are ignored.
    pub fn stop(&mut self, outcome: Outcome) {
        if self.running() {
            self.phase = Phase::Finished;
            self.finished = Some(Instant::now());
            self.outcome = Some(outcome);
        }
    }

    pub fn event(&mut self, event: &MtpEvent) -> Result<Action> {
        self.event_at(event, Instant::now())
    }

    fn event_at(&mut self, event: &MtpEvent, now: Instant) -> Result<Action> {
        if !self.running() {
            return Ok(Action::None);
        }
        match (self.phase, event) {
            (Phase::Devices, MtpEvent::Devices(devices)) => {
                let device = if let Some(name) = &self.args.device {
                    let mut matches = devices.iter().filter(|device| device.name == *name);
                    let device = matches.next().ok_or_else(|| {
                        eyre!("No connected device named {name:?}; reconnect it and try again")
                    })?;
                    if matches.next().is_some() {
                        bail!(
                            "More than one device is named {name:?}; connect only the intended device"
                        );
                    }
                    device
                } else {
                    devices.first().ok_or_else(|| {
                        eyre!("No connected MTP devices; reconnect your device and try again")
                    })?
                };
                self.device = device.name.clone();
                self.phase = Phase::Files;
                Ok(Action::Request(MtpRequest::ListFiles {
                    device_id: device.id.clone(),
                    paths: self.args.source_paths.clone(),
                }))
            }
            (Phase::Files, MtpEvent::Progress { done, .. }) => {
                self.found = *done;
                Ok(Action::None)
            }
            (Phase::Files, MtpEvent::FilesListed(files)) => {
                let plan = plan_copy(
                    files,
                    &self.args,
                    self.args.date.expect("preset date resolved at start"),
                )?;
                self.found = plan.len() as u64;
                self.total_bytes = plan.iter().map(|item| item.size).sum();
                self.plan = plan.clone();
                self.phase = Phase::Copying;
                self.copy_started = Some(now);
                self.samples.push_back((now, 0));
                Ok(Action::Request(MtpRequest::CopyFiles {
                    files: plan,
                    keep_going: self.args.keep_going,
                }))
            }
            (Phase::Copying, MtpEvent::Progress { done, .. }) => {
                self.done_bytes = (*done).min(self.total_bytes);
                self.samples.push_back((now, self.done_bytes));
                while self.samples.len() > 2 && now.duration_since(self.samples[0].0) > SPEED_WINDOW
                {
                    self.samples.pop_front();
                }
                Ok(Action::None)
            }
            (Phase::Copying, MtpEvent::CopyFinished(result)) => {
                self.done_bytes = self.total_bytes;
                self.phase = Phase::Finished;
                self.finished = Some(now);
                self.outcome = Some(Outcome::Finished(result.clone()));
                Ok(Action::Finished)
            }
            _ => Ok(Action::None),
        }
    }

    pub fn total_files(&self) -> usize {
        self.plan.len()
    }

    /// Files fully transferred (or skipped) according to the byte counter, and
    /// the file currently being copied.
    pub fn position(&self) -> (usize, Option<&MtpCopyItem>) {
        let mut end = 0;
        for (index, item) in self.plan.iter().enumerate() {
            end += item.size;
            if end > self.done_bytes || (item.size == 0 && end == self.done_bytes) {
                return (index, Some(item));
            }
        }
        (self.plan.len(), None)
    }

    pub fn fraction(&self) -> f32 {
        match self.phase {
            Phase::Copying | Phase::Finished if self.total_bytes > 0 => {
                self.done_bytes as f32 / self.total_bytes as f32
            }
            Phase::Finished => 1.0,
            _ => 0.0,
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.finished
            .unwrap_or_else(Instant::now)
            .duration_since(self.started)
    }

    /// Recent throughput in bytes per second, once there is enough to measure.
    pub fn speed(&self) -> Option<f64> {
        if self.phase == Phase::Finished {
            let copying = self.finished?.duration_since(self.copy_started?);
            return (copying.as_secs_f64() > 0.0)
                .then_some(self.total_bytes as f64 / copying.as_secs_f64());
        }
        let (first, last) = (self.samples.front()?, self.samples.back()?);
        let seconds = last.0.duration_since(first.0).as_secs_f64();
        let bytes = last.1.saturating_sub(first.1);
        (seconds >= 1.0 && bytes > 0).then_some(bytes as f64 / seconds)
    }

    pub fn remaining(&self) -> Option<Duration> {
        if self.phase != Phase::Copying {
            return None;
        }
        let left = self.total_bytes.saturating_sub(self.done_bytes);
        Some(Duration::from_secs_f64(left as f64 / self.speed()?))
    }
}

/// A run part-way through copying, for screenshots of the import view.
#[cfg(feature = "ui-smoke")]
pub fn smoke_sample(finished: bool) -> Run {
    use crate::mtp_file::MtpFileType;
    use crate::mtp_worker::{MtpDevice, MtpFileInfo};
    let preset = ImportPreset {
        name: "Pixel 10 Pro".into(),
        device: "Pixel 10 Pro".into(),
        source_paths: vec![
            "Internal shared storage/DCIM/Camera".into(),
            "Internal shared storage/Pictures/Raw".into(),
        ],
        pictures_path: "P:/Photos".into(),
        videos_path: "V:/Videos".into(),
        raw_path: "Z:/Photography/Undeveloped".into(),
        ..Default::default()
    };
    let mut run = Run::new(&preset).expect("valid smoke preset");
    let start = Instant::now() - Duration::from_secs(95);
    run.started = start - Duration::from_secs(4);
    let files = (0..240)
        .map(|index| {
            let (name, file_type, size) = match index % 3 {
                0 => (
                    format!("PXL_20261207_{index:06}.RAW-01.COVER.jpg"),
                    MtpFileType::Image,
                    4_000_000,
                ),
                1 => (
                    format!("PXL_20261207_{index:06}.RAW-02.ORIGINAL.dng"),
                    MtpFileType::RawImage,
                    24_000_000,
                ),
                _ => (
                    format!("PXL_20261207_{index:06}.mp4"),
                    MtpFileType::Video,
                    60_000_000,
                ),
            };
            MtpFileInfo {
                object_id: name.clone(),
                path: format!("Internal shared storage/DCIM/Camera/{name}"),
                name,
                file_type,
                size,
            }
        })
        .collect();
    let device = MtpDevice {
        id: "smoke".into(),
        name: "Pixel 10 Pro".into(),
    };
    run.event_at(&MtpEvent::Devices(vec![device]), start)
        .unwrap();
    run.event_at(&MtpEvent::FilesListed(files), start).unwrap();
    for second in 0..=90 {
        let progress = MtpEvent::Progress {
            operation: "copy files",
            name: String::new(),
            done: second * 42_000_000,
            total: run.total_bytes,
        };
        run.event_at(&progress, start + Duration::from_secs(second))
            .unwrap();
    }
    if finished {
        run.done_bytes = run.total_bytes;
        let result = MtpCopyResult {
            copied_files: 212,
            skipped_files: 28,
            copied_bytes: run.total_bytes,
            total_bytes: run.total_bytes,
            errors: Vec::new(),
        };
        run.event_at(&MtpEvent::CopyFinished(result), Instant::now())
            .unwrap();
    }
    run
}

/// Short human-readable duration such as "1 h 5 min", "3 min 20 s" or "12 s".
pub fn format_remaining(duration: Duration) -> String {
    let seconds = duration.as_secs();
    match seconds {
        0..60 => format!("{} s", seconds.max(1)),
        60..3600 => format!("{} min {} s", seconds / 60, seconds % 60),
        _ => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mtp_file::MtpFileType;
    use crate::mtp_worker::{MtpDevice, MtpFileInfo};

    fn preset() -> ImportPreset {
        ImportPreset {
            name: "Backup".into(),
            device: "Phone".into(),
            source_paths: vec![
                "Internal shared storage/DCIM/Camera".into(),
                "Internal shared storage/Pictures/Raw".into(),
            ],
            pictures_path: "pictures".into(),
            videos_path: "videos".into(),
            raw_path: "raw".into(),
            date: "2026-10-01".into(),
            album_name: "Trip".into(),
            keep_going: true,
        }
    }
    fn devices() -> MtpEvent {
        MtpEvent::Devices(vec![MtpDevice {
            id: "fresh-id".into(),
            name: "Phone".into(),
        }])
    }
    fn file(name: &str, kind: MtpFileType) -> MtpFileInfo {
        MtpFileInfo {
            object_id: name.into(),
            name: name.into(),
            path: format!("DCIM/{name}"),
            file_type: kind,
            size: 123,
        }
    }
    fn progress(done: u64) -> MtpEvent {
        MtpEvent::Progress {
            operation: "copy files",
            name: String::new(),
            done,
            total: 369,
        }
    }
    #[test]
    fn preset_copies_all_types_with_cli_layout_and_ignores_duplicate_events() {
        let mut run = Run::new(&preset()).unwrap();
        let Action::Request(MtpRequest::ListFiles { device_id, paths }) =
            run.event(&devices()).unwrap()
        else {
            panic!("missing listing")
        };
        assert_eq!(device_id, "fresh-id");
        assert_eq!(
            paths,
            [
                "Internal shared storage/DCIM/Camera",
                "Internal shared storage/Pictures/Raw"
            ]
        );
        assert!(matches!(run.event(&devices()).unwrap(), Action::None));
        let event = MtpEvent::FilesListed(vec![
            file("a.JPG", MtpFileType::Image),
            file("a.DNG", MtpFileType::RawImage),
            file("a.MP4", MtpFileType::Video),
        ]);
        let Action::Request(MtpRequest::CopyFiles { files, keep_going }) =
            run.event(&event).unwrap()
        else {
            panic!("missing copy")
        };
        assert!(keep_going);
        assert_eq!(files.len(), 3);
        for (file, root) in files.iter().zip(["pictures", "raw", "videos"]) {
            assert_eq!(
                file.destination,
                std::path::Path::new(root)
                    .join("2026")
                    .join("2026-10-01 Trip")
                    .join(&file.object_id)
            );
        }
        assert!(matches!(run.event(&event).unwrap(), Action::None));
        let result = MtpCopyResult {
            copied_files: 3,
            skipped_files: 0,
            copied_bytes: 369,
            total_bytes: 369,
            errors: vec![],
        };
        assert!(matches!(
            run.event(&MtpEvent::CopyFinished(result)).unwrap(),
            Action::Finished
        ));
        assert!(matches!(run.outcome, Some(Outcome::Finished(_))));
        assert_eq!(run.fraction(), 1.0);
    }
    #[test]
    fn progress_tracks_files_speed_and_time_remaining() {
        let mut run = Run::new(&preset()).unwrap();
        let start = Instant::now();
        run.event_at(&devices(), start).unwrap();
        run.event_at(
            &MtpEvent::FilesListed(vec![
                file("a.JPG", MtpFileType::Image),
                file("b.JPG", MtpFileType::Image),
                file("c.JPG", MtpFileType::Image),
            ]),
            start,
        )
        .unwrap();
        assert_eq!((run.total_files(), run.total_bytes), (3, 369));
        assert_eq!(run.position().0, 0);
        assert!(run.remaining().is_none(), "no estimate without a sample");
        run.event_at(&progress(123), start + Duration::from_secs(2))
            .unwrap();
        let (done, current) = run.position();
        assert_eq!(done, 1);
        assert_eq!(current.unwrap().object_id, "b.JPG");
        assert!((run.speed().unwrap() - 61.5).abs() < 0.01);
        assert_eq!(run.remaining().unwrap().as_secs(), 4);
        // Old samples leave the window so the estimate follows the current speed.
        run.event_at(&progress(124), start + Duration::from_secs(60))
            .unwrap();
        run.event_at(&progress(246), start + Duration::from_secs(62))
            .unwrap();
        assert!((run.speed().unwrap() - 61.0).abs() < 0.01);
        run.stop(Outcome::Cancelled);
        assert!(!run.running());
        assert!(matches!(
            run.event(&MtpEvent::CopyFinished(MtpCopyResult {
                copied_files: 3,
                skipped_files: 0,
                copied_bytes: 369,
                total_bytes: 369,
                errors: vec![],
            }))
            .unwrap(),
            Action::None
        ));
        assert!(matches!(run.outcome, Some(Outcome::Cancelled)));
        assert_eq!(format_remaining(Duration::from_secs(200)), "3 min 20 s");
        assert_eq!(format_remaining(Duration::from_secs(3900)), "1 h 5 min");
    }
    #[test]
    fn missing_or_ambiguous_named_devices_and_flattened_collisions_fail_before_copy() {
        let mut run = Run::new(&preset()).unwrap();
        assert!(run.event(&MtpEvent::Devices(vec![])).is_err());
        assert!(
            run.event(&MtpEvent::Devices(vec![
                MtpDevice {
                    id: "one".into(),
                    name: "Phone".into()
                },
                MtpDevice {
                    id: "two".into(),
                    name: "Phone".into()
                }
            ]))
            .is_err()
        );
        run.event(&devices()).unwrap();
        let event = MtpEvent::FilesListed(vec![
            file("a.JPG", MtpFileType::Image),
            file("A.jpg", MtpFileType::Image),
        ]);
        assert!(run.event(&event).is_err());
        assert_eq!(run.phase, Phase::Files);
    }
}
