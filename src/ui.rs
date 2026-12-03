use crate::app::App;
use crate::model::{ConcurrencyCapability, HotspotStatus};
use ratatui::{
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, List, ListItem, Paragraph, Row, Table},
    Frame,
};

pub fn draw(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(12),
            Constraint::Length(9),
            Constraint::Length(2),
        ])
        .split(f.area());

    draw_header(f, app, chunks[0]);

    let mid_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(chunks[1]);

    draw_config_form(f, app, mid_chunks[0]);
    draw_clients_table(f, app, mid_chunks[1]);
    draw_logs(f, app, chunks[2]);
    draw_help_bar(f, chunks[3]);
}

fn draw_header(f: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    let cap_color = match app.capability {
        ConcurrencyCapability::DualChannel { .. } => Color::Green,
        ConcurrencyCapability::SameChannelOnly => Color::Yellow,
        ConcurrencyCapability::Unsupported => Color::Red,
    };

    let sta_line = if let Some(ref sta) = app.sta_info {
        format!(
            "STA: {} | SSID: {} | Band: {} | Ch: {}",
            sta.interface,
            sta.ssid.as_deref().unwrap_or("<disconnected>"),
            sta.band
                .map(|b| b.to_string())
                .unwrap_or_else(|| "-".to_string()),
            sta.channel
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".to_string()),
        )
    } else {
        "STA: No active managed Wi-Fi interface detected".to_string()
    };

    let mut title_spans = vec![Span::styled(
        " Single-Card Wi-Fi Hotspot TUI ",
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    )];
    if app.dry_run {
        title_spans.push(Span::styled(
            " [DRY-RUN] ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
    }

    let lines = vec![
        Line::from(vec![
            Span::raw(sta_line),
            Span::raw("   "),
            Span::styled(
                format!("[{}]", app.capability.badge()),
                Style::default().fg(cap_color).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("Status: "),
            Span::styled(
                app.status.to_string(),
                Style::default()
                    .fg(match app.status {
                        HotspotStatus::Running => Color::Green,
                        HotspotStatus::Error(_) => Color::Red,
                        HotspotStatus::Stopped => Color::Gray,
                        _ => Color::Yellow,
                    })
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
    ];

    let header = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(Line::from(title_spans)),
    );
    f.render_widget(header, area);
}

fn draw_config_form(f: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    let masked_pass = if app.mask_password {
        "*".repeat(app.config.passphrase.len())
    } else {
        app.config.passphrase.clone()
    };

    let fields = [
        ("SSID", app.config.ssid.clone()),
        ("Passphrase", masked_pass),
        ("Security", app.config.security.to_string()),
        ("Band", app.config.band.to_string()),
        ("Channel", app.config.channel.to_string()),
    ];

    let items: Vec<ListItem> = fields
        .iter()
        .enumerate()
        .map(|(idx, (label, val))| {
            let is_focused = idx == app.focused_field;
            let prefix = if is_focused { "> " } else { "  " };
            let style = if is_focused {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(Span::styled(
                format!("{}{:<12}: {}", prefix, label, val),
                style,
            )))
        })
        .collect();

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Hotspot Configuration "),
    );
    f.render_widget(list, area);
}

fn draw_clients_table(f: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    let header_cells = ["MAC", "IP", "Hostname", "Signal"]
        .iter()
        .map(|h| Cell::from(*h).style(Style::default().add_modifier(Modifier::BOLD)));
    let header = Row::new(header_cells).height(1);

    let rows = app.clients.iter().map(|c| {
        Row::new(vec![
            Cell::from(c.mac.clone()),
            Cell::from(c.ip.clone().unwrap_or_else(|| "-".to_string())),
            Cell::from(c.hostname.clone().unwrap_or_else(|| "-".to_string())),
            Cell::from(
                c.signal_dbm
                    .map(|s| format!("{} dBm", s))
                    .unwrap_or_else(|| "-".to_string()),
            ),
        ])
    });

    let table = Table::new(
        rows,
        [
            Constraint::Length(18),
            Constraint::Length(15),
            Constraint::Min(10),
            Constraint::Length(9),
        ],
    )
    .header(header)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(format!(" Connected Clients ({}) ", app.clients.len())),
    );
    f.render_widget(table, area);
}

fn draw_logs(f: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    let visible_height = area.height.saturating_sub(2) as usize;
    let start = app.logs.len().saturating_sub(visible_height);
    let items: Vec<ListItem> = app.logs[start..]
        .iter()
        .map(|l| ListItem::new(Line::from(l.as_str())))
        .collect();

    let logs = List::new(items).block(Block::default().borders(Borders::ALL).title(" Logs "));
    f.render_widget(logs, area);
}

fn draw_help_bar(f: &mut Frame, area: ratatui::layout::Rect) {
    let help = Paragraph::new(
        " Tab/Up/Down: Navigate | Left/Right/Space: Cycle Option | Ctrl+P: Show/Hide Pass | Enter/F5: Start/Stop | q/Ctrl+C: Quit",
    )
    .style(Style::default().fg(Color::DarkGray));
    f.render_widget(help, area);
}
