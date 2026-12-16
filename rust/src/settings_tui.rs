//! Dynamic settings TUI (`bulker settings` on a real terminal):
//! a clean, minimal, "glassy" ratatui page — rounded dim borders, one
//! accent colour per provider (Apple Music = glassy pink, YouTube = red,
//! General = teal), arrow-key navigation, Tab switches tabs live, and
//! editors open in-place instead of print-and-ask prompts. When stdin or
//! stdout is not a TTY, `settings::run` falls back to the line-based page.
//!
//! Keys (browse): ↑/↓ or j/k move · Tab/→ next tab · Shift-Tab/← previous ·
//! a/y/g jump to tab · Enter edit · w wrapper controls · r refresh status · q quit.
//! Keys (choice editor): ↑/↓ move · Enter select · Esc cancel.
//! Keys (text editor): type · Backspace · Enter save · Esc cancel.

use anyhow::Result;
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph, Wrap},
    Terminal,
};
use std::io;

use crate::config;
use crate::music::{download_dir, APPLE_CODECS};
use crate::settings::{
    apple_info_lines, current_value, display_value, items, save_value, youtube_info_lines, Edit,
    Tab,
};

/// Muted blue-grey used for every border — the "frosted glass" frame;
/// only the active tab and the selection carry the provider accent.
const DIM: Color = Color::Rgb(96, 102, 128);
const FAINT: Color = Color::Rgb(150, 158, 182);

fn accent(tab: Tab) -> Color {
    match tab {
        // Apple Music: glassy pink (the service's gradient, softened).
        Tab::Apple => Color::Rgb(250, 92, 124),
        // YouTube: red.
        Tab::YouTube => Color::Rgb(255, 62, 62),
        Tab::General => Color::Rgb(45, 212, 191),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    None,
    Quit,
    OpenWrapper,
}

#[derive(Clone, Debug, PartialEq)]
struct Choice {
    value: Option<String>,
    label: String,
    custom: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum TextKind {
    Free,
    Number,
    PriorityList,
}

#[derive(Clone, Debug, PartialEq)]
enum Mode {
    Browse,
    Choice { options: Vec<Choice>, cursor: usize },
    Text { buffer: String, kind: TextKind },
}

pub struct App {
    tab: Tab,
    selected: usize,
    mode: Mode,
    status: String,
    info_lines: Vec<String>,
    list_state: ListState,
}

impl App {
    pub fn new(tab: Tab) -> Self {
        let mut app = App {
            tab,
            selected: 0,
            mode: Mode::Browse,
            status: String::new(),
            info_lines: Vec::new(),
            list_state: ListState::default(),
        };
        app.refresh_info();
        app
    }

    fn refresh_info(&mut self) {
        self.info_lines = match self.tab {
            Tab::Apple => apple_info_lines(),
            Tab::YouTube => youtube_info_lines(),
            Tab::General => vec![format!("downloads go to: {}", download_dir().display())],
        };
    }

    fn item_count(&self) -> usize {
        items(self.tab).len()
    }

    fn current_item(&self) -> crate::settings::Item {
        let list = items(self.tab);
        list[self.selected.min(list.len().saturating_sub(1))].clone()
    }

    fn move_selection(&mut self, delta: isize) {
        let n = self.item_count();
        if n == 0 {
            return;
        }
        let i = self.selected as isize;
        self.selected = ((i + delta).rem_euclid(n as isize)) as usize;
    }

    fn switch_tab(&mut self, tab: Tab) {
        if tab != self.tab {
            self.tab = tab;
            self.selected = 0;
            self.mode = Mode::Browse;
            self.refresh_info();
        }
    }

    fn start_edit(&mut self) {
        let item = self.current_item();
        match &item.edit {
            Edit::Choice(raw) => {
                let mut options = vec![Choice {
                    value: None,
                    label: format!("(unset) — {}", item.unset_label),
                    custom: false,
                }];
                for (v, l) in raw {
                    let label = match (item.key, v.as_str()) {
                        ("ARIA2C_ENABLED", "1") => "on".to_string(),
                        ("ARIA2C_ENABLED", "0") => "off".to_string(),
                        _ => l.clone(),
                    };
                    options.push(Choice {
                        value: Some(v.clone()),
                        label,
                        custom: v == "__custom__",
                    });
                }
                let cur = current_value(&item);
                let cursor = options
                    .iter()
                    .position(|c| c.value.is_some() && c.value == cur)
                    .unwrap_or(0);
                self.mode = Mode::Choice { options, cursor };
            }
            Edit::Text => {
                self.mode = Mode::Text {
                    buffer: current_value(&item).unwrap_or_default(),
                    kind: TextKind::Free,
                };
            }
            Edit::Number => {
                self.mode = Mode::Text {
                    buffer: current_value(&item).unwrap_or_default(),
                    kind: TextKind::Number,
                };
            }
        }
    }

    fn apply_save(&mut self, value: Option<String>) {
        let item = self.current_item();
        self.status = match save_value(item.key, value) {
            Ok(m) => m,
            Err(e) => format!("error saving {}: {e}", item.key),
        };
        self.mode = Mode::Browse;
        self.refresh_info();
    }

    fn confirm_choice(&mut self) {
        let Mode::Choice { options, cursor } = &self.mode else {
            return;
        };
        let Some(choice) = options.get(*cursor).cloned() else {
            return;
        };
        if choice.custom {
            self.mode = Mode::Text {
                buffer: String::new(),
                kind: TextKind::PriorityList,
            };
            self.status = "type a comma list like alac,aac — Enter saves, Esc cancels".into();
        } else {
            self.apply_save(choice.value.clone());
        }
    }

    fn confirm_text(&mut self) {
        let Mode::Text { buffer, kind } = &self.mode else {
            return;
        };
        let v = buffer.trim().to_string();
        match kind {
            TextKind::Number => {
                if v.is_empty() {
                    self.apply_save(None);
                } else if v.parse::<u64>().is_ok() {
                    self.apply_save(Some(v));
                } else {
                    self.status = format!("'{v}' is not a non-negative number");
                }
            }
            TextKind::PriorityList => {
                if v.is_empty() {
                    self.mode = Mode::Browse;
                    self.status = "cancelled".into();
                } else if v.split(',').all(|t| APPLE_CODECS.contains(&t.trim())) {
                    self.apply_save(Some(v));
                } else {
                    self.status =
                        format!("unknown codec in '{v}' (one of {})", APPLE_CODECS.join("|"));
                }
            }
            TextKind::Free => {
                if v.is_empty() {
                    self.apply_save(None);
                } else {
                    self.apply_save(Some(v));
                }
            }
        }
    }

    /// One keypress → what the terminal loop should do next.
    pub fn handle_key(&mut self, code: KeyCode) -> Action {
        match &mut self.mode {
            Mode::Browse => match code {
                KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
                KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
                KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                    let t = self.tab.next();
                    self.switch_tab(t);
                }
                KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                    let t = self.tab.prev();
                    self.switch_tab(t);
                }
                KeyCode::Char('a') => self.switch_tab(Tab::Apple),
                KeyCode::Char('y') => self.switch_tab(Tab::YouTube),
                KeyCode::Char('g') => self.switch_tab(Tab::General),
                KeyCode::Enter | KeyCode::Char('e') => self.start_edit(),
                KeyCode::Char('w') => return Action::OpenWrapper,
                KeyCode::Char('r') => {
                    self.refresh_info();
                    self.status = "status refreshed".into();
                }
                KeyCode::Char('q') | KeyCode::Esc => return Action::Quit,
                _ => {}
            },
            Mode::Choice { options, cursor } => match code {
                KeyCode::Up | KeyCode::Char('k') => {
                    *cursor = if *cursor == 0 {
                        options.len().saturating_sub(1)
                    } else {
                        *cursor - 1
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    *cursor = (*cursor + 1) % options.len().max(1);
                }
                KeyCode::Enter => self.confirm_choice(),
                KeyCode::Esc => {
                    self.mode = Mode::Browse;
                    self.status = "cancelled".into();
                }
                _ => {}
            },
            Mode::Text { buffer, kind } => match code {
                KeyCode::Esc => {
                    self.mode = Mode::Browse;
                    self.status = "cancelled".into();
                }
                KeyCode::Enter => self.confirm_text(),
                KeyCode::Backspace => {
                    buffer.pop();
                }
                KeyCode::Char(c) => {
                    if *kind != TextKind::Number || c.is_ascii_digit() {
                        buffer.push(c);
                    }
                }
                _ => {}
            },
        }
        Action::None
    }

    // --- rendering -----------------------------------------------------------

    fn ui(&mut self, f: &mut ratatui::Frame) {
        let acc = accent(self.tab);
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(8),
                Constraint::Length(4),
            ])
            .split(f.area());

        // Header: title + provider tabs (active tab = provider accent).
        let mut spans: Vec<Span> = vec![
            Span::styled(
                " Bulker Settings ",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
        ];
        for t in Tab::all() {
            if t == self.tab {
                spans.push(Span::styled(
                    format!(" {} ", t.label()),
                    Style::default()
                        .bg(acc)
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD),
                ));
            } else {
                spans.push(Span::styled(
                    format!(" {} ", t.label()),
                    Style::default().fg(FAINT),
                ));
            }
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            format!("  {}", config::dotenv_path().display()),
            Style::default().fg(DIM),
        ));
        let header = Paragraph::new(Line::from(spans)).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(DIM))
                .title(Span::styled(" Settings ", Style::default().fg(acc))),
        );
        f.render_widget(header, chunks[0]);

        // Body: settings list (left) + status/editor panel (right).
        let body = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
            .split(chunks[1]);

        let editing = self.mode != Mode::Browse;
        let list_items: Vec<ListItem> = items(self.tab)
            .iter()
            .map(|it| {
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("{:<30}", it.label),
                        Style::default().fg(Color::White),
                    ),
                    Span::styled(" = ", Style::default().fg(DIM)),
                    Span::styled(display_value(it), Style::default().fg(FAINT)),
                ]))
            })
            .collect();
        self.list_state.select(Some(self.selected));
        let list = List::new(list_items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(if editing { DIM } else { acc }))
                    .title(Span::styled(
                        format!(" {} ", self.tab.label()),
                        Style::default()
                            .fg(if editing { DIM } else { acc })
                            .add_modifier(Modifier::BOLD),
                    )),
            )
            .highlight_style(
                Style::default()
                    .bg(acc)
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ ");
        f.render_stateful_widget(list, body[0], &mut self.list_state);

        let panel_block = |title: String| {
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(DIM))
                .title(Span::styled(title, Style::default().fg(acc)))
        };
        match &self.mode {
            Mode::Browse => {
                let text: Vec<Line> = self
                    .info_lines
                    .iter()
                    .map(|l| Line::from(Span::styled(l.clone(), Style::default().fg(FAINT))))
                    .collect();
                let p = Paragraph::new(text)
                    .block(panel_block(" Status ".into()))
                    .wrap(Wrap { trim: false });
                f.render_widget(p, body[1]);
            }
            Mode::Choice { options, cursor } => {
                let item = self.current_item();
                let list_items: Vec<ListItem> = options
                    .iter()
                    .map(|c| ListItem::new(Line::from(Span::raw(c.label.clone()))))
                    .collect();
                let mut st = ListState::default();
                st.select(Some(*cursor));
                let list = List::new(list_items)
                    .block(panel_block(format!(" Choose: {} ", item.label)))
                    .highlight_style(
                        Style::default()
                            .bg(acc)
                            .fg(Color::Black)
                            .add_modifier(Modifier::BOLD),
                    )
                    .highlight_symbol("▸ ");
                f.render_stateful_widget(list, body[1], &mut st);
            }
            Mode::Text { buffer, .. } => {
                let item = self.current_item();
                let hint = match self.mode {
                    Mode::Text {
                        kind: TextKind::Number,
                        ..
                    } => "digits only · Enter saves · empty clears · Esc cancels",
                    Mode::Text {
                        kind: TextKind::PriorityList,
                        ..
                    } => "e.g. alac,aac · Enter saves · Esc cancels",
                    _ => "Enter saves · empty clears · Esc cancels",
                };
                let text = vec![
                    Line::from(Span::styled(
                        format!("current: {}", display_value(&item)),
                        Style::default().fg(DIM),
                    )),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled(
                            buffer.clone(),
                            Style::default()
                                .fg(Color::White)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled("█", Style::default().fg(acc)),
                    ]),
                    Line::from(""),
                    Line::from(Span::styled(hint, Style::default().fg(DIM))),
                ];
                let p = Paragraph::new(text)
                    .block(panel_block(format!(" {} ", item.label)))
                    .wrap(Wrap { trim: false });
                f.render_widget(p, body[1]);
            }
        }

        // Footer: transient status line + contextual key hints.
        let hints = match &self.mode {
            Mode::Browse => {
                "↑↓ move · Tab next tab · a/y/g jump · Enter edit · w wrapper · r refresh · q quit"
            }
            Mode::Choice { .. } => "↑↓ choose · Enter select · Esc cancel",
            Mode::Text { .. } => "type to edit · Enter save · Esc cancel",
        };
        let footer = Paragraph::new(vec![
            Line::from(Span::styled(
                if self.status.is_empty() {
                    " ".to_string()
                } else {
                    self.status.clone()
                },
                Style::default().fg(acc),
            )),
            Line::from(Span::styled(hints, Style::default().fg(DIM))),
        ])
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(DIM)),
        );
        f.render_widget(footer, chunks[2]);
    }
}

/// Run the dynamic TUI. Returns when the user quits (or the terminal errors).
pub fn run_tui(tab0: Tab) -> i32 {
    let mut app = App::new(tab0);
    loop {
        match run_once(&mut app) {
            Ok(Action::Quit) => return 0,
            Ok(Action::OpenWrapper) => {
                crate::wrapper::run_wrapper_menu();
                app.mode = Mode::Browse;
                app.refresh_info();
            }
            Ok(Action::None) => return 0,
            Err(e) => {
                eprintln!("settings TUI error: {e}");
                return 1;
            }
        }
    }
}

fn run_once(app: &mut App) -> Result<Action> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut action = Action::Quit;
    loop {
        terminal.draw(|f| app.ui(f))?;
        if let Event::Key(key) = event::read()? {
            if key.kind == KeyEventKind::Press {
                action = app.handle_key(key.code);
                if action != Action::None {
                    break;
                }
            }
        }
    }

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    Ok(action)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browse_navigation_and_tabs() {
        let mut app = App::new(Tab::Apple);
        let first = app.selected;
        assert_eq!(app.handle_key(KeyCode::Down), Action::None);
        assert_eq!(app.selected, first + 1);
        assert_eq!(app.handle_key(KeyCode::Up), Action::None);
        assert_eq!(app.selected, first);
        // Up from the first item wraps to the last.
        app.handle_key(KeyCode::Up);
        assert_eq!(app.selected, app.item_count() - 1);
        // Tab cycles Apple → YouTube → General → Apple and resets selection.
        assert_eq!(app.handle_key(KeyCode::Tab), Action::None);
        assert_eq!(app.tab, Tab::YouTube);
        assert_eq!(app.selected, 0);
        app.handle_key(KeyCode::Tab);
        assert_eq!(app.tab, Tab::General);
        app.handle_key(KeyCode::Tab);
        assert_eq!(app.tab, Tab::Apple);
        // BackTab goes backwards; letter keys jump directly.
        app.handle_key(KeyCode::BackTab);
        assert_eq!(app.tab, Tab::General);
        app.handle_key(KeyCode::Char('y'));
        assert_eq!(app.tab, Tab::YouTube);
        assert_eq!(app.handle_key(KeyCode::Char('q')), Action::Quit);
    }

    #[test]
    fn edit_modes_open_and_cancel() {
        let mut app = App::new(Tab::YouTube);
        // Item 0 is the format choice editor.
        app.handle_key(KeyCode::Enter);
        assert!(matches!(app.mode, Mode::Choice { .. }));
        // Cancelling returns to browse without saving.
        app.handle_key(KeyCode::Esc);
        assert_eq!(app.mode, Mode::Browse);
        // Item 3 is the PO plugin dir text editor: typing + Esc discards.
        app.handle_key(KeyCode::Down);
        app.handle_key(KeyCode::Down);
        app.handle_key(KeyCode::Down);
        app.handle_key(KeyCode::Enter);
        assert!(matches!(app.mode, Mode::Text { .. }));
        app.handle_key(KeyCode::Char('x'));
        app.handle_key(KeyCode::Backspace);
        app.handle_key(KeyCode::Esc);
        assert_eq!(app.mode, Mode::Browse);
        // Number editor only accepts digits.
        app.handle_key(KeyCode::Down);
        app.handle_key(KeyCode::Down);
        app.handle_key(KeyCode::Enter);
        app.handle_key(KeyCode::Char('a'));
        app.handle_key(KeyCode::Char('7'));
        if let Mode::Text { buffer, .. } = &app.mode {
            assert!(buffer.chars().all(|c| c.is_ascii_digit()), "{buffer}");
        } else {
            panic!("expected text edit mode");
        }
        app.handle_key(KeyCode::Esc);
    }
}
