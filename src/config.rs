//! Settings, model discovery and a tiny config store for whisper-tui.
//!
//! The config lives outside the repository at
//! `$XDG_CONFIG_HOME/whisper-tui/config.conf` (or `~/.config/...`), so running
//! `cargo clean` never throws away the last used options.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Whisper models should not live in `~/.cache` because that directory is
/// routinely cleared. This is the default model directory used by the TUI.
pub const DEFAULT_MODEL_DIR: &str = "/home/suckseed/Models/whisper";

pub const TASKS: &[&str] = &["transcribe", "translate"];
pub const FORMATS: &[&str] = &["all", "txt", "srt", "vtt", "tsv", "json"];
pub const DEVICES: &[&str] = &["cuda", "cpu", "mps"];

/// Default roots scanned for media when opening the fzf picker. Comma
/// separated. `~` is expanded; entries that do not exist are skipped.
pub const DEFAULT_SEARCH_DIRS: &str = "~/Videos,~/Downloads,~/Music,~/Documents,.";

/// Languages shown by the left/right selector. Any other whisper language code
/// (or full name) can still be typed manually with Enter.
pub const LANGUAGES: &[&str] = &[
    "auto", "id", "en", "ja", "ko", "zh", "es", "fr", "de", "ru", "pt", "ar", "hi", "it", "nl",
    "tr", "pl", "uk", "vi", "th", "ms", "tl",
];

/// Order used when listing models. Anything else is appended alphabetically.
pub const KNOWN_MODELS: &[&str] = &[
    "large-v3",
    "large-v3-turbo",
    "large-v2",
    "large-v1",
    "medium",
    "medium.en",
    "small",
    "small.en",
    "base",
    "base.en",
    "tiny",
    "tiny.en",
];

#[derive(Clone, Debug)]
pub struct Settings {
    pub model: String,
    pub model_dir: String,
    pub whisper_bin: String,
    pub task: String,
    pub language: String,
    pub output_format: String,
    pub output_dir: String,
    pub search_dirs: String,
    pub device: String,
    pub word_timestamps: bool,
    pub highlight_words: bool,
    pub fp16: bool,
    pub condition_on_previous_text: bool,
    pub verbose: bool,
    pub threads: String,
    pub temperature: String,
    pub beam_size: String,
    pub max_line_width: String,
    pub max_line_count: String,
    pub max_words_per_line: String,
    pub initial_prompt: String,
    pub clip_timestamps: String,
    pub hallucination_silence_threshold: String,
}

impl Default for Settings {
    fn default() -> Self {
        let model_dir = env::var("WHISPER_MODEL_DIR")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_MODEL_DIR.to_string());
        let model = pick_default_model(&model_dir);

        Self {
            model,
            model_dir,
            whisper_bin: env::var("WHISPER_BIN")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "whisper".to_string()),
            task: "transcribe".to_string(),
            language: "auto".to_string(),
            output_format: "all".to_string(),
            output_dir: ".".to_string(),
            search_dirs: DEFAULT_SEARCH_DIRS.to_string(),
            device: "cuda".to_string(),
            word_timestamps: false,
            highlight_words: false,
            fp16: true,
            condition_on_previous_text: true,
            verbose: false,
            threads: String::new(),
            temperature: String::new(),
            beam_size: String::new(),
            max_line_width: String::new(),
            max_line_count: String::new(),
            max_words_per_line: String::new(),
            initial_prompt: String::new(),
            clip_timestamps: String::new(),
            hallucination_silence_threshold: String::new(),
        }
    }
}

impl Settings {
    fn pairs(&self) -> Vec<(&'static str, String)> {
        vec![
            ("model", self.model.clone()),
            ("model_dir", self.model_dir.clone()),
            ("whisper_bin", self.whisper_bin.clone()),
            ("task", self.task.clone()),
            ("language", self.language.clone()),
            ("output_format", self.output_format.clone()),
            ("output_dir", self.output_dir.clone()),
            ("search_dirs", self.search_dirs.clone()),
            ("device", self.device.clone()),
            ("word_timestamps", self.word_timestamps.to_string()),
            ("highlight_words", self.highlight_words.to_string()),
            ("fp16", self.fp16.to_string()),
            (
                "condition_on_previous_text",
                self.condition_on_previous_text.to_string(),
            ),
            ("verbose", self.verbose.to_string()),
            ("threads", self.threads.clone()),
            ("temperature", self.temperature.clone()),
            ("beam_size", self.beam_size.clone()),
            ("max_line_width", self.max_line_width.clone()),
            ("max_line_count", self.max_line_count.clone()),
            ("max_words_per_line", self.max_words_per_line.clone()),
            ("initial_prompt", self.initial_prompt.clone()),
            ("clip_timestamps", self.clip_timestamps.clone()),
            (
                "hallucination_silence_threshold",
                self.hallucination_silence_threshold.clone(),
            ),
        ]
    }
}

pub struct Loaded {
    pub settings: Settings,
    pub files: Vec<PathBuf>,
}

pub fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn expand_path(input: &str) -> PathBuf {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return PathBuf::from(".");
    }
    if trimmed == "~" {
        return home_dir();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    PathBuf::from(trimmed)
}

pub fn config_path() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("whisper-tui").join("config.conf"))
}

/// Parse `~/.config/whisper-tui/config.conf`. Missing or malformed values are
/// ignored so a hand-edited file cannot stop the TUI from starting.
pub fn load() -> Loaded {
    let mut settings = Settings::default();
    let mut files = Vec::new();

    if let Some(path) = config_path() {
        if let Ok(text) = fs::read_to_string(path) {
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some((key, raw)) = line.split_once('=') else {
                    continue;
                };
                let key = key.trim();
                let value = unescape(raw.trim());
                match key {
                    "file" => {
                        let expanded = expand_path(&value);
                        if !expanded.as_os_str().is_empty() {
                            files.push(expanded);
                        }
                    }
                    "model" => settings.model = value,
                    "model_dir" => settings.model_dir = value,
                    "whisper_bin" => settings.whisper_bin = value,
                    "task" => settings.task = value,
                    "language" => settings.language = value,
                    "output_format" => settings.output_format = value,
                    "output_dir" => settings.output_dir = value,
                    "search_dirs" => settings.search_dirs = value,
                    "device" => settings.device = value,
                    "word_timestamps" => settings.word_timestamps = as_bool(&value),
                    "highlight_words" => settings.highlight_words = as_bool(&value),
                    "fp16" => settings.fp16 = as_bool(&value),
                    "condition_on_previous_text" => {
                        settings.condition_on_previous_text = as_bool(&value)
                    }
                    "verbose" => settings.verbose = as_bool(&value),
                    "threads" => settings.threads = value,
                    "temperature" => settings.temperature = value,
                    "beam_size" => settings.beam_size = value,
                    "max_line_width" => settings.max_line_width = value,
                    "max_line_count" => settings.max_line_count = value,
                    "max_words_per_line" => settings.max_words_per_line = value,
                    "initial_prompt" => settings.initial_prompt = value,
                    "clip_timestamps" => settings.clip_timestamps = value,
                    "hallucination_silence_threshold" => {
                        settings.hallucination_silence_threshold = value
                    }
                    _ => {}
                }
            }
        }
    }

    Loaded { settings, files }
}

pub fn save(settings: &Settings, files: &[PathBuf]) -> Result<PathBuf, String> {
    let path = config_path()
        .ok_or_else(|| "Could not determine the configuration directory".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
    }

    let mut out = String::new();
    out.push_str("# whisper-tui — generated automatically, safe to edit\n");
    for (key, value) in settings.pairs() {
        out.push_str(key);
        out.push('=');
        out.push_str(&escape(&value));
        out.push('\n');
    }
    for file in files {
        out.push_str("file=");
        out.push_str(&escape(&file.to_string_lossy()));
        out.push('\n');
    }

    fs::write(&path, out).map_err(|err| format!("Failed to write {}: {err}", path.display()))?;
    Ok(path)
}

/// Maximum number of recent files remembered in history.
pub const MAX_RECENT: usize = 200;

/// Recent files live in a separate file next to `config.conf`, so clearing
/// history never loses the current option settings, and vice versa.
pub fn history_path() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("whisper-tui").join("history.conf"))
}

pub fn load_recent() -> Vec<PathBuf> {
    let mut recent = Vec::new();
    if let Some(path) = history_path() {
        if let Ok(text) = fs::read_to_string(path) {
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some((key, raw)) = line.split_once('=') else {
                    continue;
                };
                if key.trim() != "recent" {
                    continue;
                }
                let value = unescape(raw.trim());
                if !value.is_empty() {
                    recent.push(expand_path(&value));
                }
            }
        }
    }
    recent
}

pub fn save_recent(files: &[PathBuf]) -> Result<PathBuf, String> {
    let path = history_path()
        .ok_or_else(|| "Could not determine the configuration directory".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
    }
    let mut out = String::new();
    out.push_str("# whisper-tui recent files — generated automatically, safe to edit\n");
    for file in files.iter().take(MAX_RECENT) {
        out.push_str("recent=");
        out.push_str(&escape(&file.to_string_lossy()));
        out.push('\n');
    }
    fs::write(&path, out).map_err(|err| format!("Failed to write {}: {err}", path.display()))?;
    Ok(path)
}

/// Move `paths` to the front of `recent`, de-duplicated, capped at MAX_RECENT.
pub fn merge_recent(recent: &mut Vec<PathBuf>, paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    let mut incoming: Vec<PathBuf> = paths.to_vec();
    incoming.retain(|p| !p.as_os_str().is_empty());
    if incoming.is_empty() {
        return;
    }
    let mut merged: Vec<PathBuf> = Vec::with_capacity(incoming.len() + recent.len());
    let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    // Most recently added first; preserve order within `paths`.
    incoming.reverse();
    for path in incoming {
        let key = canonical_key(&path);
        if seen.insert(key) {
            merged.push(path);
        }
    }
    for path in recent.iter() {
        let key = canonical_key(path);
        if seen.insert(key) {
            merged.push(path.clone());
        }
    }
    merged.truncate(MAX_RECENT);
    *recent = merged;
}

pub fn canonical_key(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Parse a comma-separated `search_dirs` list into existing directories.
pub fn search_roots(spec: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let dir = expand_path(part);
        if !dir.is_dir() {
            continue;
        }
        if seen.insert(canonical_key(&dir)) {
            roots.push(dir);
        }
    }
    roots
}

/// `turbo` and `large-v3-turbo` are aliases for the same weights file.
pub fn model_file(model: &str, model_dir: &str) -> Option<PathBuf> {
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    if model.contains('/') || model.ends_with(".pt") {
        let path = expand_path(model);
        return path.is_file().then_some(path);
    }
    let dir = expand_path(model_dir);
    let mut names = vec![model];
    if model == "turbo" || model == "large-v3-turbo" {
        names = vec!["large-v3-turbo", "turbo"];
    }
    names
        .iter()
        .map(|name| dir.join(format!("{name}.pt")))
        .find(|path| path.is_file())
}

/// Names of `.pt` files currently in the model directory, in display order.
pub fn discover_models(model_dir: &str) -> Vec<String> {
    let mut found = Vec::new();
    if let Ok(entries) = fs::read_dir(expand_path(model_dir)) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("pt") {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                found.push(stem.to_string());
            }
        }
    }
    found.sort_by(|left, right| {
        known_index(left)
            .unwrap_or(usize::MAX)
            .cmp(&known_index(right).unwrap_or(usize::MAX))
            .then_with(|| left.cmp(right))
    });
    found.dedup();
    found
}

/// Downloaded models first, then models whisper can fetch on demand.
pub fn model_choices(model_dir: &str) -> Vec<String> {
    let mut choices = discover_models(model_dir);
    for known in KNOWN_MODELS {
        if !choices.iter().any(|name| name == known) {
            choices.push((*known).to_string());
        }
    }
    choices
}

/// `turbo` and `large-v3-turbo` are aliases for the same weights.
pub fn model_present(model: &str, model_dir: &str) -> bool {
    model_file(model, model_dir).is_some()
}

pub fn is_executable_on_path(program: &str) -> Option<PathBuf> {
    let program = program.trim();
    if program.is_empty() {
        return None;
    }
    if program.contains('/') {
        let path = expand_path(program);
        return is_executable(&path).then_some(path);
    }
    let paths = env::var_os("PATH")?;
    for dir in env::split_paths(&paths) {
        let candidate = dir.join(program);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match fs::metadata(path) {
            Ok(meta) => meta.permissions().mode() & 0o111 != 0,
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn pick_default_model(model_dir: &str) -> String {
    let found = discover_models(model_dir);
    for preferred in ["large-v3", "large-v3-turbo", "turbo"] {
        if found.iter().any(|name| name == preferred) {
            return preferred.to_string();
        }
    }
    found
        .first()
        .cloned()
        .unwrap_or_else(|| "large-v3".to_string())
}

fn known_index(name: &str) -> Option<usize> {
    KNOWN_MODELS.iter().position(|known| *known == name)
}

fn as_bool(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_values_survive_a_roundtrip() {
        let value = "path with spaces\\dan\nbaris";
        assert_eq!(unescape(&escape(value)), value);
    }

    #[test]
    fn path_expansion_handles_home() {
        let home = home_dir();
        assert_eq!(expand_path("~/video.mp4"), home.join("video.mp4"));
        assert_eq!(expand_path("~"), home);
        assert_eq!(expand_path("  "), PathBuf::from("."));
    }

    #[test]
    fn alias_models_share_the_same_file() {
        let dir = std::env::temp_dir().join(format!("whisper-tui-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("large-v3-turbo.pt"), b"x").unwrap();
        let dir = dir.to_string_lossy().to_string();

        assert!(model_present("large-v3-turbo", &dir));
        assert!(model_present("turbo", &dir));

        let _ = std::fs::remove_dir_all(dir);
    }
}
