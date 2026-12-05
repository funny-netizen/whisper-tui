# whisper-tui

A Rust TUI for running [openai-whisper](https://github.com/openai/whisper)
without memorising flags and paths. It **wraps the `whisper` command** that is
already installed, so transcripts stay identical to the whisper version on your
system.

Main focus:

- a queue of audio/video files, processed one at a time;
- every important whisper option available in the Options panel;
- models stored outside `~/.cache`, defaulting to
  `/home/suckseed/Models/whisper`;
- progress bar, process log, and per-file status;
- the last configuration saved automatically.

## Requirements

- Rust 1.74 or newer (`cargo`, `rustc`).
- The `whisper` command on `PATH` (for example from
  `uv tool install openai-whisper`).
- `ffmpeg` and `ffprobe` to read media and measure duration.
- `fzf` (optional) for `Ctrl+F` file picking; otherwise the built-in `a` dialog is used.

Quick check:

```bash
whisper -h
ffmpeg -version
cargo --version
```

## Build and run

```bash
cd whisper-tui
cargo build --release
./target/release/whisper-tui
```

Or install it into `~/.local/bin` (ensure it is on `PATH`):

```bash
cargo build --release
install -Dm755 target/release/whisper-tui ~/.local/bin/whisper-tui
```

(`cargo install --path . --root ~/.local` also works.)

Run it directly with files:

```bash
whisper-tui video.mp4
whisper-tui --model large-v3 --format all 'video files/*.mp4'
```

The `whisper` command it runs is equivalent to:

```bash
whisper \
  --model_dir /home/suckseed/Models/whisper \
  --model large-v3 \
  --task transcribe \
  --output_format all \
  --output_dir . \
  --device cuda \
  video.mp4
```

## Models

By default models are looked up in:

```text
/home/suckseed/Models/whisper
```

That location is intentional so models survive a clean of
`~/.cache/whisper`. The model folder is chosen in this order:

1. `--model-dir` on the command line;
2. the **Model dir** option in the TUI;
3. the `WHISPER_MODEL_DIR` environment variable;
4. the default `/home/suckseed/Models/whisper`.

The model list in the Options panel combines the folder contents with
whisper's built-in model names. The status next to a model name means:

- `[ready]` — the `.pt` file already exists in the model folder;
- `[download]` — whisper will download it into the model folder on first use.

`turbo` and `large-v3-turbo` use the same weights.

## Keyboard

| Key | Action |
|---|---|
| `Tab` / `Shift+Tab` | switch panel Files → Options → Log |
| `F5` / `Ctrl+R` | run the queue |
| `F6` / `Esc` | cancel the running job |
| `Ctrl+S` | save the configuration now |
| `?` / `F1` | open help |
| `q` / `F10` / `Ctrl+C` | quit (cancels first if a job is running) |

**Files** panel:

| Key | Action |
|---|---|
| `a` | add files; paste paths, one per line |
| `Ctrl+F` | pick files with `fzf` if installed (multi-select, filter); falls back to `a` |
| `d` | remove the selected file |
| `c` | clear the list (confirm; history is kept) |
| `C` | clear history: queue + recent files + saved `file=` + `history.conf` (confirm; settings kept) |
| `↑` / `↓` | select a file |

**Options** panel:

| Key | Action |
|---|---|
| `↑` / `↓` | select an option |
| `←` / `→` | change value or toggle |
| `Space` | toggle on/off |
| `Enter` | edit text or change value |
| Model + `Enter` | open the model picker (see below) |
| Model + `e` | manual model name or `.pt` path |

**Model picker** (Enter on the `Model` row): type to fuzzy-filter, `↑`/`↓` to
move, `Enter` to select, `Esc` to cancel. Shows **Downloaded** first then
**Available, downloads on first use**, with `[ready]` / `[download]`, file size
for downloaded models, and the `turbo` → `large-v3-turbo` alias. `Ctrl+E` (or
manual `e`) opens a plain text field for custom model names or `.pt` paths.

**Clear history**: `C` asks for confirmation, then empties the queue, the
in-memory recent list, saved `file=` entries in `config.conf`, and
`history.conf`. Your whisper options are not touched.

**Log** panel:

| Key | Action |
|---|---|
| `↑` / `↓` | scroll one line |
| `PgUp` / `PgDn` | scroll ten lines |
| `End` | jump back to the live log |

Paths can also be pasted straight into the terminal while the Files panel is
active. The add-files dialog supports glob patterns such as `/video/*.mp4` and
`~/recordings/*.wav`.

## Available options

Basic options:

| Option | Whisper flag | Default |
|---|---|---|
| Model | `--model` | the largest model present in the model dir |
| Model dir | `--model_dir` | `/home/suckseed/Models/whisper` |
| Whisper binary | — | `whisper` |
| Task | `--task` | `transcribe` |
| Language | `--language` | `auto` (detect) |
| Output format | `--output_format` | `all` |
| Output dir | `--output_dir` | `.` |
| Search dirs | `--search_dirs` | `~/Videos,~/Downloads,~/Music,~/Documents,.` |
| Device | `--device` | `cuda` |

Advanced options:

| Option | Whisper flag |
|---|---|
| Word timestamps | `--word_timestamps` |
| Highlight words | `--highlight_words` |
| FP16 | `--fp16` |
| Condition on previous | `--condition_on_previous_text` |
| Verbose | `--verbose` |
| Threads | `--threads` |
| Temperature | `--temperature` |
| Beam size | `--beam_size` |
| Max line width | `--max_line_width` |
| Max line count | `--max_line_count` |
| Max words per line | `--max_words_per_line` |
| Initial prompt | `--initial_prompt` |
| Clip timestamps | `--clip_timestamps` |
| Hallucination silence | `--hallucination_silence_threshold` |

Numeric fields left empty are not sent to whisper, so whisper's defaults still
apply. Some subtitle options enable `word_timestamps` automatically because
whisper needs it.

`Output format`:

- `all` — txt, vtt, srt, tsv, and json at once;
- `txt`, `vtt`, `srt`, `tsv`, `json` — a single format.

## Progress and logs

- **Verbose off (default):** whisper shows a progress bar, and the TUI turns it
  into a percentage gauge. The log stays clean.
- **Verbose on:** transcript chunks appear in the log. The gauge is estimated
  from segment end timestamps compared to the file duration (`ffprobe`).
- Each file runs as a separate `whisper` process, so one failure does not stop
  the queue.
- `F6` sends a kill to the running process; the next file is not started.

## Configuration

The last options and the file list are stored in:

```text
$XDG_CONFIG_HOME/whisper-tui/config.conf
```

If `XDG_CONFIG_HOME` is not set:

```text
~/.config/whisper-tui/config.conf
```

The file is plain text and safe to edit. Values are saved automatically on exit
and when you press `Ctrl+S`. To use a different configuration:

```bash
XDG_CONFIG_HOME=/tmp/whisper-config whisper-tui
```

Recent files are stored separately in:

```text
$XDG_CONFIG_HOME/whisper-tui/history.conf
```

one `recent=<path>` per line (most recent first, capped at 200). The fzf picker
offers these first. Clear it with `C` in the Files panel, or delete the file.

## Project layout

```text
whisper-tui/
├── Cargo.toml
├── README.md
└── src/
    ├── main.rs      # CLI arguments, terminal setup, event loop
    ├── app.rs       # state, keyboard, validation, queue, model picker
    ├── config.rs    # settings, model discovery, config store, history
    ├── runner.rs    # runs whisper + progress parsing
    ├── picker.rs    # optional fzf file picker + media scan
    └── ui.rs        # ratatui layout
```

## Testing

```bash
cargo test
cargo build --release
```

The built-in tests check:

- the `whisper` argument layout matches the documented usage;
- tqdm progress bar parsing;
- progress parsing from segment timestamps;
- quoting paths that contain spaces;
- configuration value round-trips;
- the `turbo` / `large-v3-turbo` model alias.

## Troubleshooting

**`whisper` not found**

Set the **Whisper binary** option to an absolute path, for example:

```text
/home/suckseed/.local/share/uv/tools/openai-whisper/bin/whisper
```

Or start the TUI with `--whisper-bin /path/to/whisper`.

**CUDA out of memory**

Pick a smaller model (`small`, `base`, `tiny`), turn off **FP16**, or switch
**Device** to `cpu`.

**Progress does not move in verbose mode**

That is expected when `ffprobe` is unavailable. Turn off **Verbose** to use
whisper's progress bar.

**Models keep downloading**

Make sure **Model dir** points to a writable folder and the model is already
there. The file name must be `<model-name>.pt`, for example
`large-v3-turbo.pt`.

**Wrong names in the transcript**

Whisper can mishear technical terms. Fill **Initial prompt** with a list of
terms, for example:

```text
Arch Linux, pacman, GRUB, systemd, Wayland
```

## License

Licensed under the MIT License. See [LICENSE](LICENSE) for details.
