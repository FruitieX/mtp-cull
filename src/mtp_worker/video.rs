//! Camera video previews stay separate from verified originals and import plans.
use super::runtime::Backend;
use color_eyre::eyre::{Result, bail, ensure, eyre};
use std::io::{Read, Seek, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(super) const MAX_THUMBNAIL: usize = 4 * 1024 * 1024;
const PREFIX_LIMIT: u32 = 16 * 1024 * 1024;

pub(super) fn thumbnail(
    backend: &impl Backend,
    id: &str,
    cancel: &AtomicBool,
) -> Result<tempfile::TempPath> {
    let bytes = match backend.video_thumbnail(id) {
        Ok(data) if is_jpeg(&data) => data,
        _ => {
            ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
            // Resolve before requesting any video data. Never search the current directory.
            let ffmpeg = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .filter(|dir| dir.is_absolute())
                .map(|dir| {
                    dir.join(if cfg!(windows) {
                        "ffmpeg.exe"
                    } else {
                        "ffmpeg"
                    })
                })
                .find(|path| path.is_file())
                .ok_or_else(|| eyre!("FFmpeg unavailable"))?;
            let prefix = backend.video_prefix(id, PREFIX_LIMIT)?;
            extract(&ffmpeg, &prefix, cancel)?
        }
    };
    let mut file = tempfile::Builder::new().suffix(".jpg").tempfile()?;
    file.write_all(&bytes)?;
    Ok(file.into_temp_path())
}

fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.len() <= MAX_THUMBNAIL && bytes.starts_with(&[0xff, 0xd8, 0xff])
}

fn extract(ffmpeg: &std::path::Path, prefix: &[u8], cancel: &AtomicBool) -> Result<Vec<u8>> {
    ensure!(
        !prefix.is_empty() && prefix.len() <= PREFIX_LIMIT as usize,
        "Invalid video prefix"
    );
    // MOV demuxers may need to seek within the header. Only this bounded
    // temporary file is passed to FFmpeg, never a camera or destination path.
    let mut input = tempfile::NamedTempFile::new()?;
    input.write_all(prefix)?;
    let mut output = tempfile::tempfile()?;
    let mut cmd = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .args([
            "-nostdin",
            "-v",
            "error",
            "-threads",
            "2",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "mov,matroska,avi,asf,flv",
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
    Ok(bytes)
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
        let bytes = extract(
            "ffmpeg".as_ref(),
            &std::fs::read(path).unwrap(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let frame = image::load_from_memory(&bytes).unwrap();
        assert_eq!((frame.width(), frame.height()), (960, 540));
    }
}
