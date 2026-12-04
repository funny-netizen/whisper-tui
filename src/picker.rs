//! Optional integration with `fzf` for adding files to the queue.
//!
//! `fzf` is not a hard dependency: when it is not installed the caller falls
//! back to the built-in add-files dialog. The TUI must suspend before calling
//! `pick_files` (leave raw mode + alternate screen) and resume afterwards.
//!
//! Candidates are produced in pure Rust (recent files + a media scan); fzf is
//! only the interactive filter/selector.

use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::config;

/// Extensions considered audio/video media for the candidate scan.
pub const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "avi", "flv", "wmv", "m4v", "mpg", "mpeg", "3gp", "ts", "m2ts",
    "mp4a", "m4a", "mp3", "wav", "flac", "ogg", "oga", "opus", "aac", "wma", "aiff", "aif", "mka",
];

/// Maximum number of filesystem entries collected from the scan.
pub const SCAN_LIMIT: usize = 20_000;

/// Scan depth used by the media scan.
pub const SCAN_DEPTH: usize = 4;

pub fn fzf_available() -> bool {
    config::is_executable_on_path("fzf").is_some()
}

/// Run `fzf --multi` over `candidates`. Returns selected paths, or an empty
/// vec when the user cancels. Requires the terminal to be suspended.
pub fn pick_files(candidates: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut args: Vec<String> = vec![
        "--multi".to_string(),
        "--read0".to_string(),
        "--print0".to_string(),
        "--no-sort".to_string(),
        "--prompt".to_string(),
        "Add files> ".to_string(),
        "--header".to_string(),
        "Tab toggle · Ctrl+A all · Enter add · Esc cancel".to_string(),
        "--bind".to_string(),
        "ctrl-a:select-all".to_string(),
    ];
    if config::is_executable_on_path("ffprobe").is_some() {
        args.push("--preview".to_string());
        args.push(
            "ffprobe -v error -show_entries format=duration:stream=codec_type,codec_name -of default=nw=1 {}"
                .to_string(),
        );
        args.push("--preview-window".to_string());
        args.push("down:3".to_string());
    }

    let mut child = Command::new("fzf")
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|err| format!("Failed to run fzf: {err}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        for path in candidates {
            // NUL-separated input matches --read0 and survives spaces/newlines.
            let _ = stdin.write_all(os_bytes(path.as_os_str()));
            let _ = stdin.write_all(&[0u8]);
        }
        // Drop stdin to signal EOF before waiting on output.
        drop(stdin);
    }

    let output = child
        .wait_with_output()
        .map_err(|err| format!("Failed while waiting for fzf: {err}"))?;

    // fzf exits non-zero on Esc / no match; that is a clean cancel, not error.
    if !output.status.success() {
        return Ok(Vec::new());
    }

    let mut selected = Vec::new();
    for chunk in output.stdout.split(|byte| *byte == 0u8) {
        if chunk.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(chunk).to_string();
        if !text.is_empty() {
            selected.push(PathBuf::from(text));
        }
    }
    Ok(selected)
}

#[cfg(unix)]
fn os_bytes(value: &OsStr) -> &[u8] {
    use std::os::unix::ffi::OsStrExt;
    value.as_bytes()
}

#[cfg(not(unix))]
fn os_bytes(value: &OsStr) -> &[u8] {
    // Best effort on non-Unix; paths with non-UTF8 bytes are rare.
    value.to_string_lossy().as_bytes()
}

/// Pure-Rust recursive scan for media files under `roots`. Does not follow
/// symlinks, skips hidden entries, stops at `SCAN_DEPTH` and `SCAN_LIMIT`.
pub fn scan_media(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        scan_dir(root, 0, &mut out);
        if out.len() >= SCAN_LIMIT {
            break;
        }
    }
    out
}

fn scan_dir(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if out.len() >= SCAN_LIMIT {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        if out.len() >= SCAN_LIMIT {
            break;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            if depth < SCAN_DEPTH {
                subdirs.push(path);
            }
        } else if file_type.is_file() && has_media_extension(&path) {
            out.push(path);
        }
    }
    for subdir in subdirs {
        scan_dir(&subdir, depth + 1, out);
        if out.len() >= SCAN_LIMIT {
            break;
        }
    }
}

fn has_media_extension(path: &Path) -> bool {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) => {
            let lower = ext.to_ascii_lowercase();
            MEDIA_EXTENSIONS.iter().any(|known| *known == lower)
        }
        None => false,
    }
}

/// Build the flattened candidate list: recent files first, then current queue,
/// then filesystem scan roots (already de-duplicated against recent/queue by
/// canonical path).
pub fn merge_candidates(
    recent: &[PathBuf],
    queued: &[PathBuf],
    scanned: Vec<PathBuf>,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for path in recent.iter().chain(queued.iter()).chain(scanned.iter()) {
        if !path.is_file() {
            continue;
        }
        if seen.insert(config::canonical_key(path)) {
            out.push(path.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_candidates_dedups_and_filters_missing() {
        let tmp = std::env::temp_dir().join(format!("wt-picker-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let real = tmp.join("clip.mp4");
        std::fs::write(&real, b"x").unwrap();

        let missing = tmp.join("nope.mp4");
        let merged = merge_candidates(
            std::slice::from_ref(&real),
            &[real.clone(), missing.clone()],
            vec![real.clone(), tmp.join("other.mp4")],
        );
        assert_eq!(merged, vec![real.clone()]);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
