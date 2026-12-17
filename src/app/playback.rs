use super::*;
use crate::media;
use color_eyre::eyre::{ensure, eyre};
use std::io::Read;
use std::process::Stdio;
use std::sync::Arc;

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const FPS: u64 = 24;

enum Update {
    Duration(u64),
    Frame(egui::ColorImage),
    End,
    Error(String),
}
struct Player {
    id: String,
    path: PathBuf,
    directory: Option<Arc<tempfile::TempDir>>,
    rx: mpsc::Receiver<Update>,
    texture: Option<egui::TextureHandle>,
    position: u64,
    origin: u64,
    frame: u64,
    duration: u64,
    next: Instant,
    paused: bool,
    ended: bool,
}
fn decode(path: PathBuf, offset: u64, tx: &mpsc::SyncSender<Update>) -> Result<()> {
    if let Some(duration) = media::duration(&path) {
        tx.send(Update::Duration(duration))?;
    }
    let mut child=media::tool("ffmpeg")?.args(["-nostdin","-threads","3","-max_pixels","100000000","-ss"])
        .arg(format!("{:.3}",offset as f64/1000.)).arg("-i").arg(path)
        .args(["-map","0:V:0","-an","-vf",&format!("fps={FPS},scale={WIDTH}:{HEIGHT}:force_original_aspect_ratio=decrease,pad={WIDTH}:{HEIGHT}:(ow-iw)/2:(oh-ih)/2"),"-threads","1","-pix_fmt","rgb24","-f","rawvideo","pipe:1"])
        .stdout(Stdio::piped()).spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    let mut buf = vec![0; WIDTH * HEIGHT * 3];
    let mut frames = 0;
    while stdout.read_exact(&mut buf).is_ok() {
        if tx
            .send(Update::Frame(egui::ColorImage::from_rgb(
                [WIDTH, HEIGHT],
                &buf,
            )))
            .is_err()
        {
            let _ = child.kill();
            break;
        }
        frames += 1;
    }
    drop(stdout);
    let status = child.wait()?;
    ensure!(
        frames > 0 && status.success(),
        "Could not play this video with FFmpeg"
    );
    Ok(())
}
impl Player {
    fn start(
        id: String,
        path: PathBuf,
        directory: Option<Arc<tempfile::TempDir>>,
        position: u64,
    ) -> Self {
        let (tx, rx) = mpsc::sync_channel(2);
        let source = path.clone();
        let lease = directory.clone();
        std::thread::spawn(move || {
            let _lease = lease;
            let result = decode(source, position, &tx);
            let _ = tx.send(match result {
                Ok(()) => Update::End,
                Err(e) => Update::Error(e.to_string()),
            });
        });
        Self {
            id,
            path,
            directory,
            rx,
            texture: None,
            position,
            origin: position,
            frame: 0,
            duration: 0,
            next: Instant::now(),
            paused: false,
            ended: false,
        }
    }
    fn seek(&mut self, position: u64) {
        let mut next = Self::start(
            self.id.clone(),
            self.path.clone(),
            self.directory.clone(),
            position,
        );
        next.paused = self.paused;
        next.duration = self.duration;
        *self = next;
    }
    fn draw(&mut self, ui: &mut egui::Ui) -> Result<bool> {
        if (!self.paused || self.texture.is_none()) && !self.ended && Instant::now() >= self.next {
            match self.rx.try_recv() {
                Ok(Update::Duration(d)) => self.duration = d,
                Ok(Update::Frame(image)) => {
                    if let Some(texture) = &mut self.texture {
                        texture.set(image, egui::TextureOptions::LINEAR);
                        self.frame += 1;
                        self.position = self.origin + self.frame * 1000 / FPS;
                    } else {
                        self.texture = Some(ui.ctx().load_texture(
                            "movie",
                            image,
                            egui::TextureOptions::LINEAR,
                        ));
                    }
                    self.next = Instant::now() + Duration::from_secs_f64(1. / FPS as f64);
                }
                Ok(Update::End) => self.ended = true,
                Ok(Update::Error(s)) => return Err(eyre!(s)),
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err(eyre!("Video decoder stopped"));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(if self.ended {
                    "Replay"
                } else if self.paused {
                    "Resume"
                } else {
                    "Pause"
                })
                .clicked()
            {
                if self.ended {
                    self.seek(0);
                    self.paused = false;
                } else {
                    self.paused = !self.paused;
                }
            }
            ui.label(media::clock(self.position));
            if self.duration > 0 {
                ui.spacing_mut().slider_width = (ui.available_width() - 220.).clamp(100., 600.);
                let mut pos = self.position;
                let slider = ui.add(
                    egui::Slider::new(&mut pos, 0..=self.duration.saturating_sub(1000 / FPS + 1))
                        .show_value(false),
                );
                if slider.changed() {
                    self.position = pos;
                }
                if slider.drag_stopped() || slider.changed() && !slider.dragged() {
                    self.seek(pos);
                }
                ui.label(media::clock(self.duration));
            }
            ui.weak("Silent preview");
            close = ui.button("Stop").clicked();
        });
        let rect = ui.available_rect_before_wrap();
        if let Some(texture) = &self.texture {
            let size = texture.resolution_vec2();
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            ui.painter().image(
                texture.id(),
                egui::Rect::from_center_size(rect.center(), size * scale),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                egui::Color32::WHITE,
            );
        } else {
            ui.spinner();
        }
        if !self.ended && (!self.paused || self.texture.is_none()) {
            ui.ctx().request_repaint_after(
                self.next
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(5)),
            );
        }
        Ok(close)
    }
}

struct Poster {
    index: usize,
    path: tempfile::TempPath,
    duration: Option<u64>,
}
#[derive(Default)]
pub(super) struct Playback {
    player: Option<Player>,
    waiting: Option<(String, Arc<tempfile::TempDir>)>,
    posters: Option<mpsc::Receiver<Poster>>,
    files: Vec<tempfile::TempPath>,
}
impl Playback {
    pub fn stop_if_hidden(&mut self, visible: bool) {
        if !visible {
            self.player = None;
        }
    }
    pub fn local_previews(&mut self, session: &Session) {
        if !matches!(session.source, Source::Local { .. }) {
            return;
        }
        let videos: Vec<_> = session
            .shots
            .iter()
            .enumerate()
            .filter_map(|(i, shot)| {
                Some((
                    i,
                    shot.assets
                        .iter()
                        .find(|a| a.kind == Kind::Video)?
                        .path
                        .clone()?,
                ))
            })
            .collect();
        if videos.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(3);
        self.posters = Some(rx);
        std::thread::spawn(move || {
            for (index, path) in videos {
                let Ok(mut cmd) = media::tool("ffmpeg") else {
                    break;
                };
                let Ok(temp) = tempfile::Builder::new().suffix(".jpg").tempfile() else {
                    break;
                };
                let success = cmd
                    .args(["-threads", "2", "-max_pixels", "100000000", "-i"])
                    .arg(&path)
                    .args([
                        "-map",
                        "0:V:0",
                        "-frames:v",
                        "1",
                        "-vf",
                        "scale=960:960:force_original_aspect_ratio=decrease",
                        "-c:v",
                        "mjpeg",
                        "-y",
                    ])
                    .arg(temp.path())
                    .status()
                    .is_ok_and(|s| s.success());
                if success
                    && tx
                        .send(Poster {
                            index,
                            path: temp.into_temp_path(),
                            duration: media::duration(&path),
                        })
                        .is_err()
                {
                    break;
                }
            }
        });
    }
    pub fn poll(&mut self, session: Option<&mut Session>, ctx: &egui::Context) {
        if let (Some(rx), Some(session)) = (&self.posters, session) {
            loop {
                match rx.try_recv() {
                    Ok(p) => {
                        let shot = &mut session.shots[p.index];
                        shot.video_thumbnail = Some(p.path.to_path_buf());
                        shot.duration_ms = p.duration;
                        self.files.push(p.path);
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        ctx.request_repaint_after(Duration::from_millis(100));
                        break;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.posters = None;
                        break;
                    }
                }
            }
        }
    }
    pub fn ready(&mut self, id: String, path: PathBuf) {
        if let Some((expected, dir)) = self.waiting.take()
            && id == expected
        {
            self.player = Some(Player::start(id, path, Some(dir), 0));
        }
    }
    pub fn cancel(&mut self) {
        self.waiting = None;
        self.player = None;
    }
}
impl App {
    pub(super) fn video_view(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(asset) = self
            .session
            .as_ref()
            .and_then(|s| s.shots.get(self.selected))
            .and_then(|s| s.assets.iter().find(|a| a.kind == Kind::Video))
        else {
            self.playback.player = None;
            return false;
        };
        if let Some(player) = &mut self.playback.player {
            if asset.id == player.id {
                match player.draw(ui) {
                    Ok(false) => {
                        if player.duration > 0
                            && let Some(s) = self.session.as_mut()
                        {
                            s.shots[self.selected].duration_ms = Some(player.duration);
                        }
                        return true;
                    }
                    Ok(true) => {}
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            self.playback.player = None;
        }
        if ui
            .add_enabled(
                !self.camera_busy && self.import.is_none(),
                egui::Button::new(if asset.path.is_some() {
                    "Play video"
                } else {
                    "Download temporary copy and play"
                }),
            )
            .on_hover_text(format!(
                "{} · {:.1} MiB · silent playback",
                asset.name,
                asset.size as f64 / 1048576.
            ))
            .clicked()
        {
            let id = asset.id.clone();
            if let Some(path) = &asset.path {
                self.playback.player = Some(Player::start(id, path.clone(), None, 0));
            } else {
                match tempfile::tempdir() {
                    Ok(dir) => {
                        let directory = Arc::new(dir);
                        self.playback.waiting = Some((id.clone(), directory.clone()));
                        self.camera_busy = true;
                        self.camera_progress = 0.;
                        self.send(MtpRequest::PrepareVideo {
                            object_id: id,
                            directory,
                        });
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        }
        false
    }
}
