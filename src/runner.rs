//! Runs the `whisper` CLI one file at a time and reports progress back to the
//! UI. Whisper is driven as a child process so this tool never needs to link
//! against PyTorch and always matches the user's installed whisper version.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::config::{self, Settings};

#[derive(Clone, Copy, Debug)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Debug)]
pub enum RunnerEvent {
    Command {
        command: String,
    },
    FileStarted {
        index: usize,
        duration: Option<f64>,
    },
    Line {
        stream: Stream,
        text: String,
    },
    Percent {
        value: f64,
    },
    FileDone {
        index: usize,
        success: bool,
        code: Option<i32>,
        cancelled: bool,
        elapsed: Duration,
    },
    AllDone {
        cancelled: bool,
        elapsed: Duration,
        failures: usize,
    },
    Fatal {
        message: String,
    },
}

pub fn start(
    settings: Settings,
    files: Vec<PathBuf>,
    cancel: Arc<AtomicBool>,
) -> Receiver<RunnerEvent> {
    let (tx, rx) = mpsc::channel();
    let cancel_flag = cancel.clone();

    thread::spawn(move || {
        let started = Instant::now();
        let mut cancelled_any = false;
        let mut failures = 0usize;

        for (index, file) in files.iter().enumerate() {
            if cancel_flag.load(Ordering::Relaxed) {
                cancelled_any = true;
                break;
            }

            let args = build_args(&settings, file);
            let command = display_command(&settings.whisper_bin, &args);
            let _ = tx.send(RunnerEvent::Command { command });

            // The progress bar only exists with --verbose False. With verbose
            // output we estimate progress from segment end timestamps instead,
            // which needs the real duration of the file. Probe *before* spawning
            // so the child cannot block on a full pipe while we measure it.
            let duration = if settings.verbose {
                probe_duration(file)
            } else {
                None
            };

            let mut builder = Command::new(&settings.whisper_bin);
            builder
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let mut child = match builder.spawn() {
                Ok(child) => child,
                Err(err) => {
                    let _ = tx.send(RunnerEvent::Fatal {
                        message: format!("Failed to run `{}`: {err}", settings.whisper_bin),
                    });
                    let _ = tx.send(RunnerEvent::FileDone {
                        index,
                        success: false,
                        code: None,
                        cancelled: false,
                        elapsed: Duration::ZERO,
                    });
                    failures += 1;
                    break;
                }
            };

            let _ = tx.send(RunnerEvent::FileStarted { index, duration });

            let mut readers = Vec::new();
            if let Some(stdout) = child.stdout.take() {
                readers.push(spawn_reader(stdout, Stream::Stdout, tx.clone(), duration));
            }
            if let Some(stderr) = child.stderr.take() {
                readers.push(spawn_reader(stderr, Stream::Stderr, tx.clone(), duration));
            }

            let file_started = Instant::now();
            let mut cancelled_here = false;
            let status = loop {
                if cancel_flag.load(Ordering::Relaxed) {
                    cancelled_here = true;
                    let _ = child.kill();
                }
                match child.try_wait() {
                    Ok(Some(status)) => break Some(status),
                    Ok(None) => thread::sleep(Duration::from_millis(50)),
                    Err(err) => {
                        let _ = tx.send(RunnerEvent::Fatal {
                            message: format!("Failed while waiting for whisper: {err}"),
                        });
                        break None;
                    }
                }
            };

            for reader in readers {
                let _ = reader.join();
            }

            let code = status.as_ref().and_then(|status| status.code());
            let success = status
                .as_ref()
                .map(|status| status.success())
                .unwrap_or(false)
                && !cancelled_here;
            if !success && !cancelled_here {
                failures += 1;
            }
            if cancelled_here {
                cancelled_any = true;
            }

            let _ = tx.send(RunnerEvent::FileDone {
                index,
                success,
                code,
                cancelled: cancelled_here,
                elapsed: file_started.elapsed(),
            });

            if cancelled_here {
                break;
            }
        }

        let _ = tx.send(RunnerEvent::AllDone {
            cancelled: cancelled_any,
            elapsed: started.elapsed(),
            failures,
        });
    });

    rx
}

fn spawn_reader<R: Read + Send + 'static>(
    mut reader: R,
    stream: Stream,
    tx: Sender<RunnerEvent>,
    duration: Option<f64>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut pending: Vec<u8> = Vec::new();

        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    let mut start = 0usize;
                    let mut i = 0usize;
                    while i < pending.len() {
                        let byte = pending[i];
                        if byte == b'\n' || byte == b'\r' {
                            let progress_line = byte == b'\r';
                            let text = String::from_utf8_lossy(&pending[start..i]).to_string();
                            handle_line(&tx, stream, &text, progress_line, duration);
                            start = i + 1;
                        }
                        i += 1;
                    }
                    if start > 0 {
                        pending.drain(..start);
                    }
                }
                Err(_) => break,
            }
        }

        if !pending.is_empty() {
            let text = String::from_utf8_lossy(&pending).to_string();
            handle_line(&tx, stream, &text, false, duration);
        }
    })
}

fn handle_line(
    tx: &Sender<RunnerEvent>,
    stream: Stream,
    raw: &str,
    progress_line: bool,
    duration: Option<f64>,
) {
    let text = strip_ansi(raw).trim().to_string();
    if text.is_empty() {
        return;
    }

    let is_tqdm = text.contains("%|");
    if is_tqdm {
        if let Some(value) = parse_percent(&text) {
            let _ = tx.send(RunnerEvent::Percent { value });
        }
        // tqdm redraws this line many times per second; keeping it out of the
        // log keeps the transcript readable.
        return;
    }

    if let Some(total) = duration {
        if let Some(value) = parse_timestamp_progress(&text, total) {
            let _ = tx.send(RunnerEvent::Percent { value });
        }
    }

    if !progress_line {
        let _ = tx.send(RunnerEvent::Line { stream, text });
    }
}

/// Progress from a tqdm line such as ` 42%|####      | 10/24 [00:03<00:04]`.
fn parse_percent(line: &str) -> Option<f64> {
    let percent_index = line.find('%')?;
    let prefix = &line[..percent_index];
    let digits: String = prefix
        .chars()
        .rev()
        .take_while(|ch| ch.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if digits.is_empty() {
        return None;
    }
    let value = digits.parse::<f64>().ok()?;
    (0.0..=100.0).contains(&value).then_some(value / 100.0)
}

/// Progress from a whisper segment line: `[00:01.000 --> 00:04.500] text`.
fn parse_timestamp_progress(line: &str, total: f64) -> Option<f64> {
    if total <= 0.0 || !line.starts_with('[') {
        return None;
    }
    let close = line.find(']')?;
    let inside = &line[1..close];
    let (_, end) = inside.split_once("-->")?;
    let seconds = parse_timestamp(end.trim())?;
    Some((seconds / total).clamp(0.0, 1.0))
}

fn parse_timestamp(value: &str) -> Option<f64> {
    let cleaned = value.replace(',', ".");
    let mut seconds = 0.0;
    for part in cleaned.split(':') {
        seconds = seconds * 60.0 + part.trim().parse::<f64>().ok()?;
    }
    Some(seconds)
}

fn probe_duration(file: &Path) -> Option<f64> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=nw=1:nk=1",
        ])
        .arg(file)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

/// Arguments are equivalent to:
///
/// ```text
/// whisper --model_dir DIR --model large-v3 --task transcribe \
///         --output_format all --output_dir . --device cuda video.mp4
/// ```
pub fn build_args(settings: &Settings, file: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();

    add_pair(
        &mut args,
        "--model_dir",
        &config::expand_path(&settings.model_dir).to_string_lossy(),
    );
    add_pair(&mut args, "--model", settings.model.trim());
    add_pair(&mut args, "--task", settings.task.trim());
    add_pair(&mut args, "--output_format", settings.output_format.trim());
    add_pair(
        &mut args,
        "--output_dir",
        &config::expand_path(&settings.output_dir).to_string_lossy(),
    );
    add_pair(&mut args, "--device", settings.device.trim());

    let language = settings.language.trim();
    if !language.is_empty() && language != "auto" {
        add_pair(&mut args, "--language", language);
    }

    add_pair(
        &mut args,
        "--verbose",
        if settings.verbose { "True" } else { "False" },
    );
    if settings.word_timestamps {
        add_pair(&mut args, "--word_timestamps", "True");
    }
    if settings.highlight_words {
        add_pair(&mut args, "--highlight_words", "True");
    }
    if !settings.fp16 {
        add_pair(&mut args, "--fp16", "False");
    }
    if !settings.condition_on_previous_text {
        add_pair(&mut args, "--condition_on_previous_text", "False");
    }

    add_optional(&mut args, "--threads", &settings.threads);
    add_optional(&mut args, "--temperature", &settings.temperature);
    add_optional(&mut args, "--beam_size", &settings.beam_size);
    add_optional(&mut args, "--max_line_width", &settings.max_line_width);
    add_optional(&mut args, "--max_line_count", &settings.max_line_count);
    add_optional(
        &mut args,
        "--max_words_per_line",
        &settings.max_words_per_line,
    );
    add_optional(&mut args, "--initial_prompt", &settings.initial_prompt);
    add_optional(&mut args, "--clip_timestamps", &settings.clip_timestamps);
    add_optional(
        &mut args,
        "--hallucination_silence_threshold",
        &settings.hallucination_silence_threshold,
    );

    args.push(file.as_os_str().to_os_string());
    args
}

fn add_pair(args: &mut Vec<OsString>, key: &str, value: &str) {
    args.push(OsString::from(key));
    args.push(OsString::from(value));
}

fn add_optional(args: &mut Vec<OsString>, key: &str, value: &str) {
    let value = value.trim();
    if !value.is_empty() {
        add_pair(args, key, value);
    }
}

pub fn display_command(program: &str, args: &[OsString]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(shell_quote(program));
    for arg in args {
        parts.push(shell_quote(&arg.to_string_lossy()));
    }
    parts.join(" ")
}

fn shell_quote(value: &str) -> String {
    let safe = !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "-_./:=+@%,".contains(ch));
    if safe {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

fn strip_ansi(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            if ch.is_control() && ch != '\t' {
                continue;
            }
            out.push(ch);
            continue;
        }

        match chars.peek() {
            Some('[') => {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            Some(_) => {
                chars.next();
            }
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Settings;

    #[test]
    fn builds_the_documented_command() {
        let settings = Settings {
            model: "large-v3".to_string(),
            model_dir: "/home/suckseed/Models/whisper".to_string(),
            output_format: "all".to_string(),
            output_dir: ".".to_string(),
            task: "transcribe".to_string(),
            language: "auto".to_string(),
            device: "cuda".to_string(),
            ..Default::default()
        };

        let args = build_args(&settings, Path::new("video files/demo.mp4"));
        let rendered: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();

        assert_eq!(
            rendered,
            vec![
                "--model_dir",
                "/home/suckseed/Models/whisper",
                "--model",
                "large-v3",
                "--task",
                "transcribe",
                "--output_format",
                "all",
                "--output_dir",
                ".",
                "--device",
                "cuda",
                "--verbose",
                "False",
                "video files/demo.mp4",
            ]
        );
    }

    #[test]
    fn parses_tqdm_percent() {
        assert_eq!(
            parse_percent(" 42%|####      | 10/24 [00:03<00:04]"),
            Some(0.42)
        );
        assert_eq!(
            parse_percent("100%|##########| 24/24 [00:10<00:00]"),
            Some(1.0)
        );
        assert_eq!(parse_percent("no percentage here"), None);
    }

    #[test]
    fn parses_segment_progress() {
        let line = "[00:01.000 --> 00:04.500] halo dunia";
        let value = parse_timestamp_progress(line, 9.0).unwrap();
        assert!((value - 0.5).abs() < 0.001);
        assert_eq!(parse_timestamp_progress("bukan segmen", 9.0), None);
    }

    #[test]
    fn quotes_paths_with_spaces() {
        assert_eq!(shell_quote("video.mp4"), "video.mp4");
        assert_eq!(shell_quote("video files/a.mp4"), "'video files/a.mp4'");
        assert_eq!(shell_quote("it's.mp4"), "'it'\\''s.mp4'");
    }

    #[test]
    fn strips_ansi_but_keeps_text() {
        assert_eq!(strip_ansi("\u{1b}[32mhalo\u{1b}[0m"), "halo");
    }
}
