//! Dynamic main menu (`bulker` with no args, on a real terminal):
//! arrow-key selection in the same clean/glassy ratatui style as the
//! settings page, instead of the old print-and-type numbered list.
//! Keys: ↑/↓ or j/k move · Enter open · 1-7/0 jump straight to an item ·
//! r refresh wrapper status · q/Esc quit. When stdin/stdout is not a TTY,
//! `cli_tui_menu` in main.rs falls back to the line-based numbered menu.
//!
//! The terminal session is one `run_once` call returning a `MenuAction`;
//! the (async) caller runs the chosen command in cooked mode, then calls
//! again — so interactive sub-flows (download prompts, the settings TUI,
//! the settings/bridge servers) never fight over raw mode.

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
    widgets::{Block, BorderType, Borders, List, ListItem, ListState, Paragraph},
    Terminal,
};
use std::io;

const DIM: Color = Color::Rgb(96, 102, 128);
const FAINT: Color = Color::Rgb(150, 158, 182);
const ACCENT: Color = Color::Rgb(45, 212, 191); // teal — neutral "app" accent
const WARN: Color = Color::Rgb(255, 98, 98);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuAction {
    None,
    Quit,
    Download,
    Push,
    Songs,
    Bridge,
    Doctor,
    Wrapper,
    Settings,
}

/// Row order; index 7 (Quit) is selectable like any other row.
const ITEMS: [(MenuAction, char, &str); 8] = [
    (
        MenuAction::Download,
        '1',
        "Download music (Apple AAC/ALAC via gamdl, other URLs via yt-dlp)",
    ),
    (MenuAction::Push, '2', "Push music to phone (folder picker)"),
    (MenuAction::Songs, '3', "List downloaded songs library"),
    (
        MenuAction::Bridge,
        '4',
        "Browser bridge (extension pairing on 127.0.0.1:37645)",
    ),
    (
        MenuAction::Doctor,
        '5',
        "Doctor (check every part of the setup)",
    ),
    (MenuAction::Wrapper, '6', "gamdl + wrapper-v2 Docker"),
    (
        MenuAction::Settings,
        '7',
        "Settings (tabbed: Apple Music / YouTube / General)",
    ),
    (MenuAction::Quit, '0', "Quit"),
];

pub struct MenuApp {
    selected: usize,
    wrapper_status: String,
    status: String,
    list_state: ListState,
}

impl MenuApp {
    pub fn new() -> Self {
        MenuApp {
            selected: 0,
            wrapper_status: crate::wrapper::probe().summary(),
            status: String::new(),
            list_state: ListState::default(),
        }
    }

    pub fn refresh_status(&mut self) {
        self.wrapper_status = crate::wrapper::probe().summary();
    }

    fn move_selection(&mut self, delta: isize) {
        let n = ITEMS.len() as isize;
        self.selected = ((self.selected as isize + delta).rem_euclid(n)) as usize;
    }

    fn activate(&mut self, idx: usize) -> MenuAction {
        self.selected = idx;
        ITEMS[idx].0
    }

    /// One keypress → action for the caller (None = keep browsing).
    pub fn handle_key(&mut self, code: KeyCode) -> MenuAction {
        match code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_selection(-1);
                MenuAction::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_selection(1);
                MenuAction::None
            }
            KeyCode::Enter => self.activate(self.selected),
            KeyCode::Char('q') | KeyCode::Esc => MenuAction::Quit,
            KeyCode::Char('r') => {
                self.refresh_status();
                self.status = "wrapper status refreshed".into();
                MenuAction::None
            }
            // Number keys keep the old menu's muscle memory: jump + open.
            KeyCode::Char(c) if c.is_ascii_digit() => {
                match ITEMS.iter().position(|(_, key, _)| *key == c) {
                    Some(i) => self.activate(i),
                    None => MenuAction::None,
                }
            }
            _ => MenuAction::None,
        }
    }

    fn ui(&mut self, f: &mut ratatui::Frame) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3),
                Constraint::Min(8),
                Constraint::Length(4),
            ])
            .split(f.area());

        let header = Paragraph::new(Line::from(vec![
            Span::styled(
                " Bulker ",
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "terminal music downloader — Apple Music via gamdl · YouTube via yt-dlp · adb push",
                Style::default().fg(DIM),
            ),
        ]))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(DIM))
                .title(Span::styled(" Bulker ", Style::default().fg(ACCENT))),
        );
        f.render_widget(header, chunks[0]);

        let logged_out = self.wrapper_status.contains("logged_out");
        let list_items: Vec<ListItem> = ITEMS
            .iter()
            .map(|(action, key, label)| {
                let mut spans = vec![
                    Span::styled(format!("{key}  "), Style::default().fg(DIM)),
                    Span::styled(*label, Style::default().fg(Color::White)),
                ];
                if *action == MenuAction::Wrapper {
                    spans.push(Span::styled(" — ", Style::default().fg(DIM)));
                    spans.push(Span::styled(
                        self.wrapper_status.clone(),
                        Style::default().fg(if logged_out { WARN } else { FAINT }),
                    ));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();
        self.list_state.select(Some(self.selected));
        let list = List::new(list_items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(ACCENT))
                    .title(Span::styled(
                        " Menu ",
                        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
                    )),
            )
            .highlight_style(
                Style::default()
                    .bg(ACCENT)
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ ");
        f.render_stateful_widget(list, chunks[1], &mut self.list_state);

        let footer = Paragraph::new(vec![
            Line::from(Span::styled(
                if self.status.is_empty() {
                    " ".to_string()
                } else {
                    self.status.clone()
                },
                Style::default().fg(ACCENT),
            )),
            Line::from(Span::styled(
                "↑↓ move · Enter open · 1-7 jump+open · r refresh wrapper status · q quit",
                Style::default().fg(DIM),
            )),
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

/// One terminal session: draw until a key chooses an action, then tear
/// down raw mode so the caller can run its (cooked-mode) command.
pub fn run_once(app: &mut MenuApp) -> Result<MenuAction> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut action = MenuAction::Quit;
    loop {
        terminal.draw(|f| app.ui(f))?;
        if let Event::Key(key) = event::read()? {
            if key.kind == KeyEventKind::Press {
                action = app.handle_key(key.code);
                if action != MenuAction::None {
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

    fn app_without_probe() -> MenuApp {
        // MenuApp::new probes docker/gamdl; tests poke a bare struct instead.
        MenuApp {
            selected: 0,
            wrapper_status: String::new(),
            status: String::new(),
            list_state: ListState::default(),
        }
    }

    #[test]
    fn navigation_wraps_and_enter_activates() {
        let mut app = app_without_probe();
        assert_eq!(app.handle_key(KeyCode::Down), MenuAction::None);
        assert_eq!(app.selected, 1);
        assert_eq!(app.handle_key(KeyCode::Up), MenuAction::None);
        assert_eq!(app.selected, 0);
        // Up from the first row wraps to Quit; Enter there quits.
        app.handle_key(KeyCode::Up);
        assert_eq!(app.selected, ITEMS.len() - 1);
        assert_eq!(app.handle_key(KeyCode::Enter), MenuAction::Quit);
        // Enter on row 0 downloads.
        app.selected = 0;
        assert_eq!(app.handle_key(KeyCode::Enter), MenuAction::Download);
    }

    #[test]
    fn digit_keys_jump_and_open() {
        let mut app = app_without_probe();
        assert_eq!(app.handle_key(KeyCode::Char('6')), MenuAction::Wrapper);
        assert_eq!(app.selected, 5);
        assert_eq!(app.handle_key(KeyCode::Char('7')), MenuAction::Settings);
        assert_eq!(app.handle_key(KeyCode::Char('0')), MenuAction::Quit);
        assert_eq!(app.handle_key(KeyCode::Char('q')), MenuAction::Quit);
        assert_eq!(app.handle_key(KeyCode::Esc), MenuAction::Quit);
    }
}
