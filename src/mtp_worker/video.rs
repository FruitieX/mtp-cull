//! Camera video previews stay separate from verified originals and import plans.
use super::runtime::Backend;
use color_eyre::eyre::{Result, bail, ensure};
use std::io::{Read, Seek, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(super) const MAX_THUMBNAIL: usize = 4 * 1024 * 1024;
const PREFIX_LIMIT: u32 = 16 * 1024 * 1024;

pub(super) struct Thumbnail {
    pub path: std::path::PathBuf,
    pub duration_ms: Option<u64>,
    _temporary: Option<tempfile::TempPath>,
}

pub(super) fn thumbnail(
    backend: &impl Backend,
    asset: &super::RemoteAsset,
    cancel: &AtomicBool,
) -> Result<Thumbnail> {
    let path = backend
        .cache_directory()
        .filter(|_| asset.modified.is_some() && !asset.cache_key.starts_with("ephemeral-"))
        .map(|dir| super::staging::path(dir, asset).with_extension("thumb.jpg"));
    if let Some(path) = &path
        && let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.is_file()
        && meta.len() <= MAX_THUMBNAIL as u64
        && let Ok(bytes) = std::fs::read(path)
        && is_jpeg(&bytes)
    {
        let duration_ms = std::fs::read_to_string(path.with_extension("json"))
            .ok()
            .and_then(|s| s.parse().ok());
        return Ok(Thumbnail {
            path: path.clone(),
            duration_ms,
            _temporary: None,
        });
    }
    let id = &asset.object_id;
    let (bytes, duration_ms) = match backend.video_thumbnail(id) {
        Ok(data) if is_jpeg(&data) => (data, None),
        _ => {
            ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
            let ffmpeg = crate::media::tool("ffmpeg")?;
            let prefix = backend.video_prefix(id, PREFIX_LIMIT)?;
            extract(ffmpeg, &prefix, cancel)?
        }
    };
    if let Some(path) = path {
        let parent = path.parent().unwrap();
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(&bytes)?;
        file.persist(&path)?;
        if let Some(ms) = duration_ms {
            let mut sidecar = tempfile::NamedTempFile::new_in(parent)?;
            write!(sidecar, "{ms}")?;
            sidecar.persist(path.with_extension("json"))?;
        }
        Ok(Thumbnail {
            path,
            duration_ms,
            _temporary: None,
        })
    } else {
        let mut file = tempfile::Builder::new().suffix(".jpg").tempfile()?;
        file.write_all(&bytes)?;
        Ok(Thumbnail {
            path: file.path().into(),
            duration_ms,
            _temporary: Some(file.into_temp_path()),
        })
    }
}

fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_THUMBNAIL && bytes.starts_with(&[0xff, 0xd8, 0xff])
}

fn extract(mut cmd: Command, prefix: &[u8], cancel: &AtomicBool) -> Result<(Vec<u8>, Option<u64>)> {
    ensure!(
        !prefix.is_empty() && prefix.len() <= PREFIX_LIMIT as usize,
        "Invalid video prefix"
    );
    // MOV demuxers may need to seek within the header. Only this bounded
    // temporary file is passed to FFmpeg, never a camera or destination path.
    let mut input = tempfile::NamedTempFile::new()?;
    input.write_all(prefix)?;
    let mut output = tempfile::tempfile()?;
    let mut child = cmd
        .args([
            "-nostdin",
            "-threads",
            "2",
            "-max_pixels",
            "100000000",
            "-i",
        ])
        .arg(input.path())
        .args([
            "-map",
            "0:V:0",
            "-frames:v",
            "1",
            "-vf",
            "scale=960:960:force_original_aspect_ratio=decrease",
            "-threads",
            "1",
            "-c:v",
            "mjpeg",
            "-q:v",
            "3",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "Could not decode a video frame");
            break;
        }
        if cancel.load(Ordering::Relaxed) || start.elapsed() >= Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Video preview cancelled or timed out");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    output.rewind()?;
    let mut bytes = Vec::new();
    output
        .take(MAX_THUMBNAIL as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(is_jpeg(&bytes), "No usable video frame");
    Ok((bytes, crate::media::duration(input.path())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extracts_a_still_from_a_fast_start_movie() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clip.mov");
        let Ok(result) = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:size=640x360",
                "-frames:v",
                "1",
                "-c:v",
                "mpeg4",
                "-movflags",
                "+faststart",
            ])
            .arg(&path)
            .output()
        else {
            return;
        };
        assert!(result.status.success());
        let (bytes, _) = extract(
            crate::media::tool("ffmpeg").unwrap(),
            &std::fs::read(path).unwrap(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let frame = image::load_from_memory(&bytes).unwrap();
        assert_eq!((frame.width(), frame.height()), (960, 540));
    }
}
