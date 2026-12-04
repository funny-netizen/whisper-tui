//! Application state and input handling.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::TryRecvError;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, ListState};
use tui_textarea::TextArea;

use crate::config::{self, Settings};
use crate::runner::{self, RunnerEvent, Stream};
use crate::Cli;

const MAX_LOG_LINES: usize = 4000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Files,
    Options,
    Log,
}

impl Focus {
    fn next(self, delta: i32) -> Self {
        let order = [Focus::Files, Focus::Options, Focus::Log];
        let current = order.iter().position(|focus| *focus == self).unwrap_or(0) as i32;
        let next = (current + delta).rem_euclid(order.len() as i32) as usize;
        order[next]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Pending,
    Running,
    Ok,
    Failed,
    Cancelled,
}

impl FileStatus {
    pub fn glyph(self, tick: u64) -> &'static str {
        match self {
            FileStatus::Pending => "○",
            FileStatus::Running => ["◐", "◓", "◑", "◒"][(tick as usize) % 4],
            FileStatus::Ok => "✓",
            FileStatus::Failed => "✗",
            FileStatus::Cancelled => "−",
        }
    }

    pub fn color(self) -> Color {
        match self {
            FileStatus::Pending => Color::DarkGray,
            FileStatus::Running => Color::Cyan,
            FileStatus::Ok => Color::Green,
            FileStatus::Failed => Color::Red,
            FileStatus::Cancelled => Color::Yellow,
        }
    }
}

pub struct FileItem {
    pub path: PathBuf,
    pub status: FileStatus,
}

#[derive(Clone, Copy, Debug)]
pub enum LogKind {
    Info,
    Warn,
    Error,
    Cmd,
    Out,
    Err,
    Transcript,
}

impl LogKind {
    pub fn color(self) -> Color {
        match self {
            LogKind::Info => Color::Green,
            LogKind::Warn => Color::Yellow,
            LogKind::Error => Color::Red,
            LogKind::Cmd => Color::Cyan,
            LogKind::Out => Color::Gray,
            LogKind::Err => Color::DarkGray,
            LogKind::Transcript => Color::LightYellow,
        }
    }
}

pub struct LogLine {
    pub kind: LogKind,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Model,
    ModelDir,
    WhisperBin,
    Task,
    Language,
    OutputFormat,
    OutputDir,
    SearchDirs,
    Device,
    WordTimestamps,
    HighlightWords,
    Fp16,
    ConditionOnPreviousText,
    Verbose,
    Threads,
    Temperature,
    BeamSize,
    MaxLineWidth,
    MaxLineCount,
    MaxWordsPerLine,
    InitialPrompt,
    ClipTimestamps,
    HallucinationSilenceThreshold,
}

pub const FIELDS: &[Field] = &[
    Field::Model,
    Field::ModelDir,
    Field::WhisperBin,
    Field::Task,
    Field::Language,
    Field::OutputFormat,
    Field::OutputDir,
    Field::SearchDirs,
    Field::Device,
    Field::WordTimestamps,
    Field::HighlightWords,
    Field::Fp16,
    Field::ConditionOnPreviousText,
    Field::Verbose,
    Field::Threads,
    Field::Temperature,
    Field::BeamSize,
    Field::MaxLineWidth,
    Field::MaxLineCount,
    Field::MaxWordsPerLine,
    Field::InitialPrompt,
    Field::ClipTimestamps,
    Field::HallucinationSilenceThreshold,
];

impl Field {
    pub fn label(self) -> &'static str {
        match self {
            Field::Model => "Model",
            Field::ModelDir => "Model dir",
            Field::WhisperBin => "Whisper binary",
            Field::Task => "Task",
            Field::Language => "Language",
            Field::OutputFormat => "Output format",
            Field::OutputDir => "Output dir",
            Field::SearchDirs => "Search dirs",
            Field::Device => "Device",
            Field::WordTimestamps => "Word timestamps",
            Field::HighlightWords => "Highlight words",
            Field::Fp16 => "FP16",
            Field::ConditionOnPreviousText => "Condition on previous",
            Field::Verbose => "Verbose",
            Field::Threads => "Threads",
            Field::Temperature => "Temperature",
            Field::BeamSize => "Beam size",
            Field::MaxLineWidth => "Max line width",
            Field::MaxLineCount => "Max line count",
            Field::MaxWordsPerLine => "Max words per line",
            Field::InitialPrompt => "Initial prompt",
            Field::ClipTimestamps => "Clip timestamps",
            Field::HallucinationSilenceThreshold => "Hallucination silence",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Field::Model => {
                "Model name or a .pt file path. A model that is not present is downloaded automatically into the model dir."
            }
            Field::ModelDir => {
                "Whisper model folder. Defaults to /home/suckseed/Models/whisper so it survives cleaning of ~/.cache."
            }
            Field::WhisperBin => {
                "The whisper command to run. An absolute path to a venv executable or a name on PATH."
            }
            Field::Task => "transcribe = keep the source language, translate = translate into English.",
            Field::Language => {
                "Audio language code (id, en, ja, ...). Choose auto to let whisper detect it."
            }
            Field::OutputFormat => "all produces txt, vtt, srt, tsv, and json at once.",
            Field::OutputDir => "Folder for the transcripts. Created automatically if missing.",
            Field::SearchDirs => {
                "Comma-separated folders scanned for media when you press Ctrl+F to pick files with fzf."
            }
            Field::Device => "cuda for NVIDIA GPUs, cpu for the processor, mps for Apple Silicon.",
            Field::WordTimestamps => {
                "Timestamp for every word. Required for highlighting and line limits."
            }
            Field::HighlightWords => {
                "Underline each word in srt/vtt. Enables word timestamps automatically."
            }
            Field::Fp16 => {
                "Saves VRAM and is faster on GPU. Disable it if output breaks or you use CPU."
            }
            Field::ConditionOnPreviousText => {
                "Use previous text as context. Disable if whisper gets stuck repeating."
            }
            Field::Verbose => {
                "Show transcript chunks while running. The progress bar only appears when verbose is off."
            }
            Field::Threads => "Number of PyTorch threads for CPU. Leave empty for the whisper default.",
            Field::Temperature => "Sampling temperature. Leave empty for the default of 0.",
            Field::BeamSize => "Number of beams when temperature is 0. Leave empty for the default of 5.",
            Field::MaxLineWidth => {
                "Maximum characters per subtitle line (requires word timestamps)."
            }
            Field::MaxLineCount => {
                "Maximum lines per subtitle segment (requires word timestamps)."
            }
            Field::MaxWordsPerLine => {
                "Maximum words per subtitle line (requires word timestamps)."
            }
            Field::InitialPrompt => {
                "Seed text, for example a list of technical terms, to keep spelling consistent."
            }
            Field::ClipTimestamps => {
                "Seconds to process: start,end,start,end,... Leave empty for the whole file."
            }
            Field::HallucinationSilenceThreshold => {
                "Skip silences longer than N seconds when hallucinations are detected (requires word timestamps)."
            }
        }
    }

    pub fn is_bool(self) -> bool {
        matches!(
            self,
            Field::WordTimestamps
                | Field::HighlightWords
                | Field::Fp16
                | Field::ConditionOnPreviousText
                | Field::Verbose
        )
    }

    pub fn is_editable(self) -> bool {
        !self.is_bool() && !matches!(self, Field::Task | Field::OutputFormat | Field::Device)
    }
}

pub struct Message {
    text: String,
    error: bool,
    at: Instant,
}

pub struct RunSummary {
    pub cancelled: bool,
    pub failures: usize,
}

pub struct Progress {
    pub total: usize,
    pub index: Option<usize>,
    pub current: f64,
    pub overall: f64,
    pub started: Option<Instant>,
    pub finished: Option<Duration>,
}

impl Progress {
    fn new(total: usize) -> Self {
        Self {
            total,
            index: None,
            current: 0.0,
            overall: 0.0,
            started: Some(Instant::now()),
            finished: None,
        }
    }

    pub fn set_current(&mut self, value: f64) {
        self.current = value.clamp(0.0, 1.0);
        if let Some(index) = self.index {
            let total = self.total.max(1) as f64;
            self.overall = ((index as f64 + self.current) / total).clamp(0.0, 1.0);
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.finished.unwrap_or_else(|| {
            self.started
                .map(|start| start.elapsed())
                .unwrap_or_default()
        })
    }
}

pub enum Popup {
    Help,
    Edit {
        field: Field,
        area: TextArea<'static>,
    },
    AddFiles {
        area: TextArea<'static>,
    },
    /// Fuzzy model chooser. `filter` is a single-line text area; `selected`
    /// indexes the filtered list (not including any non-model rows).
    ModelPicker {
        filter: TextArea<'static>,
        selected: usize,
    },
    /// Yes/no confirmation before a destructive action.
    Confirm {
        message: String,
        action: ConfirmAction,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConfirmAction {
    ClearQueue,
    ClearHistory,
}

/// A model row in the picker.
#[derive(Clone, Debug)]
pub struct ModelEntry {
    pub name: String,
    pub present: bool,
    pub size: Option<u64>,
    /// `turbo` / `large-v3-turbo` share one file; `turbo` is flagged alias.
    pub alias_of: Option<String>,
}

impl ModelEntry {
    pub fn status_label(&self) -> &'static str {
        if self.present {
            "[ready]"
        } else {
            "[download]"
        }
    }
}

pub struct RunState {
    pub rx: std::sync::mpsc::Receiver<RunnerEvent>,
    pub cancel: Arc<std::sync::atomic::AtomicBool>,
}

pub struct App {
    pub settings: Settings,
    pub files: Vec<FileItem>,
    pub focus: Focus,
    pub file_state: ListState,
    pub option_state: ListState,
    pub log: Vec<LogLine>,
    pub log_scroll: usize,
    pub popup: Option<Popup>,
    pub help_scroll: u16,
    pub message: Option<Message>,
    pub run: Option<RunState>,
    pub progress: Progress,
    pub last_outcome: Option<RunSummary>,
    pub quit_when_done: bool,
    pub should_quit: bool,
    pub tick: u64,
    /// Most recently used files, most recent first. Persisted in history.conf.
    pub recent: Vec<PathBuf>,
    /// Set by key handling; `main` runs the fzf picker after the event so it
    /// can suspend and resume the terminal safely.
    pub pending_fzf: bool,
}

impl App {
    pub fn new(cli: Cli) -> Self {
        let loaded = config::load();
        let mut settings = loaded.settings;

        if let Some(value) = cli.model {
            settings.model = value;
        }
        if let Some(value) = cli.model_dir {
            settings.model_dir = value;
        }
        if let Some(value) = cli.output_dir {
            settings.output_dir = value;
        }
        if let Some(value) = cli.output_format {
            settings.output_format = value;
        }
        if let Some(value) = cli.task {
            settings.task = value;
        }
        if let Some(value) = cli.language {
            settings.language = value;
        }
        if let Some(value) = cli.device {
            settings.device = value;
        }
        if let Some(value) = cli.search_dirs {
            settings.search_dirs = value;
        }
        if let Some(value) = cli.whisper_bin {
            settings.whisper_bin = value;
        }

        let paths = if cli.files.is_empty() {
            loaded.files
        } else {
            cli.files
        };
        let paths = expand_cli_paths(paths);
        let files: Vec<FileItem> = paths
            .into_iter()
            .map(|path| FileItem {
                path,
                status: FileStatus::Pending,
            })
            .collect();

        let mut file_state = ListState::default();
        if !files.is_empty() {
            file_state.select(Some(0));
        }
        let mut option_state = ListState::default();
        option_state.select(Some(0));

        let mut recent = config::load_recent();

        let mut app = Self {
            settings,
            files,
            focus: Focus::Files,
            file_state,
            option_state,
            log: Vec::new(),
            log_scroll: 0,
            popup: None,
            help_scroll: 0,
            message: None,
            run: None,
            progress: Progress::new(1),
            last_outcome: None,
            quit_when_done: false,
            should_quit: false,
            tick: 0,
            recent: Vec::new(),
            pending_fzf: false,
        };

        // Merge any files supplied on the command line / restored from config
        // into recent history without losing previously stored entries.
        let queued: Vec<PathBuf> = app.files.iter().map(|file| file.path.clone()).collect();
        config::merge_recent(&mut recent, &queued);
        app.recent = recent;

        app.log_startup();
        app
    }

    fn log_startup(&mut self) {
        self.log_info(format!(
            "whisper-tui {} — TUI wrapper for openai-whisper",
            env!("CARGO_PKG_VERSION")
        ));

        match config::is_executable_on_path(&self.settings.whisper_bin) {
            Some(path) => self.log_info(format!("whisper found: {}", path.display())),
            None => self.log_error(format!(
                "`{}` not found on PATH. Set the Whisper binary option.",
                self.settings.whisper_bin
            )),
        }

        if config::is_executable_on_path("ffmpeg").is_none() {
            self.log_warn("ffmpeg not found; whisper needs ffmpeg to read media.");
        }
        if config::is_executable_on_path("ffprobe").is_none() {
            self.log_warn("ffprobe not found; verbose-mode progress will be estimated.");
        }

        let models = config::discover_models(&self.settings.model_dir);
        self.log_info(format!(
            "Model dir: {} ({} .pt model(s))",
            self.settings.model_dir,
            models.len()
        ));
        if !config::model_present(&self.settings.model, &self.settings.model_dir) {
            self.log_warn(format!(
                "Model `{}` is not present; whisper will download it into the model dir on first use.",
                self.settings.model
            ));
        }

        let missing = self
            .files
            .iter()
            .filter(|file| !file.path.is_file())
            .count();
        if missing > 0 {
            self.log_warn(format!("{missing} file(s) in the list were not found."));
        }

        self.log_info("Press ? for help. Press F5 to start.");
    }

    pub fn tick(&mut self) {
        self.tick = self.tick.wrapping_add(1);

        if let Some(message) = &self.message {
            if message.at.elapsed() > Duration::from_secs(6) {
                self.message = None;
            }
        }

        let mut events = Vec::new();
        let mut disconnected = false;
        if let Some(run) = &self.run {
            loop {
                match run.rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }

        for event in events {
            self.handle_runner_event(event);
        }

        if disconnected && self.run.is_some() {
            self.run = None;
            self.progress.finished = Some(self.progress.elapsed());
            self.log_error("Connection to the whisper process was lost.");
            self.set_message("The whisper process stopped without a final status", true);
            if self.quit_when_done {
                self.should_quit = true;
            }
        }
    }

    fn handle_runner_event(&mut self, event: RunnerEvent) {
        match event {
            RunnerEvent::Command { command } => {
                self.log_cmd(command);
            }
            RunnerEvent::FileStarted { index, duration } => {
                if let Some(file) = self.files.get_mut(index) {
                    file.status = FileStatus::Running;
                }
                self.progress.index = Some(index);
                self.progress.current = 0.0;
                self.progress.overall =
                    (index as f64 / self.progress.total.max(1) as f64).clamp(0.0, 1.0);

                let name = self
                    .files
                    .get(index)
                    .map(|file| display_name(&file.path))
                    .unwrap_or_else(|| format!("#{index}"));
                let extra = duration
                    .map(|seconds| format!(" ({})", format_clock(Duration::from_secs_f64(seconds))))
                    .unwrap_or_default();
                self.log_info(format!("Started: {name}{extra}"));
            }
            RunnerEvent::Line { stream, text } => {
                let kind = match stream {
                    Stream::Stdout => LogKind::Out,
                    Stream::Stderr if text.starts_with('[') && text.contains("-->") => {
                        LogKind::Transcript
                    }
                    Stream::Stderr
                        if text.contains("Traceback")
                            || text.contains("Error")
                            || text.contains("error") =>
                    {
                        LogKind::Error
                    }
                    Stream::Stderr => LogKind::Err,
                };
                self.push_log(kind, text);
            }
            RunnerEvent::Percent { value } => {
                self.progress.set_current(value);
            }
            RunnerEvent::FileDone {
                index,
                success,
                code,
                cancelled,
                elapsed,
            } => {
                let status = if cancelled {
                    FileStatus::Cancelled
                } else if success {
                    FileStatus::Ok
                } else {
                    FileStatus::Failed
                };
                if let Some(file) = self.files.get_mut(index) {
                    file.status = status;
                }
                self.progress.current = 1.0;
                self.progress.index = Some(index);
                self.progress.overall =
                    (((index + 1) as f64) / self.progress.total.max(1) as f64).clamp(0.0, 1.0);

                let name = self
                    .files
                    .get(index)
                    .map(|file| display_name(&file.path))
                    .unwrap_or_else(|| format!("#{index}"));
                let took = format_clock(elapsed);
                if cancelled {
                    self.log_warn(format!("Cancelled: {name} ({took})"));
                } else if success {
                    self.log_info(format!("Finished: {name} ({took})"));
                } else {
                    let code = code
                        .map(|code| format!("exit {code}"))
                        .unwrap_or_else(|| "no exit code".to_string());
                    self.log_error(format!("Failed: {name} ({code}, {took})"));
                }
            }
            RunnerEvent::AllDone {
                cancelled,
                elapsed,
                failures,
            } => {
                self.progress.finished = Some(elapsed);
                self.progress.index = None;
                if !cancelled {
                    self.progress.overall = 1.0;
                }
                self.last_outcome = Some(RunSummary {
                    cancelled,
                    failures,
                });
                self.run = None;

                if cancelled {
                    self.log_warn("Queue cancelled.");
                } else if failures > 0 {
                    self.log_error(format!(
                        "Finished with {failures} file(s) failed in {}.",
                        format_clock(elapsed)
                    ));
                } else {
                    self.log_info(format!("All files finished in {}.", format_clock(elapsed)));
                }

                if self.quit_when_done {
                    self.should_quit = true;
                }
            }
            RunnerEvent::Fatal { message } => {
                self.log_error(message);
            }
        }
    }

    pub fn handle_event(&mut self, event: Event) {
        match event {
            Event::Key(key) => {
                if key.kind != crossterm::event::KeyEventKind::Release {
                    self.on_key(key);
                }
            }
            Event::Paste(text) => self.on_paste(text),
            _ => {}
        }
    }

    fn on_paste(&mut self, text: String) {
        if let Some(popup) = self.popup.take() {
            match popup {
                Popup::Help => {
                    self.popup = Some(Popup::Help);
                }
                Popup::Edit { field, mut area } => {
                    area.insert_str(text);
                    self.popup = Some(Popup::Edit { field, area });
                }
                Popup::AddFiles { mut area } => {
                    area.insert_str(text);
                    self.popup = Some(Popup::AddFiles { area });
                }
                Popup::ModelPicker {
                    mut filter,
                    selected,
                } => {
                    filter.insert_str(text);
                    let selected = clamp_selection(
                        selected,
                        filtered_models(&self.model_entries(), &filter_text(&filter)).len(),
                    );
                    self.popup = Some(Popup::ModelPicker { filter, selected });
                }
                // Confirm dialogs ignore pasted text.
                Popup::Confirm { message, action } => {
                    self.popup = Some(Popup::Confirm { message, action });
                }
            }
            return;
        }

        if self.focus == Focus::Files {
            self.open_add_files(text);
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        if let Some(popup) = self.popup.take() {
            match popup {
                Popup::Help => {
                    let mut keep = true;
                    match key.code {
                        KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('q') | KeyCode::Char('?') => {
                            keep = false
                        }
                        KeyCode::Up => self.help_scroll = self.help_scroll.saturating_sub(1),
                        KeyCode::Down => self.help_scroll = self.help_scroll.saturating_add(1),
                        KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(10),
                        KeyCode::PageDown => self.help_scroll = self.help_scroll.saturating_add(10),
                        _ => {}
                    }
                    if keep {
                        self.popup = Some(Popup::Help);
                    }
                }
                Popup::Edit { field, mut area } => {
                    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                    let commit =
                        key.code == KeyCode::F(2) || (ctrl && key.code == KeyCode::Char('s'));
                    if key.code == KeyCode::Esc {
                        return;
                    }
                    if commit || key.code == KeyCode::Enter {
                        let value = area.lines().join("\n");
                        self.apply_edit(field, value);
                        return;
                    }
                    area.input(key);
                    self.popup = Some(Popup::Edit { field, area });
                }
                Popup::AddFiles { mut area } => {
                    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                    if key.code == KeyCode::Esc {
                        return;
                    }
                    if key.code == KeyCode::F(2) || (ctrl && key.code == KeyCode::Char('s')) {
                        let text = area.lines().join("\n");
                        let added = self.add_paths(&text);
                        if added > 0 {
                            self.log_info(format!("{added} file(s) added."));
                            self.set_message(format!("{added} file(s) added"), false);
                        } else {
                            self.set_message("No files were added", true);
                        }
                        return;
                    }
                    area.input(key);
                    self.popup = Some(Popup::AddFiles { area });
                }
                Popup::ModelPicker {
                    mut filter,
                    selected,
                } => {
                    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                    match key.code {
                        KeyCode::Esc => return,
                        // Ctrl+E switches to manual model entry for custom names/paths.
                        KeyCode::Char('e') if ctrl => {
                            self.open_edit(Field::Model);
                            return;
                        }
                        KeyCode::Enter => {
                            let entries =
                                filtered_models(&self.model_entries(), &filter_text(&filter));
                            let index = clamp_selection(selected, entries.len());
                            if let Some(entry) = entries.get(index) {
                                let name = entry.name.clone();
                                self.apply_edit(Field::Model, name);
                            }
                            return;
                        }
                        KeyCode::Up => {
                            let len =
                                filtered_models(&self.model_entries(), &filter_text(&filter)).len();
                            let selected = clamp_selection(selected.saturating_sub(1), len);
                            self.popup = Some(Popup::ModelPicker { filter, selected });
                            return;
                        }
                        KeyCode::Down => {
                            let len =
                                filtered_models(&self.model_entries(), &filter_text(&filter)).len();
                            let selected = clamp_selection(selected + 1, len);
                            self.popup = Some(Popup::ModelPicker { filter, selected });
                            return;
                        }
                        _ => {
                            filter.input(key);
                            let len =
                                filtered_models(&self.model_entries(), &filter_text(&filter)).len();
                            self.popup = Some(Popup::ModelPicker {
                                filter,
                                selected: clamp_selection(0, len),
                            });
                            return;
                        }
                    }
                }
                Popup::Confirm { action, .. } => {
                    match key.code {
                        KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                            self.confirm(action);
                        }
                        _ => {}
                    }
                    // Esc / 'n' / anything else just closes; destructive only on 'y'.
                    return;
                }
            }
            return;
        }

        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let running = self.run.is_some();

        match key.code {
            KeyCode::Char('c') if ctrl => {
                self.request_quit();
                return;
            }
            KeyCode::F(10) => {
                self.request_quit();
                return;
            }
            KeyCode::Char('q') => {
                self.request_quit();
                return;
            }
            KeyCode::F(1) | KeyCode::Char('?') => {
                self.help_scroll = 0;
                self.popup = Some(Popup::Help);
                return;
            }
            KeyCode::F(5) => {
                self.start_run();
                return;
            }
            KeyCode::Char('r') if ctrl => {
                self.start_run();
                return;
            }
            KeyCode::F(6) => {
                self.cancel_run();
                return;
            }
            KeyCode::Esc if running => {
                self.cancel_run();
                return;
            }
            KeyCode::Char('s') if ctrl => {
                self.save_config(true);
                return;
            }
            KeyCode::Char('a') => {
                self.open_add_files(String::new());
                return;
            }
            // Ctrl+F in the Files panel: pick files with fzf (if installed).
            KeyCode::Char('f') if ctrl && self.focus == Focus::Files => {
                if self.run.is_some() {
                    self.set_message("Cannot add files while a job is running", true);
                } else {
                    self.pending_fzf = true;
                }
                return;
            }
            KeyCode::Tab => {
                self.focus = self.focus.next(1);
                return;
            }
            KeyCode::BackTab => {
                self.focus = self.focus.next(-1);
                return;
            }
            _ => {}
        }

        match self.focus {
            Focus::Files => self.on_key_files(key),
            Focus::Options => self.on_key_options(key),
            Focus::Log => self.on_key_log(key),
        }
    }

    fn on_key_files(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => self.move_file(-1),
            KeyCode::Down => self.move_file(1),
            KeyCode::Home => {
                if !self.files.is_empty() {
                    self.file_state.select(Some(0));
                }
            }
            KeyCode::End => {
                if !self.files.is_empty() {
                    self.file_state.select(Some(self.files.len() - 1));
                }
            }
            KeyCode::Char('d') => self.remove_file(),
            // `c` clears just the queue; `C` clears history too. Both confirm.
            KeyCode::Char('c') => self.open_confirm_clear(ConfirmAction::ClearQueue),
            KeyCode::Char('C') => self.open_confirm_clear(ConfirmAction::ClearHistory),
            _ => {}
        }
    }

    fn on_key_options(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => self.move_option(-1),
            KeyCode::Down => self.move_option(1),
            KeyCode::Home => self.option_state.select(Some(0)),
            KeyCode::End => self.option_state.select(Some(FIELDS.len() - 1)),
            KeyCode::Left => self.cycle_field(-1),
            KeyCode::Right => self.cycle_field(1),
            KeyCode::Char(' ') => self.toggle_or_cycle(),
            KeyCode::Enter => self.activate_field(),
            // `e` on the Model row opens manual text entry for custom names/paths.
            KeyCode::Char('e') if self.selected_field() == Field::Model => {
                self.open_edit(Field::Model)
            }
            _ => {}
        }
    }

    fn on_key_log(&mut self, key: KeyEvent) {
        let max = self.log.len().saturating_sub(1);
        match key.code {
            KeyCode::Up => self.log_scroll = (self.log_scroll + 1).min(max),
            KeyCode::Down => self.log_scroll = self.log_scroll.saturating_sub(1),
            KeyCode::PageUp => self.log_scroll = (self.log_scroll + 10).min(max),
            KeyCode::PageDown => self.log_scroll = self.log_scroll.saturating_sub(10),
            KeyCode::Home => self.log_scroll = max,
            KeyCode::End => self.log_scroll = 0,
            _ => {}
        }
    }

    fn selected_field(&self) -> Field {
        let index = self.option_state.selected().unwrap_or(0);
        FIELDS.get(index).copied().unwrap_or(Field::Model)
    }

    fn move_option(&mut self, delta: i32) {
        let current = self.option_state.selected().unwrap_or(0) as i32;
        let next = (current + delta).rem_euclid(FIELDS.len() as i32) as usize;
        self.option_state.select(Some(next));
    }

    fn move_file(&mut self, delta: i32) {
        if self.files.is_empty() {
            self.file_state.select(None);
            return;
        }
        let current = self.file_state.selected().unwrap_or(0) as i32;
        let next = (current + delta).rem_euclid(self.files.len() as i32) as usize;
        self.file_state.select(Some(next));
    }

    pub fn field_raw(&self, field: Field) -> String {
        let settings = &self.settings;
        match field {
            Field::Model => settings.model.clone(),
            Field::ModelDir => settings.model_dir.clone(),
            Field::WhisperBin => settings.whisper_bin.clone(),
            Field::Task => settings.task.clone(),
            Field::Language => settings.language.clone(),
            Field::OutputFormat => settings.output_format.clone(),
            Field::OutputDir => settings.output_dir.clone(),
            Field::SearchDirs => settings.search_dirs.clone(),
            Field::Device => settings.device.clone(),
            Field::WordTimestamps => settings.word_timestamps.to_string(),
            Field::HighlightWords => settings.highlight_words.to_string(),
            Field::Fp16 => settings.fp16.to_string(),
            Field::ConditionOnPreviousText => settings.condition_on_previous_text.to_string(),
            Field::Verbose => settings.verbose.to_string(),
            Field::Threads => settings.threads.clone(),
            Field::Temperature => settings.temperature.clone(),
            Field::BeamSize => settings.beam_size.clone(),
            Field::MaxLineWidth => settings.max_line_width.clone(),
            Field::MaxLineCount => settings.max_line_count.clone(),
            Field::MaxWordsPerLine => settings.max_words_per_line.clone(),
            Field::InitialPrompt => settings.initial_prompt.clone(),
            Field::ClipTimestamps => settings.clip_timestamps.clone(),
            Field::HallucinationSilenceThreshold => {
                settings.hallucination_silence_threshold.clone()
            }
        }
    }

    pub fn field_display(&self, field: Field) -> String {
        if field.is_bool() {
            let value = self.field_raw(field) == "true";
            return if value {
                "[x] on".to_string()
            } else {
                "[ ] off".to_string()
            };
        }

        match field {
            Field::Model => {
                let model = self.settings.model.trim();
                if config::model_present(model, &self.settings.model_dir) {
                    format!("{model}  [ready]")
                } else {
                    format!("{model}  [download]")
                }
            }
            Field::Language => {
                let language = self.settings.language.trim();
                if language.is_empty() || language == "auto" {
                    "auto (detect)".to_string()
                } else {
                    language.to_string()
                }
            }
            _ => {
                let value = self.field_raw(field);
                if value.trim().is_empty() {
                    "—".to_string()
                } else {
                    value
                }
            }
        }
    }

    fn apply_edit(&mut self, field: Field, value: String) {
        let value = if field == Field::InitialPrompt {
            value.trim_end().to_string()
        } else {
            value.trim().to_string()
        };

        match field {
            Field::Model => self.settings.model = value,
            Field::ModelDir => self.settings.model_dir = value,
            Field::WhisperBin => self.settings.whisper_bin = value,
            Field::Task => self.settings.task = value,
            Field::Language => self.settings.language = value,
            Field::OutputFormat => self.settings.output_format = value,
            Field::OutputDir => self.settings.output_dir = value,
            Field::SearchDirs => self.settings.search_dirs = value,
            Field::Device => self.settings.device = value,
            Field::Threads => self.settings.threads = value,
            Field::Temperature => self.settings.temperature = value,
            Field::BeamSize => self.settings.beam_size = value,
            Field::MaxLineWidth => self.settings.max_line_width = value,
            Field::MaxLineCount => self.settings.max_line_count = value,
            Field::MaxWordsPerLine => self.settings.max_words_per_line = value,
            Field::InitialPrompt => self.settings.initial_prompt = value,
            Field::ClipTimestamps => self.settings.clip_timestamps = value,
            Field::HallucinationSilenceThreshold => {
                self.settings.hallucination_silence_threshold = value
            }
            _ => {}
        }

        if field == Field::ModelDir {
            let models = config::discover_models(&self.settings.model_dir);
            self.log_info(format!(
                "Model dir: {} ({} .pt model(s))",
                self.settings.model_dir,
                models.len()
            ));
        }
        self.set_message(format!("{} updated", field.label()), false);
    }

    fn cycle_field(&mut self, delta: i32) {
        let field = self.selected_field();
        match field {
            Field::Model => {
                let mut choices = config::model_choices(&self.settings.model_dir);
                if !choices.iter().any(|choice| choice == &self.settings.model) {
                    choices.insert(0, self.settings.model.clone());
                }
                self.settings.model = cycle_owned(&self.settings.model, &choices, delta);
            }
            Field::Task => {
                self.settings.task = cycle_str(&self.settings.task, config::TASKS, delta);
            }
            Field::Language => {
                let mut choices: Vec<String> = config::LANGUAGES
                    .iter()
                    .map(|lang| (*lang).to_string())
                    .collect();
                let current = self.settings.language.clone();
                if !choices.iter().any(|choice| choice == &current) {
                    choices.insert(0, current);
                }
                self.settings.language = cycle_owned(&self.settings.language, &choices, delta);
            }
            Field::OutputFormat => {
                self.settings.output_format =
                    cycle_str(&self.settings.output_format, config::FORMATS, delta);
            }
            Field::Device => {
                self.settings.device = cycle_str(&self.settings.device, config::DEVICES, delta);
            }
            _ if field.is_bool() => self.toggle_bool(field),
            _ => {}
        }
    }

    fn toggle_or_cycle(&mut self) {
        let field = self.selected_field();
        if field.is_bool() {
            self.toggle_bool(field);
        } else {
            self.cycle_field(1);
        }
    }

    fn toggle_bool(&mut self, field: Field) {
        match field {
            Field::WordTimestamps => {
                self.settings.word_timestamps = !self.settings.word_timestamps;
                if !self.settings.word_timestamps {
                    self.settings.highlight_words = false;
                }
            }
            Field::HighlightWords => {
                self.settings.highlight_words = !self.settings.highlight_words;
                if self.settings.highlight_words {
                    self.settings.word_timestamps = true;
                }
            }
            Field::Fp16 => self.settings.fp16 = !self.settings.fp16,
            Field::ConditionOnPreviousText => {
                self.settings.condition_on_previous_text = !self.settings.condition_on_previous_text
            }
            Field::Verbose => self.settings.verbose = !self.settings.verbose,
            _ => {}
        }
    }

    fn activate_field(&mut self) {
        let field = self.selected_field();
        if field == Field::Model {
            self.open_model_picker();
        } else if field.is_bool() {
            self.toggle_bool(field);
        } else if field.is_editable() {
            self.open_edit(field);
        } else {
            self.cycle_field(1);
        }
    }

    fn open_model_picker(&mut self) {
        let filter = text_area(
            "",
            " filter ",
            "type to filter · ↑↓ · Enter · Ctrl+E manual · Esc",
        );
        self.popup = Some(Popup::ModelPicker {
            filter,
            selected: 0,
        });
    }

    fn open_edit(&mut self, field: Field) {
        let value = self.field_raw(field);
        let area = text_area(
            &value,
            &format!(" {} ", field.label()),
            "Enter save · Esc cancel",
        );
        self.popup = Some(Popup::Edit { field, area });
    }

    pub fn open_add_files(&mut self, initial: String) {
        if self.run.is_some() {
            self.set_message("Cannot add files while a job is running", true);
            return;
        }
        let area = text_area(
            &initial,
            " Add files ",
            "one path per line · F2 add · Esc cancel",
        );
        self.popup = Some(Popup::AddFiles { area });
    }

    pub fn add_paths(&mut self, text: &str) -> usize {
        let mut seen: std::collections::HashSet<PathBuf> = self
            .files
            .iter()
            .map(|file| canonical_or_clone(&file.path))
            .collect();
        let mut added_paths: Vec<PathBuf> = Vec::new();

        for raw in text.lines() {
            let raw = raw.trim().trim_matches('"').trim_matches('\'').trim();
            if raw.is_empty() {
                continue;
            }

            let pattern = config::expand_path(raw).to_string_lossy().to_string();
            let mut matched = false;
            match glob::glob(&pattern) {
                Ok(paths) => {
                    for entry in paths.flatten() {
                        matched = true;
                        if entry.is_dir() {
                            self.log_warn(format!("Not a file: {}", entry.display()));
                            continue;
                        }
                        let key = canonical_or_clone(&entry);
                        if seen.insert(key) {
                            self.files.push(FileItem {
                                path: entry.clone(),
                                status: FileStatus::Pending,
                            });
                            added_paths.push(entry);
                        }
                    }
                }
                Err(err) => {
                    self.log_warn(format!("Invalid pattern: {raw} ({err})"));
                }
            }
            if !matched {
                self.log_warn(format!("Not found: {raw}"));
            }
        }

        self.finish_add(added_paths)
    }

    /// Add already-resolved paths (e.g. from fzf) without re-globbing them.
    pub fn add_exact_paths(&mut self, paths: &[PathBuf]) -> usize {
        let mut seen: std::collections::HashSet<PathBuf> = self
            .files
            .iter()
            .map(|file| canonical_or_clone(&file.path))
            .collect();
        let mut added_paths: Vec<PathBuf> = Vec::new();

        for path in paths {
            if path.is_dir() {
                self.log_warn(format!("Not a file: {}", path.display()));
                continue;
            }
            let key = canonical_or_clone(path);
            if seen.insert(key) {
                self.files.push(FileItem {
                    path: path.clone(),
                    status: FileStatus::Pending,
                });
                added_paths.push(path.clone());
            }
        }

        self.finish_add(added_paths)
    }

    fn finish_add(&mut self, added_paths: Vec<PathBuf>) -> usize {
        let added = added_paths.len();
        if added > 0 {
            config::merge_recent(&mut self.recent, &added_paths);
            let _ = config::save_recent(&self.recent);
        }
        if !self.files.is_empty() {
            self.file_state.select(Some(self.files.len() - 1));
        }
        added
    }

    fn remove_file(&mut self) {
        if self.run.is_some() {
            self.set_message("Cannot remove files while a job is running", true);
            return;
        }
        let Some(index) = self.file_state.selected() else {
            return;
        };
        if index >= self.files.len() {
            return;
        }
        let removed = self.files.remove(index);
        self.log_info(format!("Removed: {}", removed.path.display()));
        if self.files.is_empty() {
            self.file_state.select(None);
        } else {
            self.file_state
                .select(Some(index.min(self.files.len() - 1)));
        }
    }

    fn clear_files(&mut self) {
        if self.run.is_some() {
            self.set_message("Cannot clear the list while a job is running", true);
            return;
        }
        self.files.clear();
        self.file_state.select(None);
        self.set_message("File list cleared", false);
    }

    /// Clear history = empty queue + recent files, and erase `file=` from
    /// config.conf plus the `history.conf` recent list. Settings are kept.
    fn clear_history(&mut self) {
        if self.run.is_some() {
            self.set_message("Cannot clear history while a job is running", true);
            return;
        }
        self.files.clear();
        self.file_state.select(None);
        self.recent.clear();

        // Rewrite config without file entries, and empty history.conf.
        let _ = config::save(&self.settings, &[]);
        let _ = config::save_recent(&[]);

        self.log_info("History cleared: queue, recent files, saved file list.");
        self.set_message("History cleared", false);
    }

    fn open_confirm_clear(&mut self, action: ConfirmAction) {
        if self.run.is_some() {
            self.set_message("Cannot modify the list while a job is running", true);
            return;
        }
        let message = match action {
            ConfirmAction::ClearQueue => {
                "Clear the file list? (history is kept) — [y/N]".to_string()
            }
            ConfirmAction::ClearHistory => {
                "Clear history? Queue + recent files + saved list removed; settings kept — [y/N]"
                    .to_string()
            }
        };
        self.popup = Some(Popup::Confirm { message, action });
    }

    fn confirm(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::ClearQueue => self.clear_files(),
            ConfirmAction::ClearHistory => self.clear_history(),
        }
    }

    pub fn start_run(&mut self) {
        if self.run.is_some() {
            self.set_message("A job is already running", true);
            return;
        }

        self.log.clear();
        self.log_scroll = 0;
        self.last_outcome = None;
        self.progress = Progress::new(self.files.len().max(1));
        self.log_info("=== Preparing run ===");

        let errors = self.validate();
        if !errors.is_empty() {
            for error in &errors {
                self.log_error(error.clone());
            }
            self.set_message(
                format!("{} problem(s) found; check the options", errors.len()),
                true,
            );
            self.focus = Focus::Options;
            return;
        }

        if config::is_executable_on_path(&self.settings.whisper_bin).is_none() {
            self.log_error(format!(
                "`{}` not found. Set the Whisper binary option to the correct path.",
                self.settings.whisper_bin
            ));
            self.set_message("The whisper command was not found", true);
            return;
        }

        let mut effective = self.settings.clone();

        let needs_word_timestamps = effective.highlight_words
            || !effective.max_line_width.trim().is_empty()
            || !effective.max_line_count.trim().is_empty()
            || !effective.max_words_per_line.trim().is_empty()
            || !effective.hallucination_silence_threshold.trim().is_empty();
        if needs_word_timestamps && !effective.word_timestamps {
            effective.word_timestamps = true;
            self.log_warn(
                "Word timestamps enabled automatically for the selected subtitle options.",
            );
        }

        let output_dir = config::expand_path(&effective.output_dir);
        if let Err(err) = fs::create_dir_all(&output_dir) {
            self.log_error(format!(
                "Failed to create output dir {}: {err}",
                output_dir.display()
            ));
            self.set_message("Could not create the output dir", true);
            return;
        }
        let model_dir = config::expand_path(&effective.model_dir);
        if let Err(err) = fs::create_dir_all(&model_dir) {
            self.log_error(format!(
                "Failed to create model dir {}: {err}",
                model_dir.display()
            ));
            self.set_message("Could not create the model dir", true);
            return;
        }

        if !config::model_present(&effective.model, &effective.model_dir) {
            self.log_warn(format!(
                "Model `{}` is not present in {}; whisper will download it first.",
                effective.model, effective.model_dir
            ));
        }

        let paths: Vec<PathBuf> = self.files.iter().map(|file| file.path.clone()).collect();
        for file in &mut self.files {
            file.status = FileStatus::Pending;
        }
        self.progress = Progress::new(paths.len());
        self.last_outcome = None;
        self.quit_when_done = false;
        // Remember what we actually processed in history.
        config::merge_recent(&mut self.recent, &paths);
        let _ = config::save_recent(&self.recent);
        self.log_info(format!(
            "Running {} file(s) · model {} · {} · {}",
            paths.len(),
            effective.model,
            effective.task,
            effective.output_format
        ));

        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let rx = runner::start(effective, paths, cancel.clone());
        self.run = Some(RunState { rx, cancel });
        self.focus = Focus::Log;
    }

    fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let settings = &self.settings;

        if self.files.is_empty() {
            errors.push("No files yet. Press a in the Files panel to add some.".to_string());
        }
        for file in &self.files {
            if !file.path.is_file() {
                errors.push(format!("File not found: {}", file.path.display()));
            }
        }

        if settings.model.trim().is_empty() {
            errors.push("Model is empty.".to_string());
        }
        if settings.model_dir.trim().is_empty() {
            errors.push("Model dir is empty.".to_string());
        }
        if settings.output_dir.trim().is_empty() {
            errors.push("Output dir is empty.".to_string());
        }
        if settings.whisper_bin.trim().is_empty() {
            errors.push("Whisper binary is empty.".to_string());
        }
        if !config::FORMATS.contains(&settings.output_format.trim()) {
            errors.push(format!(
                "Unknown output format `{}` (choose {}).",
                settings.output_format,
                config::FORMATS.join(", ")
            ));
        }
        if !config::TASKS.contains(&settings.task.trim()) {
            errors.push(format!("Unknown task `{}`.", settings.task));
        }
        if !config::DEVICES.contains(&settings.device.trim()) {
            errors.push(format!("Unknown device `{}`.", settings.device));
        }

        check_u32(&mut errors, "Threads", &settings.threads, true);
        check_f64(&mut errors, "Temperature", &settings.temperature, true);
        check_u32(&mut errors, "Beam size", &settings.beam_size, false);
        check_u32(
            &mut errors,
            "Max line width",
            &settings.max_line_width,
            true,
        );
        check_u32(
            &mut errors,
            "Max line count",
            &settings.max_line_count,
            true,
        );
        check_u32(
            &mut errors,
            "Max words per line",
            &settings.max_words_per_line,
            true,
        );
        check_f64(
            &mut errors,
            "Hallucination silence",
            &settings.hallucination_silence_threshold,
            true,
        );

        let clips = settings.clip_timestamps.trim();
        if !clips.is_empty() {
            let valid = clips
                .split(',')
                .all(|part| part.trim().parse::<f64>().is_ok());
            if !valid {
                errors.push(
                    "Clip timestamps must be a comma-separated list of numbers, e.g. 0,30,60,90."
                        .to_string(),
                );
            }
        }

        errors
    }

    pub fn cancel_run(&mut self) {
        if let Some(run) = &self.run {
            run.cancel.store(true, Ordering::Relaxed);
            self.set_message("Cancelling...", false);
        }
    }

    fn request_quit(&mut self) {
        if self.run.is_some() {
            if self.quit_when_done {
                if let Some(run) = &self.run {
                    run.cancel.store(true, Ordering::Relaxed);
                }
                self.should_quit = true;
            } else {
                self.quit_when_done = true;
                self.cancel_run();
                self.set_message(
                    "Cancelling and quitting... press Ctrl+C again to force",
                    false,
                );
            }
        } else {
            self.should_quit = true;
        }
    }

    pub fn save_config(&mut self, show_message: bool) {
        let paths: Vec<PathBuf> = self.files.iter().map(|file| file.path.clone()).collect();
        match config::save(&self.settings, &paths) {
            Ok(path) => {
                if show_message {
                    self.log_info(format!("Configuration saved: {}", path.display()));
                    self.set_message("Configuration saved", false);
                }
            }
            Err(err) => {
                self.log_error(err.clone());
                self.set_message(err, true);
            }
        }
        let _ = config::save_recent(&self.recent);
    }

    pub fn persist(&self) -> Result<PathBuf, String> {
        let paths: Vec<PathBuf> = self.files.iter().map(|file| file.path.clone()).collect();
        let saved = config::save(&self.settings, &paths);
        let _ = config::save_recent(&self.recent);
        saved
    }

    pub fn progress_label(&self) -> String {
        let elapsed = format_clock(self.progress.elapsed());
        if self.run.is_some() {
            let index = self
                .progress
                .index
                .map(|index| index + 1)
                .unwrap_or(0)
                .min(self.progress.total);
            format!(
                "{:>3.0}%  ·  file {}/{}  ·  {}",
                self.progress.overall * 100.0,
                index,
                self.progress.total,
                elapsed
            )
        } else if let Some(outcome) = &self.last_outcome {
            if outcome.cancelled {
                format!("Cancelled  ·  {elapsed}")
            } else if outcome.failures > 0 {
                format!("Finished with {} error(s)  ·  {elapsed}", outcome.failures)
            } else {
                format!("Finished  ·  {} file(s)  ·  {elapsed}", self.progress.total)
            }
        } else {
            "Ready — press F5 to start".to_string()
        }
    }

    pub fn status(&self) -> (&'static str, Color) {
        if self.run.is_some() {
            ("RUNNING", Color::Yellow)
        } else if let Some(outcome) = &self.last_outcome {
            if outcome.cancelled {
                ("CANCELLED", Color::Yellow)
            } else if outcome.failures > 0 {
                ("DONE · ERRORS", Color::Red)
            } else {
                ("DONE", Color::Green)
            }
        } else {
            ("READY", Color::Gray)
        }
    }

    pub fn hint(&self) -> (String, bool) {
        if let Some(message) = &self.message {
            return (message.text.clone(), message.error);
        }
        match self.focus {
            Focus::Files => (
                "a add · Ctrl+F fzf · d remove · c clear · C clear history · Tab next".to_string(),
                false,
            ),
            Focus::Options => (self.selected_field().help().to_string(), false),
            Focus::Log => (
                "↑↓ scroll · PgUp/PgDn · End back to live · F6 cancel".to_string(),
                false,
            ),
        }
    }

    pub fn footer(&self) -> String {
        if self.run.is_some() {
            "F5 run · F6 cancel · Tab switch panel · Ctrl+C quit after the job".to_string()
        } else {
            "F5 run · a add · Ctrl+F fzf · ? help · Ctrl+S save · q quit".to_string()
        }
    }

    /// All model rows for the picker: downloaded first, then available-to-
    /// download, with current custom model inserted, plus `turbo` alias.
    pub fn model_entries(&self) -> Vec<ModelEntry> {
        let model_dir = self.settings.model_dir.clone();
        let current = self.settings.model.trim().to_string();

        let mut names = config::model_choices(&model_dir);
        if !names.iter().any(|name| name == "turbo") {
            names.push("turbo".to_string());
        }
        if !current.is_empty() && !names.contains(&current) {
            names.insert(0, current);
        }

        let mut entries: Vec<ModelEntry> = names
            .into_iter()
            .map(|name| {
                let file = config::model_file(&name, &model_dir);
                let present = file.is_some();
                let size = file.and_then(|path| fs::metadata(path).ok().map(|meta| meta.len()));
                let alias_of = (name == "turbo").then(|| "large-v3-turbo".to_string());
                ModelEntry {
                    name,
                    present,
                    size,
                    alias_of,
                }
            })
            .collect();

        // Stable sort: downloaded (present) first, keep order within groups.
        entries.sort_by_key(|entry| !entry.present);
        entries
    }

    pub fn filtered_model_entries(&self, query: &str) -> Vec<ModelEntry> {
        filtered_models(&self.model_entries(), query)
    }

    /// Candidate list for the fzf file picker: recent + queue + media scan.
    pub fn fzf_candidates(&self) -> Vec<PathBuf> {
        let queued: Vec<PathBuf> = self.files.iter().map(|file| file.path.clone()).collect();

        let mut roots = config::search_roots(&self.settings.search_dirs);
        for path in &self.recent {
            if let Some(parent) = path.parent() {
                if parent.is_dir() && !roots.iter().any(|root| root == parent) {
                    roots.push(parent.to_path_buf());
                }
            }
        }

        let scanned = crate::picker::scan_media(&roots);
        crate::picker::merge_candidates(&self.recent, &queued, scanned)
    }

    pub fn log_info(&mut self, text: impl Into<String>) {
        self.push_log(LogKind::Info, text.into());
    }

    pub fn log_warn(&mut self, text: impl Into<String>) {
        self.push_log(LogKind::Warn, text.into());
    }

    pub fn log_error(&mut self, text: impl Into<String>) {
        self.push_log(LogKind::Error, text.into());
    }

    fn log_cmd(&mut self, text: impl Into<String>) {
        self.push_log(LogKind::Cmd, format!("$ {}", text.into()));
    }

    fn push_log(&mut self, kind: LogKind, text: String) {
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            self.log.push(LogLine {
                kind,
                text: line.to_string(),
            });
        }
        if self.log.len() > MAX_LOG_LINES {
            let excess = self.log.len() - MAX_LOG_LINES;
            self.log.drain(0..excess);
        }
    }

    pub fn set_message(&mut self, text: impl Into<String>, error: bool) {
        self.message = Some(Message {
            text: text.into(),
            error,
            at: Instant::now(),
        });
    }
}

fn text_area(value: &str, title: &str, hint: &str) -> TextArea<'static> {
    let mut lines: Vec<String> = value.split('\n').map(str::to_string).collect();
    if lines.is_empty() {
        lines.push(String::new());
    }
    let mut area = TextArea::new(lines);
    let title = format!("{title} — {hint}");
    area.set_block(
        Block::bordered()
            .title(title)
            .border_style(Style::default().fg(Color::Cyan)),
    );
    area.set_cursor_line_style(Style::default());
    area
}

fn cycle_str(current: &str, options: &[&str], delta: i32) -> String {
    let options: Vec<String> = options.iter().map(|value| (*value).to_string()).collect();
    cycle_owned(current, &options, delta)
}

fn cycle_owned(current: &str, options: &[String], delta: i32) -> String {
    if options.is_empty() {
        return current.to_string();
    }
    match options.iter().position(|option| option == current) {
        Some(index) => {
            let next = (index as i32 + delta).rem_euclid(options.len() as i32) as usize;
            options[next].clone()
        }
        None => options[0].clone(),
    }
}

fn canonical_or_clone(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Case-insensitive subsequence ("fuzzy") match on `query`.
pub fn fuzzy_match(haystack: &str, query: &str) -> bool {
    let haystack = haystack.to_lowercase();
    let mut hay = haystack.chars();
    query
        .trim()
        .to_lowercase()
        .chars()
        .all(|needle| hay.any(|ch| ch == needle))
}

pub fn filtered_models(entries: &[ModelEntry], query: &str) -> Vec<ModelEntry> {
    let query = query.trim();
    if query.is_empty() {
        return entries.to_vec();
    }
    entries
        .iter()
        .filter(|entry| fuzzy_match(&entry.name, query))
        .cloned()
        .collect()
}

pub fn filter_text(area: &TextArea<'static>) -> String {
    area.lines().join(" ")
}

pub fn clamp_selection(selected: usize, len: usize) -> usize {
    if len == 0 {
        0
    } else {
        selected.min(len - 1)
    }
}

/// Expand glob patterns passed on the command line (`whisper-tui 'clips/*.mp4'`).
/// A path without metacharacters that exists is kept as-is; one that does not
/// exist is also kept so validation can report it by name.
fn expand_cli_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for path in paths {
        let raw = path.to_string_lossy().to_string();
        let mut matched = false;
        if let Ok(entries) = glob::glob(&raw) {
            for entry in entries.flatten() {
                if entry.is_file() {
                    matched = true;
                    let key = canonical_or_clone(&entry);
                    if seen.insert(key) {
                        result.push(entry);
                    }
                }
            }
        }
        if !matched {
            let key = canonical_or_clone(&path);
            if seen.insert(key) {
                result.push(path);
            }
        }
    }

    result
}

pub fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

pub fn format_clock(duration: Duration) -> String {
    let seconds = duration.as_secs();
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m")
    } else if minutes > 0 {
        format!("{minutes}m {secs:02}s")
    } else if duration.as_secs_f64() < 10.0 {
        format!("{:.1}s", duration.as_secs_f64())
    } else {
        format!("{secs}s")
    }
}

fn check_u32(errors: &mut Vec<String>, label: &str, value: &str, allow_zero: bool) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    match value.parse::<u32>() {
        Ok(number) if allow_zero || number > 0 => {}
        _ => errors.push(format!(
            "{label} must be an integer {}.",
            if allow_zero { ">= 0" } else { "> 0" }
        )),
    }
}

fn check_f64(errors: &mut Vec<String>, label: &str, value: &str, allow_zero: bool) {
    let value = value.trim();
    if value.is_empty() {
        return;
    }
    match value.parse::<f64>() {
        Ok(number) if number.is_finite() && (number > 0.0 || (allow_zero && number == 0.0)) => {}
        _ => errors.push(format!(
            "{label} must be a number {}.",
            if allow_zero { ">= 0" } else { "> 0" }
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_quoted_globs_from_the_command_line() {
        let dir = std::env::temp_dir().join(format!("whisper-tui-app-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.mp4"), b"x").unwrap();
        std::fs::write(dir.join("b.mp4"), b"x").unwrap();

        let expanded = expand_cli_paths(vec![dir.join("*.mp4"), dir.join("missing.mp4")]);
        assert_eq!(expanded.len(), 3);

        let names: Vec<String> = expanded
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert!(names.contains(&"a.mp4".to_string()));
        assert!(names.contains(&"b.mp4".to_string()));
        assert!(names.contains(&"missing.mp4".to_string()));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn fuzzy_match_is_subsequence_case_insensitive() {
        assert!(fuzzy_match("large-v3-turbo", "l3t"));
        assert!(fuzzy_match("large-v3-turbo", "LARGE"));
        assert!(fuzzy_match("tiny", ""));
        assert!(!fuzzy_match("tiny", "large"));
    }

    #[test]
    fn filtered_models_keeps_order_and_status() {
        let entries = vec![
            ModelEntry {
                name: "tiny".to_string(),
                present: true,
                size: Some(10),
                alias_of: None,
            },
            ModelEntry {
                name: "large-v3".to_string(),
                present: false,
                size: None,
                alias_of: None,
            },
        ];
        assert_eq!(filtered_models(&entries, "").len(), 2);
        let filtered = filtered_models(&entries, "tiny");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "tiny");
        assert!(filtered[0].present);
        assert_eq!(filtered[0].status_label(), "[ready]");
        assert_eq!(entries[1].status_label(), "[download]");
    }

    #[test]
    fn clamp_selection_handles_empty() {
        assert_eq!(clamp_selection(5, 0), 0);
        assert_eq!(clamp_selection(5, 3), 2);
        assert_eq!(clamp_selection(1, 3), 1);
    }
}
