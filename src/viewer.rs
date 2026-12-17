use crate::image_cache::{ImageCache, Key, Picture};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Vec2};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Sampling {
    #[default]
    Smooth,
    Linear,
    Nearest,
}
impl Sampling {
    pub fn label(self) -> &'static str {
        match self {
            Self::Smooth => "Smooth (mipmaps)",
            Self::Linear => "Linear",
            Self::Nearest => "Nearest neighbor",
        }
    }
    pub fn options(self) -> egui::TextureOptions {
        match self {
            Self::Smooth => {
                egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear))
            }
            Self::Linear => egui::TextureOptions::LINEAR,
            Self::Nearest => egui::TextureOptions::NEAREST,
        }
    }
    fn bytes(self, size: [usize; 2]) -> usize {
        let (mut w, mut h) = (size[0], size[1]);
        let mut bytes = w * h * 4;
        if self == Self::Smooth {
            while w > 1 || h > 1 {
                w = (w / 2).max(1);
                h = (h / 2).max(1);
                bytes += w * h * 4;
            }
        }
        bytes
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Single,
    SideBySide,
    Wipe,
}
impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Single => "Single",
            Self::SideBySide => "Side by side",
            Self::Wipe => "Vertical wipe",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Single => Self::SideBySide,
            Self::SideBySide => Self::Wipe,
            Self::Wipe => Self::Single,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Viewport {
    pub center: Vec2,
    pub zoom: Option<f32>,
    pub alignment: Vec2,
}
impl Default for Viewport {
    fn default() -> Self {
        Self {
            center: egui::vec2(0.5, 0.5),
            zoom: None,
            alignment: Vec2::ZERO,
        }
    }
}
impl Viewport {
    pub fn swap(&mut self, source: Vec2) {
        self.center += self.alignment / source;
        self.alignment = -self.alignment;
    }
    fn fit_scale(rect: Rect, source: Vec2) -> f32 {
        (rect.width() / source.x).min(rect.height() / source.y)
    }
    pub fn scale(&self, rect: Rect, source: Vec2, dpi: f32) -> f32 {
        self.zoom
            .map_or_else(|| Self::fit_scale(rect, source), |zoom| zoom / dpi)
    }
    /// Return to the fitted, centered view.
    pub fn fit(&mut self) {
        self.zoom = None;
        self.center = egui::vec2(0.5, 0.5);
    }
    /// Keep the image covering the pane: an axis that is larger than the pane
    /// can't be panned past its edges, and a smaller axis stays centered. So
    /// zooming out gradually pulls the image back into the middle. Manual B
    /// alignment is a deliberate offset and isn't clamped.
    pub fn clamp(&mut self, rect: Rect, source: Vec2, dpi: f32) {
        if self.zoom.is_none() {
            self.center = egui::vec2(0.5, 0.5);
            return;
        }
        let shown = source * self.scale(rect, source, dpi);
        let axis = |center: f32, shown: f32, pane: f32| {
            if shown <= pane {
                0.5
            } else {
                let margin = pane / 2.0 / shown;
                center.clamp(margin, 1.0 - margin)
            }
        };
        self.center = egui::vec2(
            axis(self.center.x, shown.x, rect.width()),
            axis(self.center.y, shown.y, rect.height()),
        );
    }
    pub fn image_rect(&self, rect: Rect, source: Vec2, dpi: f32, b: bool) -> Rect {
        let scale = self.scale(rect, source, dpi);
        let center = self.center * source + if b { self.alignment } else { Vec2::ZERO };
        Rect::from_min_size(rect.center() - center * scale, source * scale)
    }
    pub fn zoom_at(
        &mut self,
        rect: Rect,
        source: Vec2,
        dpi: f32,
        pointer: Pos2,
        factor: f32,
        b: bool,
    ) {
        let before = self.image_rect(rect, source, dpi, b);
        let point = (pointer - before.min) / self.scale(rect, source, dpi);
        // Zooming out stops at the fitted size, which is the Fit view itself.
        let fit = Self::fit_scale(rect, source) * dpi;
        let scale = (self.scale(rect, source, dpi) * dpi * factor).min(16.0);
        if scale <= fit * 1.0001 {
            self.fit();
            return;
        }
        self.zoom = Some(scale);
        self.center = (point
            - (pointer - rect.center()) / (scale / dpi)
            - if b { self.alignment } else { Vec2::ZERO })
            / source;
    }
}
struct Texture {
    handle: ImageTexture,
    bytes: usize,
    tick: u64,
    source_size: [usize; 2],
    details: Arc<str>,
}

struct Preview {
    key: Key,
    id: egui::TextureId,
    source_size: [usize; 2],
    details: Arc<str>,
    picture: Option<Arc<Picture>>,
}
enum ImageTexture {
    Managed(egui::TextureHandle),
    Mipmapped(crate::mipmaps::Texture),
}
impl ImageTexture {
    fn id(&self) -> egui::TextureId {
        match self {
            Self::Managed(handle) => handle.id(),
            Self::Mipmapped(texture) => texture.id,
        }
    }
}
struct Overlay {
    handle: egui::TextureHandle,
    threshold: u8,
    opacity: u8,
}
pub struct Canvas {
    pub mode: Mode,
    pub viewport: Viewport,
    pub divider: f32,
    pub active_a: bool,
    pub peaking: bool,
    pub threshold: u8,
    pub opacity: u8,
    pub region: Option<Rect>,
    pub region_tool: bool,
    pub center_region_on_load: bool,
    sampling: Sampling,
    gpu: Option<Arc<crate::mipmaps::Mipmapper>>,
    pub context_command: Option<crate::review_commands::Command>,
    #[cfg(feature = "ui-smoke")]
    pub pane_rects: Vec<(bool, Rect)>,
    #[cfg(feature = "ui-smoke")]
    pub previews: Vec<(bool, Key)>,
    #[cfg(feature = "ui-smoke")]
    pub menu_items: Vec<(crate::review_commands::Command, Rect)>,
    #[cfg(feature = "ui-smoke")]
    pub texture_uploads: u64,
    textures: HashMap<Key, Texture>,
    displayed: HashSet<Key>,
    overlays: HashMap<Key, Overlay>,
    tick: u64,
    budget: usize,
    drag_region_start: Option<Pos2>,
    uploads_left: usize,
    upload_bytes_left: usize,
    uploaded: bool,
}
impl Default for Canvas {
    fn default() -> Self {
        Self {
            mode: Mode::Single,
            viewport: Viewport::default(),
            divider: 0.5,
            active_a: false,
            peaking: false,
            threshold: 18,
            opacity: 160,
            region: None,
            region_tool: false,
            center_region_on_load: false,
            sampling: Sampling::default(),
            gpu: None,
            context_command: None,
            #[cfg(feature = "ui-smoke")]
            pane_rects: Vec::new(),
            #[cfg(feature = "ui-smoke")]
            previews: Vec::new(),
            #[cfg(feature = "ui-smoke")]
            menu_items: Vec::new(),
            #[cfg(feature = "ui-smoke")]
            texture_uploads: 0,
            textures: HashMap::new(),
            displayed: HashSet::new(),
            overlays: HashMap::new(),
            tick: 0,
            budget: 512 * 1024 * 1024,
            drag_region_start: None,
            uploads_left: 0,
            upload_bytes_left: 0,
            uploaded: false,
        }
    }
}
pub struct ViewImage {
    pub placeholder: &'static str,
    pub name: String,
    pub status_color: Color32,
    pub status_label: String,
    pub ai_reason: Option<std::sync::Arc<str>>,
    pub key: Option<Key>,
    pub fallback: Option<Key>,
}
impl Canvas {
    pub fn reset(&mut self) {
        let gpu = self.gpu.clone();
        *self = Self::default();
        self.gpu = gpu;
    }
    pub fn set_gpu(&mut self, state: eframe::egui_wgpu::RenderState) {
        self.gpu = Some(Arc::new(crate::mipmaps::Mipmapper::new(state)));
    }
    pub fn begin_frame(&self) {
        if let Some(gpu) = &self.gpu {
            gpu.collect();
        }
    }
    #[cfg(feature = "ui-smoke")]
    pub fn verify_mipmaps(&self) -> color_eyre::eyre::Result<()> {
        self.gpu
            .as_ref()
            .ok_or_else(|| color_eyre::eyre::eyre!("WGPU mipmap renderer unavailable"))?
            .verify_low_pass()
    }
    pub fn set_budget(&mut self, bytes: usize) {
        self.budget = bytes.max(64 * 1024 * 1024);
    }
    pub fn set_sampling(&mut self, sampling: Sampling) {
        if self.sampling != sampling {
            self.sampling = sampling;
            self.textures.clear();
        }
    }
    pub fn bytes(&self) -> usize {
        self.textures.values().map(|t| t.bytes).sum::<usize>()
            + self
                .overlays
                .values()
                .map(|t| t.handle.resolution()[0] * t.handle.resolution()[1] * 4)
                .sum::<usize>()
    }
    pub fn native(&self) -> bool {
        self.viewport.zoom.is_some()
            || self.peaking
            || self.region_tool
            || self.region.is_some()
            || self.center_region_on_load
    }
    pub fn center_region(&mut self, source_size: [usize; 2]) {
        self.region = Some(Rect::from_center_size(
            Pos2::ZERO
                + self.viewport.center * egui::vec2(source_size[0] as f32, source_size[1] as f32),
            egui::vec2(300.0, 300.0),
        ));
        self.center_region_on_load = false;
    }
    pub fn needs_focus(&self) -> bool {
        self.peaking || self.region_tool || self.region.is_some()
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        cache: &mut ImageCache,
        a: Option<ViewImage>,
        b: ViewImage,
        blink: bool,
    ) {
        self.uploads_left = 2;
        self.upload_bytes_left = 32 * 1024 * 1024;
        self.uploaded = false;
        self.displayed.clear();
        self.context_command = None;
        #[cfg(feature = "ui-smoke")]
        {
            self.pane_rects.clear();
            self.previews.clear();
            self.menu_items.clear();
        }
        let size = ui.available_size().max(egui::vec2(1.0, 1.0));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(15, 17, 20));
        let mut pins = HashSet::new();
        for image in [&b].into_iter().chain(a.iter()) {
            if let Some(key) = &image.key {
                pins.insert(key.clone());
            }
            if let Some(key) = &image.fallback {
                pins.insert(key.clone());
            }
            // Small uploads get both comparison panes visible before a native
            // upload can consume this frame's byte allowance.
            if let Some(key) = &image.key
                && !self.textures.contains_key(key)
            {
                let quick = Key::fit(key.path.clone(), crate::image_cache::QUICK_PREVIEW_EDGE);
                if let Some(picture) = cache.get(&quick) {
                    let _ = self.texture(ui.ctx(), &quick, &picture, false);
                }
            }
        }
        let active_a = self.active_a;
        match (self.mode, a.as_ref()) {
            (Mode::SideBySide, Some(a)) => {
                let mid = rect.center().x;
                let left = Rect::from_min_max(rect.min, egui::pos2(mid - 3.0, rect.max.y));
                let right = Rect::from_min_max(egui::pos2(mid + 3.0, rect.min.y), rect.max);
                self.pane(ui, left, left, a, cache, false);
                if blink {
                    self.pane(ui, right, right, a, cache, false);
                } else {
                    self.pane(ui, right, right, &b, cache, true);
                }
            }
            (Mode::Wipe, Some(a)) if blink => self.pane(ui, rect, rect, a, cache, false),
            (Mode::Wipe, Some(a)) => {
                let split = rect.left() + rect.width() * self.divider;
                self.pane(
                    ui,
                    rect,
                    Rect::from_min_max(rect.min, egui::pos2(split, rect.bottom())),
                    a,
                    cache,
                    false,
                );
                self.pane(
                    ui,
                    rect,
                    Rect::from_min_max(egui::pos2(split, rect.top()), rect.max),
                    &b,
                    cache,
                    true,
                );
                let handle = Rect::from_min_max(
                    egui::pos2(split - 8.0, rect.top()),
                    egui::pos2(split + 8.0, rect.bottom()),
                );
                let response =
                    ui.interact(handle, ui.scope_id().with("wipe-handle"), Sense::drag());
                if response.dragged()
                    && let Some(pointer) = response.interact_pointer_pos()
                {
                    self.divider = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                }
                response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                ui.painter().line_segment(
                    [
                        egui::pos2(split, rect.top()),
                        egui::pos2(split, rect.bottom()),
                    ],
                    egui::Stroke::new(2.0, Color32::WHITE),
                );
                ui.painter()
                    .circle_filled(egui::pos2(split, rect.center().y), 7.0, Color32::WHITE);
            }
            _ => {
                if blink && let Some(a) = a.as_ref() {
                    self.pane(ui, rect, rect, a, cache, false);
                } else {
                    self.pane(ui, rect, rect, &b, cache, true);
                }
            }
        }
        if blink {
            self.active_a = active_a;
        }
        while self.bytes() > self.budget {
            let victim = self
                .textures
                .iter()
                .filter(|(key, _)| !pins.contains(*key) && !self.displayed.contains(*key))
                .min_by_key(|(_, t)| t.tick)
                .map(|(key, _)| key.clone());
            if let Some(key) = victim {
                self.textures.remove(&key);
                self.overlays.remove(&key);
            } else {
                break;
            }
        }
    }
    fn pane(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        clip: Rect,
        image: &ViewImage,
        cache: &mut ImageCache,
        b: bool,
    ) {
        let label = if b { "B" } else { "A" };
        let painter = ui.painter().with_clip_rect(clip);
        let status_border = |bounds: Rect| {
            if bounds.is_positive() {
                painter.rect_stroke(
                    bounds,
                    0.0,
                    egui::Stroke::new(3.0, image.status_color),
                    egui::StrokeKind::Inside,
                );
            }
        };
        let Some(key) = &image.key else {
            status_border(clip);
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                image.placeholder,
                egui::FontId::proportional(18.0),
                Color32::GRAY,
            );
            return;
        };
        let Some(preview) = self.preview(ui.ctx(), cache, key, image.fallback.as_ref()) else {
            status_border(clip);
            let text = cache.failure(key).unwrap_or("Loading preview…");
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(16.0),
                Color32::GRAY,
            );
            return;
        };
        let loaded = preview.key;
        let native_ready = loaded == *key;
        self.displayed.insert(loaded.clone());
        #[cfg(feature = "ui-smoke")]
        self.previews.push((b, loaded.clone()));
        let source = egui::vec2(preview.source_size[0] as f32, preview.source_size[1] as f32);
        if b && self.center_region_on_load {
            self.center_region(preview.source_size);
        }
        let dpi = ui.ctx().pixels_per_point();
        let response = ui.interact(
            clip,
            ui.scope_id()
                .with(("canvas-pane", b, rect.min.x.to_bits(), rect.min.y.to_bits())),
            Sense::click_and_drag(),
        );
        #[cfg(feature = "ui-smoke")]
        self.pane_rects.push((b, clip));
        if response.clicked() || response.secondary_clicked() {
            self.active_a = !b;
        }
        response.context_menu(|ui| {
            use crate::review_commands::Command;
            for (label, command) in [
                ("Keep", Command::Keep),
                ("Reject", Command::Reject),
                ("Unreviewed", Command::Clear),
                ("Undo", Command::Undo),
            ] {
                let item = crate::theme::icon_button(
                    ui,
                    label,
                    crate::theme::command_icon(command).unwrap(),
                );
                #[cfg(feature = "ui-smoke")]
                self.menu_items.push((command, item.rect));
                if item.clicked() {
                    self.context_command = Some(command);
                    ui.close();
                }
            }
            ui.separator();
            if b && crate::theme::icon_button(ui, "Pin as A", crate::theme::Icon::Pin).clicked() {
                self.context_command = Some(Command::Pin);
                ui.close();
            }
            for (label, command) in [
                ("Fit / 100%", Command::Zoom),
                ("Compare mode", Command::Compare),
                ("Sharpness overlay", Command::Peaking),
            ] {
                let item = crate::theme::icon_button(
                    ui,
                    label,
                    crate::theme::command_icon(command).unwrap(),
                );
                #[cfg(feature = "ui-smoke")]
                self.menu_items.push((command, item.rect));
                if item.clicked() {
                    self.context_command = Some(command);
                    ui.close();
                }
            }
        });
        if response.double_clicked() {
            if self.viewport.zoom.is_some() {
                self.viewport.fit();
            } else {
                self.viewport.zoom = Some(1.0);
            }
        }
        let mut zoomed = false;
        if response.hovered()
            && let Some(pointer) = response.hover_pos()
        {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            let zoom = ui.input(|i| i.zoom_delta());
            let factor = zoom * (scroll * 0.002).exp();
            if (factor - 1.0).abs() > 0.0001 {
                self.viewport.zoom_at(rect, source, dpi, pointer, factor, b);
                zoomed = true;
            }
        }
        let image_rect = self.viewport.image_rect(rect, source, dpi, b);
        let scale = self.viewport.scale(rect, source, dpi);
        let alignment = if b {
            self.viewport.alignment
        } else {
            Vec2::ZERO
        };
        let to_source =
            |point: Pos2| egui::Pos2::ZERO + (point - image_rect.min) / scale - alignment;
        if response.drag_started()
            && self.region_tool
            && let Some(point) = response.interact_pointer_pos()
        {
            self.drag_region_start = Some(to_source(point));
        }
        if response.dragged() {
            if self.region_tool {
                if let (Some(start), Some(point)) =
                    (self.drag_region_start, response.interact_pointer_pos())
                {
                    let candidate = Rect::from_two_pos(start, to_source(point));
                    self.region =
                        Some(candidate.intersect(Rect::from_min_size(Pos2::ZERO, source)));
                }
            } else if b && ui.input(|i| i.modifiers.alt) {
                self.viewport.alignment -= response.drag_delta() / scale;
            } else {
                self.viewport.center -= response.drag_delta() / scale / source;
            }
        }
        if response.drag_stopped() {
            self.drag_region_start = None;
        }
        // B is drawn in every layout except blink, so its bounds win and the
        // shared view can't flip between panes with different limits.
        if b || zoomed || response.dragged() {
            self.viewport.clamp(rect, source, dpi);
        }
        let image_rect = self.viewport.image_rect(rect, source, dpi, b);
        painter.image(
            preview.id,
            image_rect,
            Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        if self.peaking
            && native_ready
            && let Some(focus) = preview.picture.as_ref().and_then(|p| p.focus.as_ref())
        {
            let refresh = self
                .overlays
                .get(&loaded)
                .is_none_or(|o| o.threshold != self.threshold || o.opacity != self.opacity);
            if refresh && self.uploads_left > 0 {
                self.uploads_left -= 1;
                let handle = ui.ctx().load_texture(
                    format!("focus:{}", loaded.path.display()),
                    focus.overlay(self.threshold, self.opacity),
                    egui::TextureOptions::LINEAR,
                );
                self.overlays.insert(
                    loaded.clone(),
                    Overlay {
                        handle,
                        threshold: self.threshold,
                        opacity: self.opacity,
                    },
                );
            }
            if let Some(overlay) = self.overlays.get(&loaded) {
                painter.image(
                    overlay.handle.id(),
                    image_rect,
                    Rect::from_min_max(Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
        }
        let mut text = format!("{label} · {} · {}", image.name, image.status_label);
        if let Some(zoom) = self.viewport.zoom {
            text.push_str(&format!(" · {:.0}%", zoom * 100.0));
        }
        let mut notes = String::new();
        if self.native() && !native_ready {
            notes.push_str(" · Loading full-resolution image…");
        } else if !native_ready {
            notes.push_str(" · Loading sharper preview…");
        }
        if let Some(region) = self.region {
            let region = region.translate(alignment);
            let displayed = Rect::from_min_max(
                image_rect.min + region.min.to_vec2() * scale,
                image_rect.min + region.max.to_vec2() * scale,
            );
            painter.rect_stroke(
                displayed,
                0.0,
                egui::Stroke::new(1.0, Color32::YELLOW),
                egui::StrokeKind::Inside,
            );
            if !Rect::from_min_size(Pos2::ZERO, source).contains_rect(region) {
                notes.push_str(" · region outside image");
            } else if native_ready
                && let Some(focus) = preview.picture.as_ref().and_then(|p| p.focus.as_ref())
            {
                notes.push_str(&format!(" · region {:.1}", focus.score(region)));
            }
        }
        let text_rect = Rect::from_min_size(clip.min, egui::vec2(clip.width(), 27.0));
        painter.rect_filled(text_rect, 0.0, Color32::from_black_alpha(190));
        let color = if self.active_a != b {
            Color32::LIGHT_BLUE
        } else {
            Color32::WHITE
        };
        let font = egui::FontId::proportional(14.0);
        let mut job = egui::text::LayoutJob::single_section(
            text,
            egui::TextFormat::simple(font.clone(), color),
        );
        // Capture details sit between the fixed fields and transient notes,
        // so they don't shift while previews load.
        if !preview.details.is_empty() {
            job.append(
                &preview.details,
                24.0,
                egui::TextFormat::simple(font.clone(), crate::theme::MUTED),
            );
        }
        job.append(&notes, 0.0, egui::TextFormat::simple(font, color));
        let galley = painter.layout_job(job);
        painter.galley(
            egui::pos2(
                text_rect.left() + 8.0,
                text_rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            color,
        );
        if let Some(reason) = &image.ai_reason {
            let mut job = egui::text::LayoutJob::simple(
                format!("AI · {reason}"),
                egui::FontId::proportional(14.0),
                Color32::WHITE,
                (clip.width() - 16.0).max(1.0),
            );
            job.wrap.max_rows = 2;
            let galley = painter.layout_job(job);
            let pos = text_rect.left_bottom();
            painter.rect_filled(
                Rect::from_min_size(pos, egui::vec2(clip.width(), galley.size().y + 6.0)),
                0.0,
                Color32::from_black_alpha(190),
            );
            painter.galley(pos + egui::vec2(8.0, 0.0), galley, Color32::WHITE);
        }
        // Outline the visible photo, so its state stays visible at any zoom.
        // Wipe panes each outline their own clipped portion in the same color
        // as their filmstrip card, including while holding A/B blink.
        status_border(image_rect.intersect(clip));
    }
    fn preview(
        &mut self,
        ctx: &egui::Context,
        cache: &mut ImageCache,
        key: &Key,
        fallback: Option<&Key>,
    ) -> Option<Preview> {
        if let Some(texture) = self.textures.get_mut(key) {
            self.tick += 1;
            texture.tick = self.tick;
            return Some(Preview {
                key: key.clone(),
                id: texture.handle.id(),
                source_size: texture.source_size,
                details: texture.details.clone(),
                picture: cache.get(key),
            });
        }
        let picture = cache
            .get(key)
            .map(|p| (key.clone(), p))
            .or_else(|| {
                key.analyze
                    .then(|| Key::native(key.path.clone()))
                    .and_then(|k| cache.get(&k).map(|p| (k, p)))
            })
            .or_else(|| fallback.and_then(|k| cache.get(k).map(|p| (k.clone(), p))))
            .or_else(|| cache.preview(key, false));
        let resident = self
            .textures
            .keys()
            .filter_map(|candidate| {
                candidate
                    .preview_rank(key, false)
                    .map(|rank| (candidate.clone(), rank))
            })
            .max_by_key(|(_, rank)| *rank);
        let decoded_rank = picture
            .as_ref()
            .and_then(|(loaded, _)| loaded.preview_rank(key, false));
        if let Some((loaded, rank)) = &resident
            && decoded_rank.is_none_or(|decoded| *rank >= decoded)
        {
            return self.resident_preview(cache, loaded);
        }
        if let Some((loaded, picture)) = picture
            && let Some(id) = self.texture(ctx, &loaded, &picture, false)
        {
            return Some(Preview {
                key: loaded,
                id,
                source_size: picture.source_size,
                details: picture.details.clone(),
                picture: Some(picture),
            });
        }
        // Reuse already uploaded pixels even if their CPU buffer was evicted or
        // a sharper texture has to wait for the per-frame upload limit.
        self.resident_preview(cache, &resident?.0)
    }
    fn resident_preview(&mut self, cache: &mut ImageCache, loaded: &Key) -> Option<Preview> {
        self.tick += 1;
        let texture = self.textures.get_mut(loaded)?;
        texture.tick = self.tick;
        Some(Preview {
            id: texture.handle.id(),
            source_size: texture.source_size,
            details: texture.details.clone(),
            picture: cache.get(loaded),
            key: loaded.clone(),
        })
    }
    fn texture(
        &mut self,
        ctx: &egui::Context,
        key: &Key,
        picture: &Arc<Picture>,
        background: bool,
    ) -> Option<egui::TextureId> {
        self.tick += 1;
        if let Some(texture) = self.textures.get_mut(key) {
            texture.tick = self.tick;
            return Some(texture.handle.id());
        }
        let bytes = picture.image.pixels().len() * 4;
        let resident_bytes = self.sampling.bytes(picture.image.resolution());
        // Never admit speculative textures that the next frame must evict.
        // Include mip levels: two 40 MP photos already use about 405 MiB.
        // Visible panes may exceed the budget; background work must wait.
        if background && resident_bytes > self.budget.saturating_sub(self.bytes()) {
            return None;
        }
        // A native image may exceed the per-frame byte allowance. Allow one
        // oversized upload to make progress, then defer the other pane.
        if self.uploads_left == 0 || (self.uploaded && bytes > self.upload_bytes_left) {
            ctx.request_repaint();
            return None;
        }
        self.uploads_left -= 1;
        self.upload_bytes_left = self.upload_bytes_left.saturating_sub(bytes);
        self.uploaded = true;
        #[cfg(feature = "ui-smoke")]
        {
            self.texture_uploads += 1;
        }
        let handle = if self.sampling == Sampling::Smooth
            && let Some(gpu) = &self.gpu
        {
            ImageTexture::Mipmapped(gpu.upload(&picture.image))
        } else {
            ImageTexture::Managed(ctx.load_texture(
                format!("image:{}:{:?}", key.path.display(), key.edge),
                picture.image.clone(),
                self.sampling.options(),
            ))
        };
        let id = handle.id();
        self.textures.insert(
            key.clone(),
            Texture {
                handle,
                bytes: resident_bytes,
                tick: self.tick,
                source_size: picture.source_size,
                details: picture.details.clone(),
            },
        );
        Some(id)
    }
    pub fn prefetch(
        &mut self,
        ctx: &egui::Context,
        cache: &mut ImageCache,
        keys: impl Iterator<Item = Key>,
    ) {
        for key in keys.take(2) {
            if self.bytes() >= self.budget || self.uploads_left == 0 {
                break;
            }
            if let Some(picture) = cache.get(&key) {
                let _ = self.texture(ctx, &key, &picture, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resident_preview_survives_cpu_eviction_and_upload_deferral_without_changing_geometry() {
        let ctx = egui::Context::default();
        let picture = Arc::new(Picture {
            image: Arc::new(egui::ColorImage::filled([128, 85], Color32::GRAY)),
            source_size: [6000, 4000],
            focus: None,
            decode_time: std::time::Duration::ZERO,
            feature: Default::default(),
            details: Default::default(),
        });
        let low = Key::fit("A.JPG".into(), 128);
        let mut canvas = Canvas {
            uploads_left: 1,
            upload_bytes_left: usize::MAX,
            ..Default::default()
        };
        let id = canvas.texture(&ctx, &low, &picture, false).unwrap();
        canvas.uploads_left = 0;
        let mut cache = ImageCache::new(64 * 1024 * 1024);
        let requested = Key::focus("A.JPG".into());
        let displayed = canvas.preview(&ctx, &mut cache, &requested, None).unwrap();
        assert_eq!(displayed.id, id);
        assert_eq!(displayed.key, low);
        assert_eq!(displayed.source_size, [6000, 4000]);
        assert_ne!(
            displayed.key, requested,
            "a quick preview cannot supply native focus evidence"
        );
        assert!(
            canvas
                .preview(&ctx, &mut cache, &Key::native("B.JPG".into()), None)
                .is_none()
        );
    }
    #[test]
    fn speculative_uploads_include_mips_and_never_overfill_the_cache() {
        let ctx = egui::Context::default();
        let picture = Arc::new(Picture {
            image: Arc::new(egui::ColorImage::filled([8, 8], Color32::GRAY)),
            source_size: [8, 8],
            focus: None,
            decode_time: std::time::Duration::ZERO,
            feature: Default::default(),
            details: Default::default(),
        });
        let a = Key::native("A.JPG".into());
        let b = Key::native("B.JPG".into());
        let c = Key::native("C.JPG".into());
        let mut canvas = Canvas {
            budget: 600,
            ..Default::default()
        };
        // A fits. B's base level would fit, but its full pyramid would not.
        canvas.uploads_left = 10;
        canvas.upload_bytes_left = usize::MAX;
        assert!(canvas.texture(&ctx, &a, &picture, false).is_some());
        assert_eq!(canvas.bytes(), 340);
        for _ in 0..100 {
            assert!(canvas.texture(&ctx, &b, &picture, true).is_none());
        }
        assert_eq!(canvas.bytes(), 340);
        assert_eq!(
            canvas.uploads_left, 9,
            "rejected prefetch must not consume uploads"
        );
        // A visible pane can still make progress if the user budget is too small.
        assert!(canvas.texture(&ctx, &b, &picture, false).is_some());
        assert_eq!(canvas.bytes(), 680);
        assert!(canvas.texture(&ctx, &c, &picture, true).is_none());
        // More budget admits B once and subsequently reuses its texture.
        canvas.budget = 1024;
        let id = canvas.texture(&ctx, &c, &picture, true).unwrap();
        let uploads_left = canvas.uploads_left;
        assert_eq!(canvas.texture(&ctx, &c, &picture, true), Some(id));
        assert_eq!(canvas.uploads_left, uploads_left);
    }
    #[test]
    fn mipmap_memory_is_counted_and_sampling_changes_invalidate_only_gpu_images() {
        assert_eq!(Sampling::Linear.bytes([8, 8]), 256);
        assert_eq!(Sampling::Smooth.bytes([8, 8]), (64 + 16 + 4 + 1) * 4);
        assert_eq!(Sampling::Smooth.bytes([8, 1]), (8 + 4 + 2 + 1) * 4);
        assert_eq!(
            Sampling::Smooth.options().mipmap_mode,
            Some(egui::TextureFilter::Linear)
        );
        let mut canvas = Canvas::default();
        canvas.viewport.zoom = Some(1.0);
        canvas.viewport.center = egui::vec2(0.25, 0.7);
        canvas.set_sampling(Sampling::Nearest);
        assert_eq!(canvas.viewport.zoom, Some(1.0));
        assert_eq!(canvas.viewport.center, egui::vec2(0.25, 0.7));
    }
    #[test]
    fn shared_view_maps_wipe_blink_pan_and_alignment_at_same_pixel_scale() {
        let pane = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000.0, 700.0));
        let source = egui::vec2(7728.0, 5152.0);
        let mut view = Viewport {
            zoom: Some(1.0),
            alignment: egui::vec2(8.0, -4.0),
            ..Viewport::default()
        };
        let a = view.image_rect(pane, source, 1.25, false);
        let b = view.image_rect(pane, source, 1.25, true);
        assert_eq!(a.size(), b.size());
        assert!((a.min - b.min - view.alignment / 1.25).length() < 0.01);
        let center = view.center;
        view.center += egui::vec2(0.05, -0.02);
        let moved_a = view.image_rect(pane, source, 1.25, false);
        let moved_b = view.image_rect(pane, source, 1.25, true);
        assert!((moved_a.min - a.min - (moved_b.min - b.min)).length() < 0.01);
        assert!((moved_a.min - a.min + (view.center - center) * source / 1.25).length() < 0.01);
        view.swap(source);
        assert!((view.image_rect(pane, source, 1.25, false).min - moved_b.min).length() < 0.01);
        assert!((view.image_rect(pane, source, 1.25, true).min - moved_a.min).length() < 0.01);
    }
    #[test]
    fn zoom_out_stops_at_fit_and_panning_stays_inside_the_image() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let source = egui::vec2(4000.0, 2000.0);
        let mut view = Viewport {
            zoom: Some(1.0),
            center: egui::vec2(0.0, 1.0),
            ..Viewport::default()
        };
        // Wider than the pane on both axes: edges are reachable but not passable.
        view.clamp(rect, source, 1.0);
        let shown = view.image_rect(rect, source, 1.0, false);
        assert!((shown.left() - rect.left()).abs() < 0.01);
        assert!((shown.bottom() - rect.bottom()).abs() < 0.01);
        // Zoomed so the image is shorter than the pane: that axis centers.
        view.zoom = Some(0.25);
        view.clamp(rect, source, 1.0);
        assert_eq!(view.center.y, 0.5);
        assert!(view.image_rect(rect, source, 1.0, false).left() <= rect.left());
        // Zooming out past the fitted size becomes the centered Fit view.
        view.zoom_at(rect, source, 1.0, egui::pos2(10.0, 10.0), 0.1, false);
        assert_eq!(view.zoom, None);
        assert_eq!(view.center, egui::vec2(0.5, 0.5));
        let fitted = view.image_rect(rect, source, 1.0, false);
        assert!((fitted.center() - rect.center()).length() < 0.01);
        assert!((fitted.width() - rect.width()).abs() < 0.01);
    }
    #[test]
    fn native_scale_accounts_for_dpi_and_zoom_keeps_cursor_point() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let source = egui::vec2(4000.0, 3000.0);
        let mut view = Viewport {
            zoom: Some(1.0),
            ..Viewport::default()
        };
        assert_eq!(view.scale(rect, source, 2.0), 0.5);
        let pointer = egui::pos2(210.0, 123.0);
        let before = (pointer - view.image_rect(rect, source, 2.0, false).min)
            / view.scale(rect, source, 2.0);
        view.zoom_at(rect, source, 2.0, pointer, 1.7, false);
        let after = (pointer - view.image_rect(rect, source, 2.0, false).min)
            / view.scale(rect, source, 2.0);
        assert!((before - after).length() < 0.01);
    }
}
