mod app;
mod config;
mod picker;
mod runner;
mod ui;

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};

use app::App;

/// Command line overrides. Everything else is stored in the config file.
#[derive(Default)]
pub struct Cli {
    pub files: Vec<PathBuf>,
    pub model: Option<String>,
    pub model_dir: Option<String>,
    pub output_dir: Option<String>,
    pub output_format: Option<String>,
    pub search_dirs: Option<String>,
    pub task: Option<String>,
    pub language: Option<String>,
    pub device: Option<String>,
    pub whisper_bin: Option<String>,
}

impl Cli {
    fn parse(args: &[String]) -> Result<Option<Self>, String> {
        let mut cli = Cli::default();
        let mut index = 0usize;
        let mut options = true;

        while index < args.len() {
            let arg = &args[index];

            if options && arg == "--" {
                options = false;
                index += 1;
                continue;
            }

            if options && (arg == "-h" || arg == "--help") {
                print_help();
                return Ok(None);
            }
            if options && (arg == "-V" || arg == "--version") {
                println!("whisper-tui {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }

            if !options || !arg.starts_with('-') {
                cli.files.push(config::expand_path(arg));
                index += 1;
                continue;
            }

            let (name, inline) = match arg.split_once('=') {
                Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
                _ => (arg.as_str(), None),
            };

            match name {
                "--model" => cli.model = Some(take_value(args, &mut index, inline, "--model")?),
                "--model-dir" | "--model_dir" => {
                    cli.model_dir = Some(take_value(args, &mut index, inline, "--model-dir")?)
                }
                "--output-dir" | "--output_dir" => {
                    cli.output_dir = Some(take_value(args, &mut index, inline, "--output-dir")?)
                }
                "--output-format" | "--output_format" | "--format" => {
                    cli.output_format =
                        Some(take_value(args, &mut index, inline, "--output-format")?)
                }
                "--search-dirs" | "--search_dirs" => {
                    cli.search_dirs = Some(take_value(args, &mut index, inline, "--search-dirs")?)
                }
                "--task" => cli.task = Some(take_value(args, &mut index, inline, "--task")?),
                "--language" => {
                    cli.language = Some(take_value(args, &mut index, inline, "--language")?)
                }
                "--device" => cli.device = Some(take_value(args, &mut index, inline, "--device")?),
                "--whisper-bin" | "--whisper_bin" => {
                    cli.whisper_bin = Some(take_value(args, &mut index, inline, "--whisper-bin")?)
                }
                other => {
                    return Err(format!("unknown option: {other}"));
                }
            }

            index += 1;
        }

        Ok(Some(cli))
    }
}

fn take_value(
    args: &[String],
    index: &mut usize,
    inline: Option<String>,
    label: &str,
) -> Result<String, String> {
    if let Some(value) = inline {
        return Ok(value);
    }
    *index += 1;
    args.get(*index)
        .cloned()
        .ok_or_else(|| format!("{label} requires a value"))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match Cli::parse(&args) {
        Ok(Some(cli)) => cli,
        Ok(None) => return,
        Err(err) => {
            eprintln!("whisper-tui: {err}");
            eprintln!("Try `whisper-tui --help`.");
            std::process::exit(2);
        }
    };

    let mut terminal = ratatui::init();
    let _ = execute!(io::stdout(), EnableBracketedPaste);
    let mut app = App::new(cli);
    let result = run(&mut terminal, &mut app);
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    ratatui::restore();

    if let Err(err) = app.persist() {
        eprintln!("whisper-tui: failed to save the configuration: {err}");
    }
    if let Err(err) = result {
        eprintln!("whisper-tui: {err}");
        std::process::exit(1);
    }
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> io::Result<()> {
    while !app.should_quit {
        app.tick();
        if app.should_quit {
            break;
        }
        terminal.draw(|frame| ui::draw(frame, app))?;
        if event::poll(Duration::from_millis(80))? {
            let event = event::read()?;
            app.handle_event(event);
        }
        // Run the external picker after event handling, with a suspended terminal.
        if app.pending_fzf {
            app.pending_fzf = false;
            run_fzf_picker(app, terminal);
        }
    }
    Ok(())
}

/// Suspend the TUI, run `fzf`, resume, add selected files to the queue.
fn run_fzf_picker(app: &mut App, terminal: &mut ratatui::DefaultTerminal) {
    if app.run.is_some() {
        app.set_message("Cannot add files while a job is running", true);
        return;
    }

    if !picker::fzf_available() {
        app.open_add_files(String::new());
        app.set_message("fzf not found; using the add-files dialog", false);
        return;
    }

    let candidates = app.fzf_candidates();
    if candidates.is_empty() {
        app.open_add_files(String::new());
        app.set_message("No media files found; type paths manually", false);
        return;
    }

    // Suspend: leave raw mode + alternate screen, release paste, let fzf own tty.
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableBracketedPaste);

    let picked = picker::pick_files(&candidates);

    // Resume: re-enter alternate screen + raw mode + paste, clear stale frame.
    let _ = execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste);
    let _ = enable_raw_mode();
    let _ = terminal.clear();

    match picked {
        Ok(paths) if !paths.is_empty() => {
            let added = app.add_exact_paths(&paths);
            if added > 0 {
                app.log_info(format!("{added} file(s) added from fzf."));
                app.set_message(format!("{added} file(s) added from fzf"), false);
            } else {
                app.set_message("No new files added", true);
            }
        }
        Ok(_) => app.set_message("fzf cancelled", false),
        Err(err) => app.set_message(err, true),
    }
}

fn print_help() {
    println!(
        "whisper-tui {version}
TUI for running openai-whisper with a file queue and full option control.

USAGE:
    whisper-tui [OPTIONS] [FILES]...

OPTIONS:
    --model MODEL              Model name (large-v3, large-v3-turbo, ...)
    --model-dir DIR            Model folder (default: /home/suckseed/Models/whisper)
    --output-dir DIR           Transcript output folder (default: .)
    --format FORMAT            all, txt, srt, vtt, tsv, or json (default: all)
    --task TASK                transcribe or translate (default: transcribe)
    --language LANG            Audio language code; empty/auto to detect
    --search-dirs DIRS         comma-separated folders scanned for the fzf picker
    --device DEVICE            cuda, cpu, or mps (default: cuda)
    --whisper-bin PATH         whisper command to use (default: whisper)
    -h, --help                 Show this help
    -V, --version              Show the version

Without arguments, whisper-tui opens the TUI with the last saved configuration.
Examples:
    whisper-tui video.mp4
    whisper-tui --model large-v3 --format all 'video files/*.mp4'
",
        version = env!("CARGO_PKG_VERSION")
    );
}
