mod actions;
mod ai_dialog;
mod dialogs;
mod import_dialog;
mod playback;
mod preflight;
mod sources;
mod tasks;
mod toolbar;
mod workspace;
use crate::image_cache::{ImageCache, Key};
use crate::import_presets::{self, ImportPreset};
use crate::imports::{ImportOperation, ImportUpdate};
use crate::mtp_worker::{
    ImportPaths, MtpDevice, MtpEvent, MtpRequest, MtpWorker, PairingRule, SourceFolder,
};
use crate::quick_import;
use crate::recent_sources::{self, RecentSource};
use crate::reel::Position;
use crate::review::{self, Decision, History, Kind, Session, Settings, Source};
use crate::review_commands::{self, COMMANDS, Command};
use crate::review_store::{SavedReview, Store};
use crate::theme;
use crate::viewer::{Canvas, Mode, ViewImage};
use chrono::{Local, NaiveDate};
use color_eyre::eyre::Result;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{atomic::Ordering, mpsc};
use std::time::{Duration, Instant};

pub fn init(args: &crate::cli::UiArgs) -> Result<()> {
    let initial = args.source.as_ref().map(|source| {
        (
            PathBuf::from(source),
            args.raw_source.as_ref().map(PathBuf::from),
        )
    });
    let viewport = egui::ViewportBuilder::default()
        .with_icon(egui::IconData {
            rgba: include_bytes!("../assets/icon.rgba").to_vec(),
            width: 64,
            height: 64,
        })
        .with_title("mtp-cull · Camera review")
        .with_maximized(true);
    #[cfg(feature = "ui-smoke")]
    let viewport = if std::env::var_os("MTP_CULL_SMOKE_DIR").is_some() {
        let size = std::env::var("MTP_CULL_SMOKE_SIZE")
            .ok()
            .and_then(|value| {
                let (width, height) = value.split_once('x')?;
                Some(egui::vec2(width.parse().ok()?, height.parse().ok()?))
            })
            .filter(|size| size.x >= 640.0 && size.y >= 480.0)
            .unwrap_or(egui::vec2(2560.0, 1440.0));
        viewport.with_maximized(false).with_inner_size(size)
    } else {
        viewport
    };
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "mtp-cull",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            let mut app = App::new()?;
            if let Some(state) = &cc.wgpu_render_state {
                app.canvas.set_gpu(state.clone());
            }
            if let Some((root, raw)) = initial {
                let (sender, receiver) = mpsc::channel();
                app.loader = Some(receiver);
                let pattern = app.settings.pairing_pattern.clone();
                std::thread::spawn(move || {
                    let _ = sender.send(scan_local(root, raw, &pattern));
                });
            }
            Ok(Box::new(app))
        }),
    )?;
    Ok(())
}

fn scan_local(
    root: PathBuf,
    raw: Option<PathBuf>,
    pairing_pattern: &str,
) -> std::result::Result<Session, String> {
    PairingRule::new(pairing_pattern)
        .and_then(|rule| review::scan_local(root, raw, &rule))
        .map_err(|e| format!("{e:#}"))
}

#[path = "filmstrip.rs"]
mod filmstrip;

struct App {
    tasks: tasks::Tasks,
    playback: playback::Playback,
    check: preflight::Check,
    workspace: workspace::Workspace,
    #[cfg(feature = "ui-smoke")]
    smoke: Option<smoke::Smoke>,
    store: Store,
    settings: Settings,
    draft_settings: Settings,
    session: Option<Session>,
    history: History,
    cache: ImageCache,
    canvas: Canvas,
    selected: usize,
    reel_selection: crate::reel::Selection,
    reel_follow: bool,
    reel_viewport: egui::Rect,
    reel_clip: egui::Rect,
    reel_layout: Option<(usize, egui::Vec2)>,
    #[cfg(feature = "ui-smoke")]
    reel_cells: Vec<(usize, egui::Rect)>,
    #[cfg(feature = "ui-smoke")]
    reel_previews: Vec<(usize, Key)>,
    #[cfg(feature = "ui-smoke")]
    reel_menu_items: Vec<(Command, egui::Rect)>,
    #[cfg(feature = "ui-smoke")]
    reel_panel_bounds: egui::Rect,
    #[cfg(feature = "ui-smoke")]
    reel_size_slider: egui::Rect,
    pinned: Option<usize>,
    media_filter: Option<Kind>,
    decision_filter: Option<Decision>,
    visible: Vec<usize>,
    demands: Vec<(Key, u8)>,
    thumbnails: HashMap<Key, egui::TextureHandle>,
    thumbnail_ticks: HashMap<Key, u64>,
    thumbnail_tick: u64,
    features: HashMap<PathBuf, crate::bursts::Feature>,
    burst_groups: HashMap<usize, u32>,
    bursts_dirty: bool,
    loader: Option<mpsc::Receiver<std::result::Result<Session, String>>>,
    import: Option<ImportOperation>,
    worker: Option<MtpWorker>,
    devices: Vec<MtpDevice>,
    folders: Vec<SourceFolder>,
    device: Option<String>,
    /// Camera folders chosen for review, in selection order.
    selected_folders: Vec<String>,
    mtp_pending: HashSet<String>,
    preview_failures: HashSet<String>,
    staging_request: Option<(Vec<String>, bool, u64)>,
    staging_paused: bool,
    staging_active: bool,
    staging_text: String,
    camera_progress: f32,
    camera_busy: bool,
    camera_picker: bool,
    pending_camera: Option<(RecentSource, bool)>,
    presets_path: PathBuf,
    presets: Vec<ImportPreset>,
    presets_open: bool,
    preset_from_review: bool,
    preset_edit: Option<(Option<usize>, ImportPreset)>,
    preset_error: Option<String>,
    quick_import: Option<quick_import::Run>,
    taskbar: crate::taskbar::Taskbar,
    include_scored: bool,
    ai_setup: Option<crate::ai::Options>,
    ai_scan: Option<ai_dialog::Scan>,
    api_key: String,
    draft_api_key: String,
    settings_open: bool,
    settings_tab: u8,
    import_open: bool,
    #[cfg(feature = "ui-smoke")]
    import_area: Option<(egui::Rect, egui::LayerId)>,
    #[cfg(feature = "ui-smoke")]
    import_ui_state: (bool, bool),
    help_open: bool,
    palette_open: bool,
    palette_query: String,
    palette_selection: usize,
    palette_focus: bool,
    date: String,
    message: Option<String>,
    error: Option<String>,
    last_direction: isize,
    frame_ms: f64,
}
impl App {
    fn new() -> Result<Self> {
        let mut app = Self::with_store(Store::open()?, import_presets::config_path()?)?;
        // Never forward a launcher-provided key to a different saved endpoint.
        if let Ok(endpoint) = std::env::var("MTP_CULL_AI_ENDPOINT") {
            let config = &mut app.settings.ai;
            if config.endpoint.is_empty() {
                config.endpoint = endpoint.clone();
                config.model = std::env::var("MTP_CULL_AI_MODEL").unwrap_or_default();
            }
            if config.saved_key.is_none() && config.endpoint == endpoint && config.url().is_ok() {
                app.api_key = std::env::var("MTP_CULL_AI_KEY").unwrap_or_default();
            }
        }
        Ok(app)
    }
    fn with_store(store: Store, presets_path: PathBuf) -> Result<Self> {
        let settings = store.settings()?;
        let cache = ImageCache::new(settings.cpu_cache_mib * 1024 * 1024);
        let (presets, preset_error) = match import_presets::load(&presets_path) {
            Ok(presets) => (presets, None),
            Err(error) => (Vec::new(), Some(format!("{error:#}"))),
        };
        Ok(Self {
            playback: Default::default(),
            tasks: Default::default(),
            check: Default::default(),
            #[cfg(feature = "ui-smoke")]
            smoke: smoke::Smoke::from_environment()?,
            workspace: Default::default(),
            store,
            api_key: settings.ai.saved_key.clone().unwrap_or_default(),
            draft_settings: settings.clone(),
            settings,
            session: None,
            history: History::default(),
            cache,
            canvas: Canvas::default(),
            selected: 0,
            reel_selection: crate::reel::Selection::default(),
            reel_follow: true,
            reel_viewport: egui::Rect::NOTHING,
            reel_clip: egui::Rect::NOTHING,
            reel_layout: None,
            #[cfg(feature = "ui-smoke")]
            reel_cells: Vec::new(),
            #[cfg(feature = "ui-smoke")]
            reel_previews: Vec::new(),
            #[cfg(feature = "ui-smoke")]
            reel_menu_items: Vec::new(),
            #[cfg(feature = "ui-smoke")]
            reel_panel_bounds: egui::Rect::NOTHING,
            #[cfg(feature = "ui-smoke")]
            reel_size_slider: egui::Rect::NOTHING,
            pinned: None,
            media_filter: Some(Kind::Jpeg),
            decision_filter: None,
            visible: Vec::new(),
            demands: Vec::new(),
            thumbnails: HashMap::new(),
            thumbnail_ticks: HashMap::new(),
            thumbnail_tick: 0,
            features: HashMap::new(),
            burst_groups: HashMap::new(),
            bursts_dirty: true,
            loader: None,
            import: None,
            worker: None,
            devices: Vec::new(),
            folders: Vec::new(),
            device: None,
            selected_folders: Vec::new(),
            mtp_pending: HashSet::new(),
            preview_failures: HashSet::new(),
            staging_request: None,
            staging_paused: false,
            staging_active: false,
            staging_text: String::new(),
            camera_progress: 0.0,
            camera_busy: false,
            camera_picker: false,
            pending_camera: None,
            presets_path,
            presets,
            presets_open: false,
            preset_from_review: false,
            preset_edit: None,
            preset_error,
            quick_import: None,
            taskbar: Default::default(),
            include_scored: false,
            ai_setup: None,
            ai_scan: None,
            draft_api_key: String::new(),
            settings_open: false,
            settings_tab: 0,
            import_open: false,
            #[cfg(feature = "ui-smoke")]
            import_area: None,
            #[cfg(feature = "ui-smoke")]
            import_ui_state: (false, false),
            help_open: false,
            palette_open: false,
            palette_query: String::new(),
            palette_selection: 0,
            palette_focus: false,
            date: Local::now().date_naive().to_string(),
            message: None,
            error: None,
            last_direction: 1,
            frame_ms: 0.0,
        })
    }
    fn save(&self) {
        self.store.save_settings(&self.settings);
        if let Some(session) = &self.session {
            let key = |index: usize| {
                session
                    .shots
                    .get(index)
                    .and_then(|s| {
                        s.assets
                            .iter()
                            .find(|a| a.kind == Kind::Jpeg)
                            .or_else(|| s.assets.first())
                    })
                    .map(|a| a.key.clone())
            };
            self.store.save_review(
                &session.id,
                SavedReview {
                    decisions: session.selections(),
                    scores: session.scores(),
                    selected: key(self.selected),
                    pinned: self.pinned.and_then(key),
                    center: Some([self.canvas.viewport.center.x, self.canvas.viewport.center.y]),
                    zoom: self.canvas.viewport.zoom,
                    alignment: [
                        self.canvas.viewport.alignment.x,
                        self.canvas.viewport.alignment.y,
                    ],
                    mode: self.canvas.mode.label().into(),
                    threshold: self.canvas.threshold,
                    opacity: self.canvas.opacity,
                },
            );
        }
    }
    fn install(&mut self, mut session: Session) {
        let mut reconciliation = String::new();
        let carried = self
            .session
            .as_ref()
            .filter(|old| {
                old.id != session.id
                    && matches!(
                        (&old.source, &session.source),
                        (Source::Local { root: a, .. }, Source::Local { root: b, .. }) if a == b
                    )
            })
            .map(|s| (s.selections(), s.scores()));
        let mut saved = None;
        match self.store.review(&session.id) {
            Ok(review) => {
                let decisions = &review.decisions;
                let current = session.selections();
                let missing = decisions
                    .keys()
                    .filter(|key| !current.contains_key(*key))
                    .count();
                session.restore(decisions, &review.scores);
                if missing > 0 {
                    reconciliation = format!(
                        " {missing} previous asset records could not be matched; review changed files again."
                    );
                }
                saved = Some(review);
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        if let Some((decisions, scores)) = carried {
            session.restore(&decisions, &scores);
        }
        self.remember_source(&session.source);
        self.ai_setup = None;
        self.ai_scan = None;
        self.playback = Default::default();
        self.playback.local_previews(&session);
        self.session = Some(session);
        self.selected = 0;
        self.reel_selection = crate::reel::Selection::default();
        self.reel_follow = true;
        self.pinned = None;
        self.workspace = workspace::Workspace {
            fullscreen: self.workspace.fullscreen,
            ..Default::default()
        };
        self.history = History::default();
        self.cache.clear();
        self.canvas.reset();
        if let Some(saved) = saved {
            let session = self.session.as_ref().unwrap();
            let index = |key: &Option<String>| {
                key.as_ref().and_then(|key| {
                    session
                        .shots
                        .iter()
                        .position(|s| s.assets.iter().any(|a| a.key == *key))
                })
            };
            self.selected = index(&saved.selected).unwrap_or(0);
            self.pinned = index(&saved.pinned);
            if let Some(center) = saved.center {
                self.canvas.viewport.center = egui::vec2(center[0], center[1]);
            }
            self.canvas.viewport.zoom = saved.zoom;
            self.canvas.viewport.alignment = egui::vec2(saved.alignment[0], saved.alignment[1]);
            self.canvas.mode = match saved.mode.as_str() {
                "Side by side" => Mode::SideBySide,
                "Vertical wipe" => Mode::Wipe,
                _ => Mode::Single,
            };
            if saved.threshold > 0 {
                self.canvas.threshold = saved.threshold;
                self.canvas.opacity = saved.opacity;
            }
        }
        self.thumbnails.clear();
        self.thumbnail_ticks.clear();
        self.features.clear();
        self.burst_groups.clear();
        self.mtp_pending.clear();
        self.preview_failures.clear();
        self.staging_request = None;
        self.staging_paused = false;
        self.refresh_visible();
        let ephemeral = self
            .session
            .as_ref()
            .unwrap()
            .shots
            .iter()
            .flat_map(|s| &s.assets)
            .filter(|a| a.key.starts_with("ephemeral-"))
            .count();
        if ephemeral > 0 {
            reconciliation.push_str(" Camera timestamps are unavailable for some files; their decisions will require review on reconnect.");
        }
        self.message = (!reconciliation.is_empty()).then_some(reconciliation);
    }
    fn refresh_visible(&mut self) {
        let previous = self.selected;
        self.visible = self
            .session
            .as_ref()
            .map(|session| {
                session
                    .shots
                    .iter()
                    .enumerate()
                    .filter(|(_, shot)| {
                        self.queue_matches(shot)
                            && self.media_filter.is_none_or(|kind| shot.has(kind))
                            && self.decision_filter.is_none_or(|decision| {
                                shot.decision(
                                    shot.review_kind(self.media_filter),
                                    self.settings.link_raw,
                                ) == decision
                            })
                    })
                    .map(|(i, _)| i)
                    .collect()
            })
            .unwrap_or_default();
        let next = self
            .visible
            .iter()
            .copied()
            .find(|&i| i >= previous)
            .or_else(|| self.visible.last().copied());
        self.arrange_bursts();
        if let Some(next) = next
            && !self.visible.contains(&previous)
        {
            let group = self.burst_groups.get(&next);
            self.selected = self
                .visible
                .iter()
                .copied()
                .find(|i| *i == next || group.is_some() && self.burst_groups.get(i) == group)
                .or_else(|| self.visible.first().copied())
                .unwrap_or(previous);
        }
        self.reel_selection.retain_visible(&self.visible);
        if self.visible.contains(&self.selected)
            && (self.selected != previous
                || (self.reel_selection.indices.is_empty() && self.reel_follow))
        {
            self.reel_selection.single(self.selected);
        }
        self.reel_follow = true;
    }
    fn navigate(&mut self, direction: isize) {
        self.last_direction = direction.signum();
        if let Some(position) = self.visible.iter().position(|i| *i == self.selected) {
            let next = position
                .saturating_add_signed(direction)
                .min(self.visible.len().saturating_sub(1));
            self.selected = self.visible[next];
            self.reel_selection.single(self.selected);
            self.reel_follow = true;
            self.canvas.active_a = false;
        }
    }
    fn navigate_row(&mut self, direction: isize) {
        if !self.settings.reel_grid {
            self.navigate(direction);
            return;
        }
        let columns = self.reel_layout.map_or(1, |(columns, _)| columns.max(1));
        if let Some(position) = self.visible.iter().position(|i| *i == self.selected) {
            let row = position / columns;
            let rows = self.visible.len().div_ceil(columns);
            if (direction < 0 && row > 0) || (direction > 0 && row + 1 < rows) {
                self.navigate(direction * columns as isize);
            }
        }
    }
    fn set_reel_position(&mut self, position: Position) {
        self.settings.reel_position = position;
        self.draft_settings.reel_position = position;
        self.reel_layout = None;
        self.reel_follow = true;
        self.store.save_settings(&self.settings);
    }
    fn resize_reel_thumbnails(&mut self, delta: f32) {
        if self.settings.reel_grid {
            self.settings.reel_thumbnail_size = (self.settings.reel_thumbnail_size + delta).clamp(
                crate::reel::MIN_THUMBNAIL_WIDTH,
                crate::reel::MAX_THUMBNAIL_WIDTH,
            );
            self.draft_settings.reel_thumbnail_size = self.settings.reel_thumbnail_size;
            self.store.save_settings(&self.settings);
        }
    }
    fn shortcut(&self, spec: &review_commands::Spec) -> Option<egui::KeyboardShortcut> {
        review_commands::parse(
            self.settings
                .bindings
                .get(spec.id)
                .map_or(spec.key, String::as_str),
        )
    }
    fn button_text(&self, label: &str, command: Command) -> String {
        COMMANDS.iter().find(|s| s.command == command).map_or_else(
            || label.into(),
            |s| {
                format!(
                    "{label} [{}]",
                    self.settings
                        .bindings
                        .get(s.id)
                        .map_or(s.key, String::as_str)
                )
            },
        )
    }
    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.settings_open
            || self.presets_open
            || self.import_open
            || self.camera_picker
            || self.help_open
            || self.palette_open
        {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.command(Command::Cancel);
            }
            return;
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let commands: Vec<_> = COMMANDS
            .iter()
            .filter(|s| s.command != Command::Blink)
            .filter_map(|s| {
                self.shortcut(s)
                    .filter(|key| ctx.input_mut(|i| review_commands::consume(&mut i.events, key)))
                    .map(|_| s.command)
            })
            .collect();
        for command in commands {
            if command == Command::Cancel && self.workspace.fullscreen {
                self.workspace.fullscreen = false;
                continue;
            }
            self.command(command);
        }
    }
    fn view_image(&self, index: usize, edge: u32) -> ViewImage {
        let shot = self.session.as_ref().and_then(|s| s.shots.get(index));
        let path = shot.and_then(|s| s.display_preview()).map(|p| p.to_owned());
        let decision = shot.map_or(Decision::Unreviewed, |shot| {
            shot.decision(shot.review_kind(self.media_filter), self.settings.link_raw)
        });
        let ai = shot
            .and_then(|s| s.review_asset(self.media_filter, self.settings.link_raw))
            .and_then(|a| a.ai.as_ref());
        ViewImage {
            name: shot.map_or_else(|| "No image".into(), |s| s.name.clone()),
            placeholder: if let Some(s) = shot
                && s.has(Kind::Video)
                && !s.has(Kind::Jpeg)
            {
                if self.preview_failures.contains(&s.id) {
                    "Camera did not provide a video thumbnail"
                } else if self
                    .session
                    .as_ref()
                    .is_some_and(|s| matches!(s.source, Source::Mtp { .. }))
                {
                    "Waiting for camera thumbnail…"
                } else {
                    "No JPEG companion for this video"
                }
            } else {
                "Waiting for JPEG companion"
            },
            status_color: theme::DecisionPalette::new(self.settings.colourblind).color(decision),
            ai_reason: ai.and_then(|c| c.rating.reason.clone()),
            status_label: ai.map_or_else(
                || decision.label().to_owned(),
                |c| {
                    format!(
                        "{}{} · AI {} {}%",
                        decision.label(),
                        if c.manual { " (manual)" } else { "" },
                        c.rating.decision.label(),
                        c.rating.confidence
                    )
                },
            ),
            key: path.clone().map(|p| {
                if self.canvas.native() {
                    if self.canvas.needs_focus() {
                        Key::focus(p)
                    } else {
                        Key::native(p)
                    }
                } else {
                    Key::fit(p, edge)
                }
            }),
            fallback: path.map(|p| Key::fit(p, edge)),
        }
    }
    fn plan_demands(&mut self, edge: u32) {
        let Some(session) = &self.session else {
            return;
        };
        let selected_position = self
            .visible
            .iter()
            .position(|i| *i == self.selected)
            .unwrap_or(0);
        let mut indices = Vec::new();
        if let Some(a) = self.pinned {
            indices.push((a, 0));
        }
        indices.push((self.selected, 0));
        for offset in 1..=8 {
            for direction in [self.last_direction, -self.last_direction] {
                let position = selected_position.saturating_add_signed(direction * offset);
                if let Some(index) = self.visible.get(position) {
                    indices.push((
                        *index,
                        if direction == self.last_direction {
                            1
                        } else {
                            2
                        },
                    ));
                }
            }
        }
        let mut fetch = Vec::new();
        let mut regroup = false;
        for (index, priority) in indices {
            if let Some(shot) = session.shots.get(index) {
                if let Some(path) = shot.display_preview() {
                    self.demands
                        .push((Key::fit(path.to_owned(), edge), priority));
                    self.demands.push((
                        Key::fit(path.to_owned(), crate::image_cache::QUICK_PREVIEW_EDGE),
                        priority,
                    ));
                    // Native buffers are large. Keep neighbors inside the configured tier.
                    let native_slots =
                        (self.settings.cpu_cache_mib * 1024 * 1024 * 3 / 4 / (160 * 1024 * 1024))
                            .saturating_sub(2)
                            / 2;
                    let focus_neighbor = self.canvas.needs_focus()
                        && (priority == 0
                            || self
                                .visible
                                .iter()
                                .position(|i| *i == index)
                                .is_some_and(|p| p.abs_diff(selected_position) <= 2));
                    if self.canvas.native()
                        && !focus_neighbor
                        && (priority == 0
                            || self
                                .visible
                                .iter()
                                .position(|i| *i == index)
                                .is_some_and(|p| {
                                    p.abs_diff(selected_position) <= native_slots.min(8)
                                }))
                    {
                        self.demands.push((Key::native(path.to_owned()), priority));
                    }
                    if focus_neighbor {
                        self.demands.push((Key::focus(path.to_owned()), priority));
                    }
                }
                if matches!(session.source, Source::Mtp { .. })
                    && (shot.has(Kind::Jpeg) || shot.has(Kind::Video))
                {
                    fetch.push(shot.id.clone());
                }
            }
        }
        if self.settings.group_bursts {
            for shot in &session.shots {
                if let Some(path) = shot.preview()
                    && !self.features.contains_key(path)
                {
                    let key = Key::fit(path.to_owned(), crate::bursts::PREVIEW_EDGE);
                    if let Some(feature) = self.cache.feature(&key) {
                        self.features.insert(path.to_owned(), feature);
                        self.bursts_dirty = true;
                    } else {
                        self.demands.push((key, 4));
                    }
                }
            }
            if std::mem::take(&mut self.bursts_dirty) {
                let groups = crate::bursts::group(
                    &session.shots,
                    &self.features,
                    self.settings.burst_window_ms,
                    self.settings.burst_distance,
                );
                regroup = groups != self.burst_groups;
                self.burst_groups = groups;
            }
        } else {
            self.burst_groups.clear();
        }
        let request = (
            fetch,
            self.staging_paused || self.camera_busy,
            self.settings.disk_cache_gib * 1024 * 1024 * 1024,
        );
        if matches!(session.source, Source::Mtp { .. })
            && self.staging_request.as_ref() != Some(&request)
        {
            self.send(MtpRequest::SetPriority {
                shot_ids: request.0.clone(),
                paused: request.1,
                disk_limit: request.2,
            });
            self.staging_request = Some(request);
        }
        if regroup {
            self.refresh_visible();
        }
    }
}
impl eframe::App for App {
    #[cfg(feature = "ui-smoke")]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(smoke) = &mut self.smoke
            && smoke.input_ready()
        {
            raw.events.append(&mut smoke.input);
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let progress = self.taskbar_progress();
        self.taskbar.show(frame, progress);
        self.canvas.begin_frame();
        let start = Instant::now();
        let ctx = ui.ctx().clone();
        self.poll();
        self.poll_ai(&ctx);
        self.playback.poll(self.session.as_mut(), &ctx);
        self.playback.stop_if_hidden(!self.visible.is_empty());
        if !self.history.adjusting() {
            self.shortcuts(&ctx);
        }
        self.demands.clear();
        self.cache
            .set_budget(self.settings.cpu_cache_mib * 1024 * 1024);
        self.canvas
            .set_budget(self.settings.gpu_cache_mib * 1024 * 1024);
        self.canvas.set_sampling(self.settings.sampling);
        let edge = (ctx.content_rect().height() * ctx.pixels_per_point())
            .ceil()
            .clamp(800.0, 4320.0) as u32;
        // The edge must accommodate the landscape image width at the display's height.
        let edge = (edge * 3 / 2).div_ceil(128) * 128;
        self.plan_demands(edge);
        let pins = self
            .demands
            .iter()
            .filter(|(_, priority)| *priority == 0)
            .map(|(key, _)| key.clone())
            .collect();
        self.cache.poll(&pins);
        if ctx.input(|i| i.viewport().fullscreen) != Some(self.workspace.fullscreen) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.workspace.fullscreen));
        }
        let controls = self.controls_visible(&ctx);
        if controls {
            egui::Panel::top("toolbar")
                .frame(theme::panel())
                .show(ui, |ui| {
                    self.toolbar(ui);
                    self.ai_setup_panel(ui);
                    self.ai_threshold(ui);
                });
            egui::Panel::bottom("status")
                .frame(theme::panel().inner_margin(egui::Margin::symmetric(14, 4)))
                .show(ui, |ui| self.status_bar(ui));
            if self.session.is_some() {
                // Keep this frame's orientation stable if the placement menu changes it.
                let position = self.settings.reel_position;
                let side = position.is_side();
                // Left/right share a width; bottom keeps its own height and panel state.
                let id = egui::Id::unique(("filmstrip", side));
                let panel = match position {
                    Position::Bottom => egui::Panel::bottom(id)
                        .default_size(self.settings.reel_height)
                        .size_range(155.0..=(ctx.content_rect().height() * 0.6).max(155.0)),
                    Position::Left => egui::Panel::left(id)
                        .default_size(self.settings.reel_width)
                        .size_range(260.0..=(ctx.content_rect().width() * 0.5).max(260.0)),
                    Position::Right => egui::Panel::right(id)
                        .default_size(self.settings.reel_width)
                        .size_range(260.0..=(ctx.content_rect().width() * 0.5).max(260.0)),
                };
                let reel_panel = panel.resizable(true).frame(theme::panel()).show(ui, |ui| {
                    ui.add_space(3.0);
                    self.filters(ui, position);
                    ui.add_space(3.0);
                    self.filmstrip(ui, position);
                });
                let rect = reel_panel.response.rect;
                let (grip, delta) = match position {
                    Position::Bottom => (
                        rect.center_top() + egui::vec2(0.0, 1.5),
                        egui::vec2(15.0, 0.0),
                    ),
                    Position::Left => (
                        rect.right_center() - egui::vec2(1.5, 0.0),
                        egui::vec2(0.0, 15.0),
                    ),
                    Position::Right => (
                        rect.left_center() + egui::vec2(1.5, 0.0),
                        egui::vec2(0.0, 15.0),
                    ),
                };
                ui.painter().line_segment(
                    [grip - delta, grip + delta],
                    egui::Stroke::new(2.0, theme::MUTED),
                );
                #[cfg(feature = "ui-smoke")]
                {
                    self.reel_panel_bounds = rect;
                }
                if side {
                    self.settings.reel_width = rect.width();
                    self.draft_settings.reel_width = self.settings.reel_width;
                } else {
                    self.settings.reel_height = rect.height();
                    self.draft_settings.reel_height = self.settings.reel_height;
                }
                if ctx.input(|i| i.pointer.any_released()) {
                    self.store.save_settings(&self.settings);
                }
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BACKGROUND).inner_margin(8))
            .show(ui, |ui| {
                if self.session.is_none() && self.quick_import.is_some() {
                    self.preset_import_view(ui);
                } else if self.session.is_none() {
                    egui::ScrollArea::vertical()
                        .id_salt("welcome-content")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let recent_count = self.settings.recent_sources.len().min(5);
                            let preset_height = if self.presets.is_empty() {
                                65.0
                            } else {
                                95.0 + self.presets.len().min(5) as f32 * 34.0
                            };
                            let block_height = 180.0
                                + preset_height
                                + if recent_count > 0 {
                                    40.0 + recent_count as f32 * 34.0
                                } else {
                                    0.0
                                };
                            ui.add_space(((ui.available_height() - block_height) * 0.5).max(20.0));
                            ui.vertical_centered(|ui| {
                                ui.heading("Review your photos");
                                ui.add_space(8.0);
                                ui.label(
                            egui::RichText::new(
                                "Find the keepers. Compare the details. Import your favourites.",
                            )
                            .color(theme::MUTED),
                        );
                                ui.add_space(20.0);
                                let button_width: f32 = ["Connect camera", "Open a folder"]
                                    .iter()
                                    .map(|label| {
                                        ui.painter()
                                            .layout_no_wrap(
                                                (*label).into(),
                                                egui::TextStyle::Button.resolve(ui.style()),
                                                ui.visuals().text_color(),
                                            )
                                            .size()
                                            .x
                                            + 2.0 * ui.spacing().button_padding.x
                                    })
                                    .sum::<f32>()
                                    + ui.spacing().item_spacing.x;
                                ui.allocate_ui_with_layout(
                                    egui::vec2(button_width, 32.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        self.command_button(ui, "Connect camera", Command::Camera);
                                        self.command_button(ui, "Open a folder", Command::Open);
                                    },
                                );
                                ui.add_space(14.0);
                                ui.label(
                                    egui::RichText::new(
                                        "JPEG + RAW linked · Videos included · Originals stay safe",
                                    )
                                    .small()
                                    .color(theme::MUTED),
                                );
                                if recent_count > 0 {
                                    ui.add_space(20.0);
                                    ui.label(
                                        egui::RichText::new("Recent sources")
                                            .small()
                                            .color(theme::MUTED),
                                    );
                                    ui.add_space(8.0);
                                    self.recent_sources_ui(ui, 5, true);
                                }
                                self.home_presets(ui);
                            });
                        });
                } else if self.visible.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(ui.available_height() * 0.4);
                        ui.heading("No matches in this view");
                        ui.label("Check the media, decision and AI review filters.");
                        if ui.button("Clear filters").clicked() {
                            self.clear_filters();
                        }
                    });
                } else if !self.video_view(ui) {
                    let a = self.pinned.map(|index| self.view_image(index, edge));
                    let b = self.view_image(self.selected, edge);
                    let blink = !ctx.egui_wants_keyboard_input()
                        && !self.settings_open
                        && !self.presets_open
                        && !self.import_open
                        && !self.camera_picker
                        && !self.palette_open
                        && COMMANDS
                            .iter()
                            .find(|s| s.command == Command::Blink)
                            .and_then(|s| self.shortcut(s))
                            .is_some_and(|s| {
                                ctx.input(|i| {
                                    i.key_down(s.logical_key)
                                        && i.modifiers.matches_exact(s.modifiers)
                                })
                            });
                    #[cfg(feature = "ui-smoke")]
                    let blink = blink || self.smoke.as_ref().is_some_and(|s| s.blink);
                    self.canvas.show(ui, &mut self.cache, a, b, blink);
                    if let Some(command) = self.canvas.context_command.take() {
                        self.command(command);
                    }
                }
            });
        self.dialogs(&ctx);
        self.history_window(&ctx);
        self.diagnostics(&ctx);

        if let Some(session) = &self.session {
            let native = self.canvas.native();
            let focus = self.canvas.needs_focus();
            let position = self
                .visible
                .iter()
                .position(|i| *i == self.selected)
                .unwrap_or(0);
            let keys = (1..=2)
                .filter_map(|offset| position.checked_add_signed(self.last_direction * offset))
                .filter_map(|p| self.visible.get(p))
                .filter_map(|i| session.shots[*i].display_preview())
                .map(|p| {
                    if native {
                        if focus {
                            Key::focus(p.to_owned())
                        } else {
                            Key::native(p.to_owned())
                        }
                    } else {
                        Key::fit(p.to_owned(), edge)
                    }
                });
            self.canvas.prefetch(&ctx, &mut self.cache, keys);
        }
        let demands = std::mem::take(&mut self.demands);
        #[cfg(feature = "ui-smoke")]
        let demands = if self
            .smoke
            .as_ref()
            .is_some_and(smoke::Smoke::quick_previews_only)
        {
            demands
                .into_iter()
                .filter(|(key, _)| key.edge == Some(crate::image_cache::QUICK_PREVIEW_EDGE))
                .collect()
        } else {
            demands
        };
        self.cache.demand(demands);
        if self.cache.pending()
            || self.loader.is_some()
            || self.import.is_some()
            || self.camera_busy
            || self.staging_active
            || !self.mtp_pending.is_empty()
        {
            ctx.request_repaint_after(Duration::from_millis(10));
        }
        self.frame_ms = start.elapsed().as_secs_f64() * 1000.0;
        #[cfg(feature = "ui-smoke")]
        if let Some(mut smoke) = self.smoke.take() {
            if let Err(error) = smoke.tick(self, &ctx) {
                smoke.fail(&ctx, &format!("{error:#}"));
            }
            self.smoke = Some(smoke);
        }
    }
}

#[path = "preset_ui.rs"]
mod preset_ui;

#[cfg(feature = "ui-smoke")]
#[path = "ui_smoke.rs"]
mod smoke;
impl Drop for App {
    fn drop(&mut self) {
        self.save();
        if let Some(import) = &self.import {
            import.cancel.store(true, Ordering::Relaxed);
        }
    }
}
fn optional_path(value: &str) -> Option<PathBuf> {
    (!value.trim().is_empty()).then(|| PathBuf::from(value.trim()))
}
fn folder_field(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.text_edit_singleline(value);
        if ui.button("Choose").clicked()
            && let Some(path) = rfd::FileDialog::new().pick_folder()
        {
            *value = path.display().to_string();
        }
    });
}

#[cfg(test)]
mod tests;
