//! Small terminal view over the same public, no-account sources used by the desktop poll.

use crate::sources::{self, Deal, Free};
use crate::stores;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use ratatui::crossterm::{
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
    Terminal,
};
use std::{io, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Quit,
    Refresh,
    Up,
    Down,
    NextTab,
    PreviousTab,
    SelectTab(usize),
    Open,
    Ignore,
}

fn key_action(key: KeyEvent) -> Action {
    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => Action::Quit,
        KeyCode::Char('r') => Action::Refresh,
        KeyCode::Up | KeyCode::Char('k') => Action::Up,
        KeyCode::Down | KeyCode::Char('j') => Action::Down,
        KeyCode::Tab | KeyCode::Char('l') => Action::NextTab,
        KeyCode::BackTab | KeyCode::Char('h') => Action::PreviousTab,
        KeyCode::Char('1') => Action::SelectTab(0),
        KeyCode::Char('2') => Action::SelectTab(1),
        KeyCode::Char('3') => Action::SelectTab(2),
        KeyCode::Enter => Action::Open,
        _ => Action::Ignore,
    }
}

#[derive(Clone, Debug, Default)]
struct Row {
    title: String,
    store: String,
    detail: String,
    url: String,
}

fn free_row(item: &Free) -> Row {
    let detail = item
        .end_date
        .as_deref()
        .map(|date| format!("ends {date}"))
        .unwrap_or_default();
    Row {
        title: if item.kind == "weekend" && !item.title.starts_with("Free weekend (app ") {
            format!("Free weekend: {}", item.title)
        } else {
            item.title.clone()
        },
        store: item.source.clone(),
        detail,
        url: item.url.clone(),
    }
}

fn deal_row(item: &Deal) -> Row {
    Row {
        title: item.title.clone(),
        store: item.shop.clone(),
        detail: format!("${:.2} · {}% off", item.price, item.cut),
        url: item.url.clone(),
    }
}

fn row_text(row: &Row) -> String {
    if row.detail.is_empty() {
        format!("{}  [{}]", row.title, row.store)
    } else {
        format!("{}  [{}]  {}", row.title, row.store, row.detail)
    }
}

#[derive(Default)]
struct Data {
    free: Vec<Row>,
    free_feeds: [Vec<Free>; 5],
    deals: Vec<Row>,
    sales: Vec<Row>,
    errors: Vec<String>,
}

impl Data {
    fn rows(&self, tab: usize) -> &[Row] {
        match tab {
            0 => &self.free,
            1 => &self.deals,
            _ => &self.sales,
        }
    }

    fn update_free(&mut self, feeds: [(&str, sources::R<Vec<Free>>); 5], errors: &mut Vec<String>) {
        // Cache before deduplication so a failed feed can still supply a shared title.
        for (cached, (name, result)) in self.free_feeds.iter_mut().zip(feeds) {
            match result {
                Ok(items) => *cached = items,
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
        let items = self.free_feeds.iter().flatten().cloned().collect();
        let today = (crate::now_ms() / 86_400_000) as i64;
        self.free = crate::dedupe_free(sources::open_on(items, today)).iter().map(free_row).collect();
    }

    async fn refresh(&mut self) {
        let (epic, steam, keep, weekends, gamerpower, hot, steam_sales, gog_sales, epic_sales) = tokio::join!(
            sources::epic_free(),
            sources::steam_free_featured(),
            sources::steam_free_to_keep(),
            sources::steam_free_weekends(),
            sources::gamerpower(),
            sources::cheapshark_deals(),
            sources::steam_sales(),
            sources::gog_sales(),
            stores::epic_sales(),
        );
        let mut errors = Vec::new();
        self.update_free([
            ("Epic free games", epic.map(|(now, _)| now)),
            ("Steam free games", steam),
            ("Steam free to keep", keep),
            ("GamerPower giveaways", gamerpower),
            ("Steam free weekends", weekends),
        ], &mut errors);

        match hot {
            Ok(items) => self.deals = items.iter().map(deal_row).collect(),
            Err(e) => errors.push(format!("Hot deals: {e}")),
        }
        let mut sales = std::mem::take(&mut self.sales);
        for (name, store, result) in [
            ("Steam sales", "Steam", steam_sales),
            ("GOG sales", "GOG", gog_sales),
            ("Epic sales", "Epic", epic_sales),
        ] {
            match result {
                Ok(items) => {
                    sales.retain(|row| row.store != store);
                    sales.extend(items.iter().map(deal_row));
                }
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
        self.sales = sales;
        self.errors = errors;
    }
}

struct TerminalSession;

impl TerminalSession {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        if let Err(error) = execute!(io::stdout(), EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(error);
        }
        Ok(Self)
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::IsTerminal;
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("--tui needs an interactive terminal".into());
    }
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let _session = TerminalSession::enter()?;
    let runtime = tokio::runtime::Runtime::new()?;
    let mut data = Data::default();
    let mut tab = 0usize;
    let mut selected = [0usize; 3];
    terminal.draw(|frame| draw(frame, &data, tab, 0, "Loading…"))?;
    runtime.block_on(data.refresh());
    let mut status = "Loaded".to_string();

    loop {
        terminal.draw(|frame| draw(frame, &data, tab, selected[tab], &status))?;
        if !event::poll(Duration::from_millis(150))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        // Windows reports the key release too: without this every key would act twice.
        // Repeats stay, so holding Down keeps moving.
        if key.kind == KeyEventKind::Release {
            continue;
        }
        match key_action(key) {
            Action::Quit => break,
            Action::Refresh => {
                status = "Refreshing…".into();
                terminal.draw(|frame| draw(frame, &data, tab, selected[tab], &status))?;
                runtime.block_on(data.refresh());
                status = if data.errors.is_empty() {
                    "Updated".into()
                } else {
                    "Partial update".into()
                };
                for (i, sel) in selected.iter_mut().enumerate() {
                    *sel = (*sel).min(data.rows(i).len().saturating_sub(1));
                }
            }
            Action::Up => selected[tab] = selected[tab].saturating_sub(1),
            Action::Down => {
                selected[tab] = (selected[tab] + 1).min(data.rows(tab).len().saturating_sub(1))
            }
            Action::NextTab => tab = (tab + 1) % 3,
            Action::PreviousTab => tab = (tab + 2) % 3,
            Action::SelectTab(next) => tab = next,
            Action::Open => {
                if let Some(row) = data.rows(tab).get(selected[tab]) {
                    status = match open_link(&row.url) {
                        Ok(()) => "Opened in browser".into(),
                        Err(e) => format!("Could not open link: {e}"),
                    };
                }
            }
            Action::Ignore => {}
        }
    }
    Ok(())
}

fn draw(frame: &mut ratatui::Frame<'_>, data: &Data, tab: usize, selected: usize, status: &str) {
    let area = frame.area();
    let compact = area.height < 9;
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(if compact { 1 } else { 3 }),
        ])
        .split(area);
    let titles = ["1 Free now", "2 Hot deals", "3 Store sales"];
    let spans = titles
        .iter()
        .enumerate()
        .flat_map(|(i, title)| {
            let style = if i == tab {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            [Span::styled(format!(" {title} "), style), Span::raw("  ")]
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(Line::from(spans)).block(
            Block::default()
                .title("DealDrop · Tab or h/l switches · q quits")
                .borders(Borders::ALL),
        ),
        chunks[0],
    );
    let rows = data.rows(tab);
    let items = rows
        .iter()
        .map(|row| ListItem::new(row_text(row)))
        .collect::<Vec<_>>();
    let mut state = ListState::default();
    if !rows.is_empty() {
        state.select(Some(selected));
    }
    frame.render_stateful_widget(
        List::new(items)
            .block(
                Block::default()
                    .title(format!(
                        "{} · {} items",
                        titles[tab].split_once(' ').map_or(titles[tab], |(_, s)| s),
                        rows.len()
                    ))
                    .borders(Borders::ALL),
            )
            .highlight_style(Style::default().bg(Color::DarkGray).fg(Color::White))
            .highlight_symbol("› "),
        chunks[1],
        &mut state,
    );
    let error = data.errors.first().map(String::as_str).unwrap_or("");
    let text = if error.is_empty() {
        format!("{status}  |  ↑/↓ or j/k move · Enter opens · r refreshes")
    } else {
        format!("{status}  |  {error}")
    };
    frame.render_widget(
        Paragraph::new(text).block(Block::default().borders(if compact { Borders::NONE } else { Borders::ALL })),
        chunks[2],
    );
}

fn open_link(raw: &str) -> Result<(), String> {
    let url = crate::safe_https(raw).ok_or_else(|| "link rejected by HTTPS validation".to_string())?;
    tauri_plugin_opener::open_url(url.as_str(), None::<&str>).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_key_the_help_promises_is_bound() {
        let key = |code| key_action(KeyEvent::from(code));
        assert_eq!(key(KeyCode::Char('q')), Action::Quit);
        assert_eq!(key(KeyCode::Esc), Action::Quit);
        assert_eq!(key(KeyCode::Char('r')), Action::Refresh);
        assert_eq!(key(KeyCode::Up), Action::Up);
        assert_eq!(key(KeyCode::Char('k')), Action::Up);
        assert_eq!(key(KeyCode::Down), Action::Down);
        assert_eq!(key(KeyCode::Char('j')), Action::Down);
        assert_eq!(key(KeyCode::Tab), Action::NextTab);
        assert_eq!(key(KeyCode::Char('l')), Action::NextTab);
        assert_eq!(key(KeyCode::BackTab), Action::PreviousTab);
        assert_eq!(key(KeyCode::Char('h')), Action::PreviousTab);
        assert_eq!(key(KeyCode::Char('1')), Action::SelectTab(0));
        assert_eq!(key(KeyCode::Char('2')), Action::SelectTab(1));
        assert_eq!(key(KeyCode::Char('3')), Action::SelectTab(2));
        assert_eq!(key(KeyCode::Enter), Action::Open);
        assert_eq!(key(KeyCode::Char('x')), Action::Ignore);
        assert_eq!(key(KeyCode::F(5)), Action::Ignore);
    }

    #[test]
    fn rows_keep_long_wide_and_empty_pieces() {
        // CJK and emoji pass through as text: ratatui clips the display, not the string
        let wide = Row { title: "宇宙戦艦🚀ゲーム".into(), store: "Steam".into(), detail: String::new(), url: String::new() };
        assert_eq!(row_text(&wide), "宇宙戦艦🚀ゲーム  [Steam]");
        let long = Row { title: "x".repeat(500), store: "GOG".into(), detail: "ends 2026-12-31".into(), url: String::new() };
        assert_eq!(row_text(&long).chars().count(), 500 + "  [GOG]  ends 2026-12-31".chars().count());
        // a deal always names a price, even $0.00
        let deal = deal_row(&Deal { title: "Freeish".into(), shop: "Steam".into(), price: 0.0, cut: 100, url: "u".into(), ..Default::default() });
        assert_eq!(deal.detail, "$0.00 · 100% off");
        // a giveaway without an end date has no detail at all
        let endless = free_row(&Free { title: "QWOP".into(), source: "epic".into(), ..Default::default() });
        assert_eq!(row_text(&endless), "QWOP  [epic]");
    }

    #[test]
    fn open_link_refuses_everything_that_is_not_plain_https() {
        // these must fail before the opener is ever touched (the tests never open anything)
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "-flag", "steam://store/60", "", "not a url"] {
            assert!(open_link(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn key_bindings_map_to_actions() {
        assert_eq!(key_action(KeyEvent::from(KeyCode::Char('j'))), Action::Down);
        assert_eq!(
            key_action(KeyEvent::from(KeyCode::Char('3'))),
            Action::SelectTab(2)
        );
        assert_eq!(key_action(KeyEvent::from(KeyCode::Enter)), Action::Open);
        assert_eq!(key_action(KeyEvent::from(KeyCode::Esc)), Action::Quit);
    }

    #[test]
    fn refresh_keeps_only_failed_feed() {
        let game = |title: &str| Free { title: title.into(), ..Default::default() };
        let mut data = Data::default();
        let mut errors = vec![];
        for (epic, steam) in [(Ok(vec![game("Cached")]), "Old"), (Err("offline".into()), "New")] {
            data.update_free([("Epic", epic), ("Steam", Ok(vec![game(steam)])),
                ("Keep", Ok(vec![])), ("GP", Ok(vec![])), ("Weekend", Ok(vec![]))], &mut errors);
        }
        assert_eq!(errors, ["Epic: offline"]);
        assert_eq!(data.free.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Cached", "New"]);
    }

    #[test]
    fn short_terminal_shows_game_and_error() {
        let data = Data {
            free: vec![Row { title: "Hades".into(), ..Default::default() }],
            errors: vec!["Steam free games: offline".into()],
            ..Default::default()
        };
        let mut terminal = Terminal::new(ratatui::backend::TestBackend::new(50, 8)).unwrap();
        terminal.draw(|frame| draw(frame, &data, 0, 0, "Partial update")).unwrap();
        let screen: String = terminal.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(screen.contains("Hades") && screen.contains("Steam free games: offline"), "{screen}");
    }

    #[test]
    fn footer_shows_status_and_error() {
        use ratatui::backend::TestBackend;
        let data = Data { errors: vec!["Store failed".into()], ..Default::default() };
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        terminal.draw(|frame| draw(frame, &data, 0, 0, "Updated")).unwrap();
        let buffer = terminal.backend().buffer();
        // Inner footer line: one row above the bottom border of the 12-row screen.
        let line: String = (1..99).map(|x| buffer[(x, 10)].symbol()).collect();
        assert!(line.contains("Updated"), "{line:?}");
        assert!(line.contains("Store failed"), "{line:?}");
    }

    #[test]
    fn row_format_includes_store_and_price() {
        let row = Row {
            title: "Example Game".into(),
            store: "Steam".into(),
            detail: "$4.99 · 50% off".into(),
            url: String::new(),
        };
        assert_eq!(row_text(&row), "Example Game  [Steam]  $4.99 · 50% off");
    }

    #[test]
    fn free_rows_show_the_end_date_and_deal_rows_the_price() {
        let free = free_row(&Free {
            title: "Hades".into(), source: "steam".into(), url: "https://store.steampowered.com/app/1091500".into(),
            end_date: Some("2026-10-24 23:59:59".into()), ..Default::default()
        });
        assert_eq!((free.title.as_str(), free.store.as_str(), free.detail.as_str()), ("Hades", "steam", "ends 2026-10-24 23:59:59"));
        assert_eq!(free.url, "https://store.steampowered.com/app/1091500");
        // no end date (a permanent giveaway): no detail, so row_text leaves the trailing part off
        let endless = free_row(&Free { title: "QWOP".into(), source: "other".into(), ..Default::default() });
        assert_eq!(endless.detail, "");
        assert_eq!(row_text(&endless), "QWOP  [other]");
        let deal = deal_row(&Deal { title: "Control".into(), shop: "Epic".into(), price: 5.0, cut: 75, url: "u".into(), ..Default::default() });
        assert_eq!((deal.title.as_str(), deal.store.as_str(), deal.detail.as_str()), ("Control", "Epic", "$5.00 · 75% off"));
    }

    #[test]
    fn weekend_rows_identify_temporary_access() {
        let weekend = free_row(&Free {
            title: "Hades".into(),
            source: "steam".into(),
            kind: "weekend".into(),
            end_date: Some("2026-10-24 23:59:59".into()),
            ..Default::default()
        });
        assert_eq!(weekend.title, "Free weekend: Hades");
        assert_eq!(weekend.detail, "ends 2026-10-24 23:59:59");

        let placeholder = free_row(&Free {
            title: "Free weekend (app 42)".into(),
            source: "steam".into(),
            kind: "weekend".into(),
            ..Default::default()
        });
        assert_eq!(placeholder.title, "Free weekend (app 42)");

        let permanent = free_row(&Free {
            title: "Hades".into(),
            source: "steam".into(),
            kind: "free".into(),
            end_date: Some("2026-10-24 23:59:59".into()),
            ..Default::default()
        });
        assert_eq!(permanent.title, "Hades");
        assert_eq!(permanent.detail, "ends 2026-10-24 23:59:59");
    }
}
