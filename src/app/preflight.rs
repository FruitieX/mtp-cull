//! Read-only import planning. Hash files only on explicit request, off the UI thread.
use super::*;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Default)]
pub(super) struct Check {
    pub acknowledged: bool,
    inputs: Option<(ImportPaths, Vec<String>)>,
    running: Option<mpsc::Receiver<Result<Report>>>,
    cancel: Arc<AtomicBool>,
    report: Option<Result<Report>>,
}
impl Drop for Check {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
struct Report {
    rows: Vec<(PathBuf, String)>,
    bytes: u64,
    existing: usize,
    conflicts: usize,
    duplicates: usize,
    unverified: usize,
    space: Vec<(PathBuf, u64, Option<u64>)>,
}

fn available(path: &Path) -> Option<u64> {
    let dir = path.ancestors().find(|p| p.is_dir())?;
    #[cfg(unix)]
    {
        let stat = rustix::fs::statvfs(dir).ok()?;
        Some(stat.f_bavail.saturating_mul(stat.f_frsize))
    }
    #[cfg(windows)]
    {
        use windows::{Win32::Storage::FileSystem::GetDiskFreeSpaceExW, core::HSTRING};
        let mut bytes = 0;
        // The directory string and output buffer live for the duration of the call.
        unsafe {
            GetDiskFreeSpaceExW(
                &HSTRING::from(dir.as_os_str()),
                Some(&mut bytes),
                None,
                None,
            )
            .ok()?;
        }
        Some(bytes)
    }
    #[cfg(not(any(windows, unix)))]
    {
        None
    }
}

fn digest(path: &Path, cancel: &AtomicBool) -> Result<blake3::Hash> {
    let mut file = std::fs::File::open(path)?;
    let mut buf = vec![0; 256 * 1024];
    let mut hash = blake3::Hasher::new();
    loop {
        color_eyre::eyre::ensure!(!cancel.load(Ordering::Relaxed), "Check cancelled");
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize())
}

fn inspect(
    assets: Vec<review::Asset>,
    dest: ImportPaths,
    deep: bool,
    cancel: &AtomicBool,
) -> Result<Report> {
    let plan = crate::imports::plan(&assets, &dest)?;
    let mut report = Report {
        rows: vec![],
        bytes: 0,
        existing: 0,
        conflicts: 0,
        duplicates: 0,
        unverified: 0,
        space: vec![],
    };
    let mut roots = HashMap::<PathBuf, u64>::new();
    let mut hashes = HashMap::new();
    let mut sizes = HashSet::new();
    for (a, path) in &plan {
        let root = path.ancestors().nth(3).unwrap();
        roots.entry(root.to_owned()).or_default();
        if deep && let Some(src) = &a.preview_path {
            hashes.insert(a.object_id.clone(), digest(src, cancel)?);
            sizes.insert(a.size);
        }
    }
    let mut copies = HashMap::new();
    if deep && !sizes.is_empty() {
        let mut dirs: Vec<_> = roots.keys().cloned().collect();
        let mut seen = HashSet::new();
        while let Some(dir) = dirs.pop() {
            if !seen.insert(dir.clone()) || !dir.try_exists()? {
                continue;
            }
            for entry in std::fs::read_dir(dir)? {
                color_eyre::eyre::ensure!(!cancel.load(Ordering::Relaxed), "Check cancelled");
                let entry = entry?;
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    dirs.push(entry.path());
                } else if kind.is_file() && sizes.contains(&entry.metadata()?.len()) {
                    let path = entry.path();
                    copies.insert(digest(&path, cancel)?, path);
                }
            }
        }
    }
    for (a, path) in plan {
        color_eyre::eyre::ensure!(!cancel.load(Ordering::Relaxed), "Check cancelled");
        let mut status = String::from("New");
        if path.try_exists()? {
            report.existing += 1;
            let meta = path.metadata()?;
            if !meta.is_file() || meta.len() != a.size {
                report.conflicts += 1;
                status = "Conflict · different size or type".into();
            } else if let Some(src) = &a.preview_path {
                let hash = match hashes.get(&a.object_id) {
                    Some(h) => *h,
                    None => digest(src, cancel)?,
                };
                if hash == digest(&path, cancel)? {
                    status = "Identical · will skip".into();
                } else {
                    report.conflicts += 1;
                    status = "Conflict · different content".into();
                }
            } else {
                status = "Exists · verify during copy".into();
                report.unverified += 1;
            }
        } else {
            report.bytes += a.size;
            *roots.get_mut(path.ancestors().nth(3).unwrap()).unwrap() += a.size;
            if let Some(hash) = hashes.get(&a.object_id) {
                if let Some(other) = copies.get(hash)
                    && Some(other) != a.preview_path.as_ref()
                {
                    status = format!("Duplicate of {} · still selected", other.display());
                    report.duplicates += 1;
                }
                copies.insert(*hash, path.clone());
            } else if deep {
                report.unverified += 1;
            }
        }
        report.rows.push((path, status));
    }
    report.space = roots
        .into_iter()
        .map(|(root, size)| {
            let free = available(&root);
            (root, size, free)
        })
        .collect();
    Ok(report)
}

impl App {
    pub(super) fn check_import(&mut self, ui: &mut egui::Ui, selected: &[String]) {
        let dest = self.destinations();
        let check = &mut self.check;
        if check
            .inputs
            .as_ref()
            .is_some_and(|(d, ids)| Some(d) != dest.as_ref().ok() || ids != selected)
        {
            *check = Check::default();
        }
        if let Some(rx) = &check.running {
            match rx.try_recv() {
                Ok(report) => {
                    check.running = None;
                    check.report = Some(report);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    check.running = None;
                    check.report = Some(Err(color_eyre::eyre::eyre!("Check stopped")));
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Checking destinations…");
                        if ui.button("Cancel check").clicked() {
                            *check = Check::default();
                        }
                    });
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                    return;
                }
            }
        }
        let mut run = None;
        ui.horizontal_wrapped(|ui|{
            if ui.button("Preview import").on_hover_text("Check paths, required space and existing files without copying.").clicked(){run=Some(false);}
            if ui.button("Find duplicates").on_hover_text("Compare BLAKE3 hashes of available originals against all matching sizes under the selected destination roots. May take time on network drives.").clicked(){run=Some(true);}
        });
        if let Some(deep) = run {
            *check = Check::default();
            match dest {
                Ok(dest) => {
                    check.inputs = Some((dest.clone(), selected.to_vec()));
                    let (tx, rx) = mpsc::channel();
                    let cancel = check.cancel.clone();
                    let assets = self
                        .session
                        .iter()
                        .flat_map(|s| &s.shots)
                        .flat_map(|s| &s.assets)
                        .filter(|a| selected.contains(&a.id))
                        .cloned()
                        .collect();
                    check.running = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(inspect(assets, dest, deep, &cancel));
                    });
                    ui.ctx().request_repaint();
                }
                Err(e) => check.report = Some(Err(e)),
            }
        }
        match &check.report {
            Some(Ok(r)) => {
                ui.strong(format!(
                    "{} new · {:.1} MiB · {} existing · {} duplicates · {} conflicts",
                    r.rows.len() - r.existing,
                    r.bytes as f64 / 1048576.,
                    r.existing,
                    r.duplicates,
                    r.conflicts
                ));
                if r.unverified > 0 {
                    ui.weak(format!(
                        "{} camera originals unavailable for comparison",
                        r.unverified
                    ));
                }
                for (root, required, free) in &r.space {
                    let color = if free.is_some_and(|n| n < *required) {
                        theme::REJECT
                    } else {
                        theme::TEXT
                    };
                    ui.colored_label(
                        color,
                        format!(
                            "{} · {:.1} MiB required · {} free",
                            root.display(),
                            *required as f64 / 1048576.,
                            free.map_or("unknown".to_owned(), |n| format!(
                                "{:.1} GiB",
                                n as f64 / 1073741824.
                            ))
                        ),
                    );
                }
                egui::ScrollArea::vertical().max_height(130.).show_rows(
                    ui,
                    20.,
                    r.rows.len(),
                    |ui, range| {
                        for i in range {
                            let (path, status) = &r.rows[i];
                            let text = format!("{status} · {}", path.display());
                            ui.add(egui::Label::new(&text).truncate())
                                .on_hover_text(text);
                        }
                    },
                );
            }
            Some(Err(e)) => {
                ui.colored_label(theme::REJECT, format!("{e:#}"));
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dry_run_finds_renamed_duplicates_and_same_size_conflicts_without_writing() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("source");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a.jpg"), b"image").unwrap();
        let session = review::scan_local(src, None, &PairingRule::default()).unwrap();
        let dest = root.path().join("library");
        let run = |deep| {
            inspect(
                session.shots[0].assets.clone(),
                ImportPaths {
                    pictures: Some(dest.clone()),
                    raw: None,
                    videos: None,
                    date: "2026-01-02".parse().unwrap(),
                    album_name: None,
                },
                deep,
                &AtomicBool::new(false),
            )
            .unwrap()
        };
        let first = run(false);
        assert!(!dest.exists());
        let target = &first.rows[0].0;
        std::fs::create_dir_all(dest.join("old")).unwrap();
        std::fs::write(dest.join("old/renamed.jpg"), b"image").unwrap();
        assert_eq!(run(true).duplicates, 1);
        assert!(!target.exists());
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, b"other").unwrap();
        assert_eq!(run(false).conflicts, 1);
        assert_eq!(std::fs::read(target).unwrap(), b"other");
    }
}
