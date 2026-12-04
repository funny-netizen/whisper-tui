//! Drawing code. Everything is laid out for an 80x24 terminal and up.

use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Clear, Gauge, List, ListItem, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{
    clamp_selection, display_name, filter_text, App, Focus, ModelEntry, Popup, FIELDS,
};
use crate::config;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    if area.width < 76 || area.height < 20 {
        let text = Paragraph::new(vec![
            Line::from("Terminal too small").centered(),
            Line::from(""),
            Line::from(format!("Current size: {}x{}", area.width, area.height)).centered(),
            Line::from("Comfortable minimum: 76x20").centered(),
        ])
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(" whisper-tui "),
        )
        .wrap(Wrap { trim: true });
        frame.render_widget(text, area);
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(8),
            Constraint::Length(3),
            Constraint::Length(9),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(area);

    draw_header(frame, app, chunks[0]);

    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(38), Constraint::Percentage(62)])
        .split(chunks[1]);
    draw_files(frame, app, body[0]);
    draw_options(frame, app, body[1]);

    draw_progress(frame, app, chunks[2]);
    draw_log(frame, app, chunks[3]);
    draw_hint(frame, app, chunks[4]);
    draw_footer(frame, app, chunks[5]);

    if let Some(popup) = &app.popup {
        match popup {
            Popup::Help => draw_help(frame, area, app.help_scroll),
            Popup::Edit {
                field: _,
                area: text_area,
            } => draw_edit(frame, area, text_area),
            Popup::AddFiles { area: text_area } => draw_add_files(frame, area, text_area),
            Popup::ModelPicker { filter, selected } => {
                let entries = app.filtered_model_entries(&filter_text(filter));
                draw_model_picker(frame, area, filter, *selected, &entries);
            }
            Popup::Confirm { message, .. } => draw_confirm(frame, area, message),
        }
    }
}

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let (status, status_color) = app.status();
    let model_present = config::model_present(&app.settings.model, &app.settings.model_dir);

    let title = Line::from(vec![
        Span::styled(
            " whisper-tui ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            format!(" {status} "),
            Style::default()
                .fg(Color::Black)
                .bg(status_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled("model ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            app.settings.model.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            if model_present {
                " [ready]"
            } else {
                " [download]"
            },
            Style::default().fg(if model_present {
                Color::Green
            } else {
                Color::Yellow
            }),
        ),
        Span::raw("  "),
        Span::styled(
            format!(
                "{} · {} · {}",
                app.settings.task, app.settings.device, app.settings.output_format
            ),
            Style::default().fg(Color::DarkGray),
        ),
    ]);

    let info = Line::from(vec![
        Span::styled(
            format!(" {} files ", app.files.len()),
            Style::default().fg(Color::Gray),
        ),
        Span::styled("· output ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            app.settings.output_dir.clone(),
            Style::default().fg(Color::Gray),
        ),
        Span::styled(" · model dir ", Style::default().fg(Color::DarkGray)),
        Span::styled(
            app.settings.model_dir.clone(),
            Style::default().fg(Color::Gray),
        ),
    ]);

    frame.render_widget(Paragraph::new(vec![title, info]), area);
}

fn draw_files(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Files;
    let block = panel_block(format!(" Files ({}) ", app.files.len()), focused);

    if app.files.is_empty() {
        let text = vec![
            Line::from(""),
            Line::from("No files yet").centered(),
            Line::from(""),
            Line::from("Press a to add files").centered(),
            Line::from("or paste a path into the terminal").centered(),
        ];
        let paragraph = Paragraph::new(text)
            .block(block)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true })
            .style(Style::default().fg(Color::DarkGray));
        frame.render_widget(paragraph, area);
        return;
    }

    let items: Vec<ListItem> = app
        .files
        .iter()
        .map(|file| {
            let name = display_name(&file.path);
            let parent = file
                .path
                .parent()
                .map(|parent| parent.to_string_lossy().to_string())
                .unwrap_or_default();
            let status = Span::styled(
                format!("{} ", file.status.glyph(app.tick)),
                Style::default().fg(file.status.color()),
            );
            let name = Span::styled(
                name,
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            );
            let parent = Span::styled(format!("  {parent}"), Style::default().fg(Color::DarkGray));
            ListItem::new(vec![Line::from(vec![status, name]), Line::from(parent)])
        })
        .collect();

    let list = List::new(items).block(block).highlight_style(
        Style::default()
            .bg(Color::Indexed(236))
            .add_modifier(Modifier::BOLD),
    );

    frame.render_stateful_widget(list, area, &mut app.file_state);
}

fn draw_options(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = app.focus == Focus::Options;
    let selected = app.option_state.selected();

    let items: Vec<ListItem> = FIELDS
        .iter()
        .enumerate()
        .map(|(index, field)| {
            let is_selected = selected == Some(index);
            let marker = if is_selected { "›" } else { " " };
            let value = app.field_display(*field);
            let value_style = if field.is_bool() {
                let on = value.starts_with("[x]");
                Style::default().fg(if on { Color::Green } else { Color::DarkGray })
            } else {
                Style::default().fg(Color::White)
            };

            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{marker} "),
                    Style::default().fg(if is_selected {
                        Color::Cyan
                    } else {
                        Color::DarkGray
                    }),
                ),
                Span::styled(
                    format!("{:<23}", field.label()),
                    Style::default().fg(Color::Gray),
                ),
                Span::styled(value, value_style),
            ]))
        })
        .collect();

    let list = List::new(items)
        .block(panel_block(" Options ", focused))
        .highlight_style(
            Style::default()
                .bg(Color::Indexed(236))
                .add_modifier(Modifier::BOLD),
        );

    frame.render_stateful_widget(list, area, &mut app.option_state);
}

fn draw_progress(frame: &mut Frame, app: &App, area: Rect) {
    let ratio = if app.progress.overall.is_finite() {
        app.progress.overall.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let color = if app.run.is_some() {
        Color::Yellow
    } else if let Some(outcome) = &app.last_outcome {
        if outcome.failures > 0 {
            Color::Red
        } else if outcome.cancelled {
            Color::Yellow
        } else {
            Color::Cyan
        }
    } else {
        Color::Cyan
    };

    let gauge = Gauge::default()
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(" Progress "),
        )
        .gauge_style(Style::default().fg(color).bg(Color::Black))
        .ratio(ratio)
        .label(app.progress_label());

    frame.render_widget(gauge, area);
}

fn draw_log(frame: &mut Frame, app: &App, area: Rect) {
    let focused = app.focus == Focus::Log;
    let inner_height = area.height.saturating_sub(2) as usize;
    let total = app.log.len();
    let max_scroll = total.saturating_sub(inner_height);
    let scroll = app.log_scroll.min(max_scroll);
    let start = total.saturating_sub(inner_height + scroll);
    let end = (start + inner_height).min(total);

    let lines: Vec<Line> = app
        .log
        .get(start..end)
        .map(|entries| {
            entries
                .iter()
                .map(|entry| {
                    Line::from(Span::styled(
                        entry.text.clone(),
                        Style::default().fg(entry.kind.color()),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();

    let title = if scroll == 0 {
        " Log · follow ".to_string()
    } else {
        format!(" Log · +{scroll} ")
    };
    let block = panel_block(title, focused);

    let body = if lines.is_empty() {
        Paragraph::new("No log yet.")
            .style(Style::default().fg(Color::DarkGray))
            .block(block)
    } else {
        Paragraph::new(Text::from(lines)).block(block)
    };
    frame.render_widget(body, area);
}

fn draw_hint(frame: &mut Frame, app: &App, area: Rect) {
    let (text, error) = app.hint();
    let style = if error {
        Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::Gray)
    };
    let prefix = if error { "! " } else { "› " };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(format!("{prefix}{text}"), style))),
        area,
    );
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let focus = match app.focus {
        Focus::Files => "Files",
        Focus::Options => "Options",
        Focus::Log => "Log",
    };
    let text = format!(" {}  ·  focus: {focus} ", app.footer());
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            text,
            Style::default().fg(Color::DarkGray).bg(Color::Indexed(235)),
        ))),
        area,
    );
}

fn panel_block(title: impl Into<String>, focused: bool) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .title(title.into())
        .border_style(Style::default().fg(if focused {
            Color::Cyan
        } else {
            Color::DarkGray
        }))
}

fn draw_edit(frame: &mut Frame, area: Rect, text_area: &tui_textarea::TextArea) {
    let width = area.width.saturating_sub(4).min(78);
    let height = 5.min(area.height);
    let rect = centered_rect(width, height, area);
    frame.render_widget(Clear, rect);
    frame.render_widget(text_area, rect);
}

fn draw_add_files(frame: &mut Frame, area: Rect, text_area: &tui_textarea::TextArea) {
    let width = area.width.saturating_sub(4).min(94);
    let height = area.height.saturating_sub(6).clamp(8, 16);
    let rect = centered_rect(width, height, area);
    frame.render_widget(Clear, rect);
    frame.render_widget(text_area, rect);
}

/// Native model picker: filter input on top, grouped list below.
fn draw_model_picker(
    frame: &mut Frame,
    area: Rect,
    filter: &tui_textarea::TextArea,
    selected: usize,
    entries: &[ModelEntry],
) {
    let width = area.width.saturating_sub(4).min(80);
    let height = area.height.saturating_sub(4).clamp(8, 24);
    let rect = centered_rect(width, height, area);
    frame.render_widget(Clear, rect);

    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(Color::Cyan))
        .title(" Model · type to filter · Enter select · Ctrl+E manual · Esc cancel ");
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(inner);

    frame.render_widget(filter, chunks[0]);

    let selected = clamp_selection(selected, entries.len());
    let dim = Style::default().fg(Color::DarkGray);
    let key_style = Style::default().fg(Color::Yellow);

    // Split into groups while keeping a global selection index.
    let downloaded = entries.iter().filter(|e| e.present).count();
    let total = entries.len();

    let mut items: Vec<ListItem> = Vec::new();
    let mut last_group: Option<bool> = None;

    for (index, entry) in entries.iter().enumerate() {
        if last_group != Some(entry.present) {
            last_group = Some(entry.present);
            let title = if entry.present {
                format!("── Downloaded ({downloaded}) ──")
            } else {
                format!(
                    "── Available, downloads on first use ({}) ──",
                    total - downloaded
                )
            };
            items.push(ListItem::new(Line::from(Span::styled(title, dim))));
        }

        let status = if entry.present {
            Span::styled(entry.status_label(), Style::default().fg(Color::Green))
        } else {
            Span::styled(entry.status_label(), Style::default().fg(Color::Yellow))
        };
        let size = match entry.size {
            Some(bytes) => Span::styled(format!("  {}", format_size(bytes)), dim),
            None => Span::raw(""),
        };
        let alias = match &entry.alias_of {
            Some(target) => Span::styled(format!("  alias → {target}"), dim),
            None => Span::raw(""),
        };

        let marker = if index == selected { "▌" } else { " " };
        let name_style = if index == selected {
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::White)
        };
        let spans = vec![
            Span::styled(marker, Style::default().fg(Color::Cyan)),
            Span::styled(
                format!("{} ", if index == selected { "›" } else { " " }),
                key_style,
            ),
            Span::styled(format!("{:<18}", entry.name), name_style),
            status,
            size,
            alias,
        ];

        items.push(ListItem::new(Line::from(spans)));
    }

    if items.is_empty() {
        items.push(ListItem::new(Line::from(Span::styled(
            "No models match.",
            dim,
        ))));
    }

    frame.render_widget(List::new(items), chunks[1]);
}

fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * 1024 * 1024;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.0} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.0} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

fn draw_confirm(frame: &mut Frame, area: Rect, message: &str) {
    let width = area.width.saturating_sub(4).min(70);
    let height = 5.min(area.height);
    let rect = centered_rect(width, height, area);
    frame.render_widget(Clear, rect);
    let body = format!("\n{message}");
    let paragraph = Paragraph::new(body)
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(Color::Red))
                .title(" Confirm · y/Enter = yes · n/Esc = cancel "),
        )
        .wrap(Wrap { trim: true });
    frame.render_widget(paragraph, rect);
}

fn draw_help(frame: &mut Frame, area: Rect, scroll: u16) {
    let width = area.width.saturating_sub(4).min(84);
    let height = area.height.saturating_sub(2).min(30);
    let rect = centered_rect(width, height, area);
    frame.render_widget(Clear, rect);

    let paragraph = Paragraph::new(help_lines())
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(Color::Cyan))
                .title(" Help · ↑↓ scroll · Esc close "),
        )
        .scroll((scroll, 0))
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, rect);
}

fn help_lines() -> Vec<Line<'static>> {
    let key = Style::default()
        .fg(Color::Yellow)
        .add_modifier(Modifier::BOLD);
    let dim = Style::default().fg(Color::Gray);
    let head = Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD);
    let white = Style::default()
        .fg(Color::White)
        .add_modifier(Modifier::BOLD);

    vec![
        Line::from(Span::styled("whisper-tui", white)),
        Line::from(Span::styled(
            "TUI wrapper for the openai-whisper command.",
            dim,
        )),
        Line::from(""),
        Line::from(Span::styled("GLOBAL", head)),
        Line::from(vec![
            Span::styled("  Tab / Shift+Tab  ", key),
            Span::styled("switch panel", dim),
        ]),
        Line::from(vec![
            Span::styled("  F5 / Ctrl+R      ", key),
            Span::styled("run the queue", dim),
        ]),
        Line::from(vec![
            Span::styled("  F6 / Esc         ", key),
            Span::styled("cancel the running job", dim),
        ]),
        Line::from(vec![
            Span::styled("  Ctrl+S           ", key),
            Span::styled("save configuration", dim),
        ]),
        Line::from(vec![
            Span::styled("  ? / F1           ", key),
            Span::styled("this help", dim),
        ]),
        Line::from(vec![
            Span::styled("  q / F10 / Ctrl+C ", key),
            Span::styled("quit", dim),
        ]),
        Line::from(""),
        Line::from(Span::styled("FILES", head)),
        Line::from(vec![
            Span::styled("  a                ", key),
            Span::styled("add paths (one per line)", dim),
        ]),
        Line::from(vec![
            Span::styled("  d                ", key),
            Span::styled("remove selected file", dim),
        ]),
        Line::from(vec![
            Span::styled("  Ctrl+F           ", key),
            Span::styled("pick files with fzf (optional)", dim),
        ]),
        Line::from(vec![
            Span::styled("  c / C            ", key),
            Span::styled("clear list / clear history (confirm)", dim),
        ]),
        Line::from(""),
        Line::from(Span::styled("OPTIONS", head)),
        Line::from(vec![
            Span::styled("  ↑ ↓              ", key),
            Span::styled("select an option", dim),
        ]),
        Line::from(vec![
            Span::styled("  ← → / Space      ", key),
            Span::styled("change value / toggle", dim),
        ]),
        Line::from(vec![
            Span::styled("  Enter            ", key),
            Span::styled("edit text or change value", dim),
        ]),
        Line::from(vec![
            Span::styled("  Model + Enter    ", key),
            Span::styled("model picker: filter, [ready]/[download], size", dim),
        ]),
        Line::from(vec![
            Span::styled("  Model + e        ", key),
            Span::styled("manual model name / .pt path", dim),
        ]),
        Line::from(""),
        Line::from(Span::styled("LOG", head)),
        Line::from(vec![
            Span::styled("  ↑ ↓ / PgUp PgDn  ", key),
            Span::styled("scroll the log", dim),
        ]),
        Line::from(vec![
            Span::styled("  End              ", key),
            Span::styled("jump back to the live log", dim),
        ]),
        Line::from(""),
        Line::from(Span::styled("NOTES", head)),
        Line::from(Span::styled(
            "  Default model directory: /home/suckseed/Models/whisper.",
            dim,
        )),
        Line::from(Span::styled(
            "  Missing models are downloaded by whisper into that folder.",
            dim,
        )),
        Line::from(Span::styled(
            "  Format all produces txt, vtt, srt, tsv, and json.",
            dim,
        )),
        Line::from(Span::styled(
            "  Change the current model with Enter on the Model row.",
            dim,
        )),
        Line::from(Span::styled(
            "  Search dirs: comma-separated folders scanned by Ctrl+F.",
            dim,
        )),
        Line::from(Span::styled(
            "  Clear history (C) removes queue + recent; settings are kept.",
            dim,
        )),
    ]
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width.saturating_sub(width)) / 2,
        area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    )
}
