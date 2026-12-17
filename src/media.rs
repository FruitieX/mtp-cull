//! FFmpeg helpers used by MTP, folder preview and playback workers.
use color_eyre::eyre::{Result, eyre};
use std::path::Path;
use std::process::{Command, Stdio};

pub fn tool(name: &str) -> Result<Command> {
    let exe = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
        .find(|path| path.is_file())
        .ok_or_else(|| eyre!("{name} unavailable on PATH"))?;
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null()).stderr(Stdio::null()).args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "mov,matroska,avi,asf,flv",
    ]);
    Ok(cmd)
}

pub fn duration(path: &Path) -> Option<u64> {
    let output = tool("ffprobe")
        .ok()?
        .args(["-show_entries", "format=duration", "-of", "csv=p=0", "-i"])
        .arg(path)
        .output()
        .ok()?;
    let seconds = std::str::from_utf8(&output.stdout)
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()?;
    (seconds.is_finite() && seconds > 0.).then_some((seconds * 1000.) as u64)
}

pub fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
