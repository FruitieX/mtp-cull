use crate::mtp_worker::{MtpMediaKind, PairingRule, RemoteSession, classify_media_name};
use color_eyre::eyre::{Result, WrapErr};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Decision {
    #[default]
    Unreviewed,
    Reject,
    Keep,
}
impl Decision {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unreviewed => "Unreviewed",
            Self::Reject => "Reject",
            Self::Keep => "Keep",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Jpeg,
    Raw,
    Video,
    Other,
}
impl From<MtpMediaKind> for Kind {
    fn from(kind: MtpMediaKind) -> Self {
        match kind {
            MtpMediaKind::Jpeg => Self::Jpeg,
            MtpMediaKind::Raw => Self::Raw,
            MtpMediaKind::Video => Self::Video,
            MtpMediaKind::Heif => Self::Other,
        }
    }
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::Raw => "RAW",
            Self::Video => "Video",
            Self::Other => "Other",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Asset {
    pub id: String,
    pub key: String,
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub path: Option<PathBuf>,
    pub decision: Decision,
    pub ai: Option<AiChoice>,
}
#[derive(Clone, Debug)]
pub struct Shot {
    pub duration_ms: Option<u64>,
    pub protected: bool,
    pub video_thumbnail: Option<PathBuf>,
    pub id: String,
    pub name: String,
    pub assets: Vec<Asset>,
}
impl Shot {
    pub fn review_kind(&self, filter: Option<Kind>) -> Kind {
        filter.unwrap_or_else(|| {
            if self.has(Kind::Jpeg) {
                Kind::Jpeg
            } else {
                self.assets.first().map_or(Kind::Other, |a| a.kind)
            }
        })
    }
    /// Only JPEG companions are eligible for burst analysis and AI culling.
    pub fn preview(&self) -> Option<&Path> {
        self.assets
            .iter()
            .find(|a| a.kind == Kind::Jpeg)
            .and_then(|a| a.path.as_deref())
    }
    pub fn display_preview(&self) -> Option<&Path> {
        self.preview().or(self.video_thumbnail.as_deref())
    }
    pub fn conflict(&self) -> bool {
        [Kind::Jpeg, Kind::Raw]
            .iter()
            .any(|kind| self.assets.iter().filter(|a| a.kind == *kind).count() > 1)
    }
    pub fn has(&self, kind: Kind) -> bool {
        self.assets.iter().any(|a| a.kind == kind)
    }
    fn effective_kind(&self, kind: Kind, linked: bool) -> Kind {
        if linked && kind == Kind::Raw && self.has(Kind::Jpeg) {
            Kind::Jpeg
        } else {
            kind
        }
    }
    pub fn review_asset(&self, filter: Option<Kind>, linked: bool) -> Option<&Asset> {
        let kind = self.effective_kind(self.review_kind(filter), linked);
        self.assets.iter().find(|a| a.kind == kind)
    }
    pub fn decision(&self, kind: Kind, linked: bool) -> Decision {
        let kind = self.effective_kind(kind, linked);
        self.assets
            .iter()
            .find(|a| a.kind == kind)
            .map_or(Decision::Unreviewed, |a| a.decision)
    }
}

#[derive(Clone, Debug)]
pub enum Source {
    Local {
        root: PathBuf,
        raw: Option<PathBuf>,
    },
    Mtp {
        device: String,
        folders: Vec<String>,
    },
}
#[derive(Clone, Debug)]
pub struct Session {
    pub id: String,
    pub source: Source,
    pub shots: Vec<Shot>,
}
impl Session {
    pub fn from_remote(remote: RemoteSession) -> Self {
        let id = identity(&format!(
            "mtp\0{}\0{}",
            remote.device_id,
            remote.folder_key()
        ));
        let shots = remote
            .shots
            .into_iter()
            .map(|s| Shot {
                duration_ms: None,
                protected: s.assets.iter().any(|a| a.protected),
                video_thumbnail: None,
                id: s.id,
                name: s.stem,
                assets: s
                    .assets
                    .into_iter()
                    .map(|a| Asset {
                        id: a.object_id,
                        key: a.cache_key,
                        name: a.name,
                        kind: a.kind.into(),
                        size: a.size,
                        path: a.preview_path,
                        // Saved decisions restored later override these initial choices.
                        ai: None,
                        decision: if a.kind == MtpMediaKind::Video || a.protected {
                            Decision::Keep
                        } else {
                            Decision::Unreviewed
                        },
                    })
                    .collect(),
            })
            .collect();
        Self {
            id,
            source: Source::Mtp {
                device: remote.device_id,
                folders: remote.source_folder_ids,
            },
            shots,
        }
    }
    pub fn selected_ids(&self, settings: &Settings) -> Vec<String> {
        self.shots
            .iter()
            .filter(|shot| !shot.conflict())
            .flat_map(|shot| {
                shot.assets
                    .iter()
                    .filter(move |a| {
                        if a.kind == Kind::Video {
                            return settings.include_videos && a.decision == Decision::Keep;
                        }
                        shot.decision(a.kind, settings.link_raw) == Decision::Keep
                    })
                    .map(|a| a.id.clone())
            })
            .collect()
    }
    pub fn selections(&self) -> HashMap<String, Decision> {
        self.shots
            .iter()
            .flat_map(|s| s.assets.iter().map(|a| (a.key.clone(), a.decision)))
            .collect()
    }
    pub fn scores(&self) -> HashMap<String, AiChoice> {
        self.shots
            .iter()
            .flat_map(|s| &s.assets)
            .filter(|a| !a.key.starts_with("ephemeral-"))
            .filter_map(|a| Some((a.key.clone(), a.ai.clone()?)))
            .collect()
    }
    pub fn restore(
        &mut self,
        decisions: &HashMap<String, Decision>,
        scores: &HashMap<String, AiChoice>,
    ) {
        for asset in self.shots.iter_mut().flat_map(|s| &mut s.assets) {
            if let Some(decision) = decisions.get(&asset.key) {
                asset.decision = *decision;
                asset.ai = scores.get(&asset.key).cloned().filter(|c| {
                    !asset.key.starts_with("ephemeral-") && (c.manual || c.decision() == *decision)
                });
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub ai: crate::ai::Config,
    pub ai_options: crate::ai::Options,
    pub colourblind: bool,
    pub link_raw: bool,
    pub include_videos: bool,
    pub confirm_unreviewed: bool,
    pub auto_advance: bool,
    pub group_bursts: bool,
    pub burst_window_ms: i64,
    pub burst_distance: u32,
    pub cpu_cache_mib: usize,
    pub gpu_cache_mib: usize,
    pub disk_cache_gib: u64,
    pub reel_grid: bool,
    pub reel_position: crate::reel::Position,
    pub reel_width: f32,
    pub reel_height: f32,
    pub reel_thumbnail_size: f32,
    pub reel_scroll_speed: f32,
    pub sampling: crate::viewer::Sampling,
    pub shortcut_defaults_version: u8,
    pub picture_root: String,
    pub raw_root: String,
    pub video_root: String,
    pub album: String,
    /// Regular expression deriving the JPEG/RAW pairing key from a file stem.
    pub pairing_pattern: String,
    pub bindings: BTreeMap<String, String>,
    pub recent_sources: Vec<crate::recent_sources::RecentSource>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            ai: Default::default(),
            ai_options: Default::default(),
            colourblind: false,
            link_raw: true,
            include_videos: true,
            confirm_unreviewed: false,
            auto_advance: false,
            group_bursts: false,
            burst_window_ms: 2000,
            burst_distance: 8,
            cpu_cache_mib: 8192,
            gpu_cache_mib: 512,
            disk_cache_gib: 32,
            reel_grid: false,
            reel_position: crate::reel::Position::Bottom,
            reel_width: 300.0,
            reel_height: 181.0,
            reel_thumbnail_size: 160.0,
            reel_scroll_speed: 2.0,
            sampling: crate::viewer::Sampling::default(),
            shortcut_defaults_version: 1,
            picture_root: String::new(),
            raw_root: String::new(),
            video_root: String::new(),
            album: String::new(),
            pairing_pattern: crate::mtp_worker::DEFAULT_PAIRING_PATTERN.to_owned(),
            bindings: BTreeMap::new(),
            recent_sources: Vec::new(),
        }
    }
}

pub fn identity(value: &str) -> String {
    blake3::hash(value.as_bytes()).to_hex().to_string()
}
pub fn local_identity(path: &Path, metadata: &std::fs::Metadata) -> String {
    let stamp = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    identity(&format!("{}\0{}\0{stamp}", path.display(), metadata.len()))
}

pub fn scan_local(root: PathBuf, raw: Option<PathBuf>, pairing: &PairingRule) -> Result<Session> {
    let root = root
        .canonicalize()
        .wrap_err("could not open source folder")?;
    let raw = raw.map(|p| p.canonicalize()).transpose()?;
    let id = identity(&format!(
        "local\0{}\0{}",
        root.display(),
        raw.as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    ));
    let mut groups: BTreeMap<String, Shot> = BTreeMap::new();
    let mut pending = vec![(root.clone(), root.clone())];
    if let Some(raw) = &raw
        && raw != &root
    {
        pending.push((raw.clone(), raw.clone()));
    }
    while let Some((dir, base)) = pending.pop() {
        for entry in
            std::fs::read_dir(&dir).wrap_err_with(|| format!("could not read {}", dir.display()))?
        {
            let entry = entry?;
            let metadata = entry.metadata()?;
            if entry.file_type()?.is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                pending.push((entry.path(), base.clone()));
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some((stem, kind)) = classify_media_name(&name) else {
                continue;
            };
            let relative = dir.strip_prefix(&base).unwrap_or(&dir);
            let stem = pairing.key(&stem).to_owned();
            let group = format!("{}\0{stem}", relative.display());
            let shot_id = identity(&format!("{id}\0{group}"));
            let path = entry.path();
            let asset_id = local_identity(&path, &metadata);
            groups
                .entry(group)
                .or_insert_with(|| Shot {
                    duration_ms: None,
                    protected: false,
                    video_thumbnail: None,
                    id: shot_id,
                    name: stem,
                    assets: Vec::new(),
                })
                .assets
                .push(Asset {
                    key: asset_id.clone(),
                    id: asset_id,
                    name,
                    kind: kind.into(),
                    size: metadata.len(),
                    path: Some(path),
                    ai: None,
                    decision: if kind == MtpMediaKind::Video {
                        Decision::Keep
                    } else {
                        Decision::Unreviewed
                    },
                });
        }
    }
    Ok(Session {
        id,
        source: Source::Local { root, raw },
        shots: groups.into_values().collect(),
    })
}

/// A model suggestion belongs to the same asset as its review decision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AiChoice {
    pub rating: crate::ai::Rating,
    pub manual: bool,
    pub minimum: u8,
}

impl AiChoice {
    pub fn decision(&self) -> Decision {
        if self.rating.confidence >= self.minimum {
            self.rating.decision
        } else {
            Decision::Unreviewed
        }
    }
}
type State = (Decision, Option<AiChoice>);
type Change = (String, State, State);
#[derive(Default)]
pub struct History {
    undo: Vec<Vec<Change>>,
    pub revision: u64,
    redo: Vec<Vec<Change>>,
    // The first and most recent values for each asset in one slider gesture.
    pending: HashMap<String, (State, State)>,
}
impl History {
    pub fn apply(
        &mut self,
        session: &mut Session,
        indices: &[usize],
        kind: Option<Kind>,
        linked: bool,
        decision: Decision,
    ) {
        for &index in indices {
            if let Some(shot) = session.shots.get_mut(index) {
                let target = shot.effective_kind(shot.review_kind(kind), linked);
                for asset in shot.assets.iter_mut().filter(|a| a.kind == target) {
                    let ai = asset.ai.clone().map(|c| AiChoice { manual: true, ..c });
                    self.update(asset, (decision, ai));
                }
            }
        }
        self.finish();
    }
    pub fn apply_batch(
        &mut self,
        session: &mut Session,
        decisions: impl IntoIterator<Item = (usize, State)>,
        kind: Option<Kind>,
        linked: bool,
    ) {
        for (index, state) in decisions {
            if let Some(shot) = session.shots.get_mut(index) {
                let target = shot.effective_kind(shot.review_kind(kind), linked);
                for asset in shot.assets.iter_mut().filter(|a| a.kind == target) {
                    self.update(asset, state.clone());
                }
            }
        }
        self.finish();
    }

    fn update(&mut self, asset: &mut Asset, after: State) {
        let before = (asset.decision, asset.ai.clone());
        if before != after {
            self.pending
                .entry(asset.id.clone())
                .and_modify(|pair| pair.1 = after.clone())
                .or_insert_with(|| (before, after.clone()));
            (asset.decision, asset.ai) = after;
        }
    }

    pub fn adjust(
        &mut self,
        session: &mut Session,
        indices: impl Iterator<Item = usize>,
        kind: Option<Kind>,
        linked: bool,
        minimum: u8,
    ) {
        for index in indices {
            let shot = &mut session.shots[index];
            let target = shot.effective_kind(shot.review_kind(kind), linked);
            for asset in shot.assets.iter_mut().filter(|a| a.kind == target) {
                if let Some(mut choice) = asset.ai.clone().filter(|c| !c.manual) {
                    choice.minimum = minimum;
                    self.update(asset, (choice.decision(), Some(choice)));
                }
            }
        }
    }
    pub fn adjusting(&self) -> bool {
        !self.pending.is_empty()
    }
    pub fn finish(&mut self) {
        let changes: Vec<_> = self
            .pending
            .drain()
            .filter(|(_, (a, b))| a != b)
            .map(|(id, (a, b))| (id, a, b))
            .collect();
        if !changes.is_empty() {
            self.revision += 1;
            self.undo.push(changes);
            self.redo.clear();
        }
    }
    pub fn merge_scan(&mut self, previous: Option<u64>) {
        if previous == self.revision.checked_sub(1) && self.undo.len() >= 2 {
            let next = self.undo.pop().unwrap();
            self.undo.last_mut().unwrap().extend(next);
        }
    }
    pub fn entries(&self) -> impl Iterator<Item = String> + '_ {
        self.undo.iter().rev().map(|changes| {
            let (_, before, after) = &changes[0];
            let label = match (&before.1, &after.1) {
                (Some(a), Some(b)) if a.minimum != b.minimum && a.rating == b.rating => {
                    "AI confidence"
                }
                (_, Some(b)) if !b.manual => "AI scores",
                _ => after.0.label(),
            };
            format!("{label} · {} files", changes.len())
        })
    }
    pub fn undo(&mut self, session: &mut Session) {
        if let Some(changes) = self.undo.pop() {
            replay(session, &changes, false);
            self.revision += 1;
            self.redo.push(changes);
        }
    }
    pub fn redo(&mut self, session: &mut Session) {
        if let Some(changes) = self.redo.pop() {
            replay(session, &changes, true);
            self.revision += 1;
            self.undo.push(changes);
        }
    }
}
fn replay(session: &mut Session, changes: &[Change], forward: bool) {
    let changes: HashMap<_, _> = changes
        .iter()
        .map(|(id, before, after)| (id, if forward { after } else { before }))
        .collect();
    for asset in session.shots.iter_mut().flat_map(|s| &mut s.assets) {
        if let Some(decision) = changes.get(&asset.id) {
            (asset.decision, asset.ai) = (*decision).clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_thumbnail_never_replaces_the_video_or_becomes_an_ai_input() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("clip.MOV"), b"fixture").unwrap();
        let mut session = scan_local(dir.path().to_owned(), None, &PairingRule::default()).unwrap();
        let shot = &mut session.shots[0];
        shot.video_thumbnail = Some("thumb.jpg".into());
        assert!(shot.preview().is_none());
        assert_eq!(shot.display_preview(), Some(Path::new("thumb.jpg")));
        assert!(shot.assets[0].path.as_ref().unwrap().ends_with("clip.MOV"));
    }

    #[test]
    fn all_media_decisions_include_raw_only_and_video_and_bulk_undo() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.JPG", "a.RAF", "b.RAF", "clip.MOV"] {
            std::fs::write(dir.path().join(name), b"fixture").unwrap();
        }
        let mut session = scan_local(dir.path().to_owned(), None, &PairingRule::default()).unwrap();
        let indices = (0..session.shots.len()).collect::<Vec<_>>();
        let mut history = History::default();
        history.apply(
            &mut session,
            &indices,
            Some(Kind::Video),
            true,
            Decision::Reject,
        );
        history.apply(&mut session, &indices, None, true, Decision::Keep);
        assert_eq!(session.selected_ids(&Settings::default()).len(), 4);
        history.undo(&mut session);
        assert!(session.selected_ids(&Settings::default()).is_empty());
    }
    #[test]
    fn metadata_index_handles_five_hundred_pairs_without_decoding() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..500 {
            for ext in ["JPG", "RAF"] {
                std::fs::write(
                    dir.path().join(format!("DSCF{i:04}.{ext}")),
                    b"not an image",
                )
                .unwrap();
            }
        }
        let session = scan_local(dir.path().to_owned(), None, &PairingRule::default()).unwrap();
        assert_eq!(session.shots.len(), 500);
        assert!(
            session
                .shots
                .iter()
                .all(|s| s.has(Kind::Jpeg) && s.has(Kind::Raw) && !s.conflict())
        );
    }
    #[test]
    fn linking_filters_and_undo_preserve_independent_choices() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.JPG", "a.RAF", "clip.MOV"] {
            std::fs::write(dir.path().join(name), b"bytes").unwrap();
        }
        let mut session = scan_local(dir.path().to_owned(), None, &PairingRule::default()).unwrap();
        let index = session
            .shots
            .iter()
            .position(|s| s.has(Kind::Jpeg))
            .unwrap();
        let mut history = History::default();
        history.apply(
            &mut session,
            &[index],
            Some(Kind::Raw),
            false,
            Decision::Reject,
        );
        history.apply(
            &mut session,
            &[index],
            Some(Kind::Jpeg),
            true,
            Decision::Keep,
        );
        let mut settings = Settings::default();
        assert_eq!(session.selected_ids(&settings).len(), 3);
        settings.link_raw = false;
        assert_eq!(session.selected_ids(&settings).len(), 2);
        history.undo(&mut session);
        assert_eq!(session.selected_ids(&settings).len(), 1);
        history.redo(&mut session);
        assert_eq!(session.selected_ids(&settings).len(), 2);
    }
    #[test]
    fn separate_raw_folder_pairs_suffixed_names_with_the_default_pattern() {
        let jpeg = tempfile::tempdir().unwrap();
        let raw = tempfile::tempdir().unwrap();
        std::fs::write(jpeg.path().join("PXL_1.RAW-01.COVER.jpg"), b"jpeg").unwrap();
        std::fs::write(raw.path().join("PXL_1.RAW-02.ORIGINAL.dng"), b"raw").unwrap();
        let rule = PairingRule::new(crate::mtp_worker::DEFAULT_PAIRING_PATTERN).unwrap();
        let session =
            scan_local(jpeg.path().to_owned(), Some(raw.path().to_owned()), &rule).unwrap();
        assert_eq!(session.shots.len(), 1);
        assert_eq!(session.shots[0].name, "PXL_1");
        assert!(session.shots[0].has(Kind::Jpeg) && session.shots[0].has(Kind::Raw));
        let exact = scan_local(
            jpeg.path().to_owned(),
            Some(raw.path().to_owned()),
            &PairingRule::default(),
        )
        .unwrap();
        assert_eq!(exact.shots.len(), 2);
    }
    #[test]
    fn repeated_stems_in_different_folders_are_not_paired() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("one")).unwrap();
        std::fs::create_dir(dir.path().join("two")).unwrap();
        std::fs::write(dir.path().join("one/a.JPG"), b"jpeg").unwrap();
        std::fs::write(dir.path().join("two/a.RAF"), b"raw").unwrap();
        let session = scan_local(dir.path().to_owned(), None, &PairingRule::default()).unwrap();
        assert_eq!(session.shots.len(), 2);
    }
}
