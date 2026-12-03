use crate::app::App;
use crate::model::{ConcurrencyCapability, FocusPane, HotspotStatus, SplashMode};
use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, List, ListItem, Paragraph, Row, Table, Wrap},
    Frame,
};

pub fn draw(f: &mut Frame, app: &App) {
    if let Some((mode, _)) = app.splash {
        draw_splash(f, mode);
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(12),
            Constraint::Length(14),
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

    if app.show_responses_window {
        draw_responses_window(f, app);
    } else if !app.responses.is_empty() {
        draw_inline_response_popups(f, app, mid_chunks[1]);
    }

    if let Some((ref msg, _)) = app.warning_message {
        draw_warning_toast(f, msg);
    }
}

fn draw_splash(f: &mut Frame, mode: SplashMode) {
    let area = f.area();
    let w = 60.min(area.width.saturating_sub(2));
    let h = 11.min(area.height.saturating_sub(2));
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    let rect = Rect::new(x, y, w, h);

    let subtitle = match mode {
        SplashMode::Startup => "Memulai Single-Card Wi-Fi Hotspot TUI...",
        SplashMode::Shutdown => "Menutup aplikasi & membersihkan jaringan...",
    };

    let lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            "  ╦ ╦╦╔═╗╦  ╦ ╦╔═╗╔╦╗╔═╗╔═╗╔═╗╔╦╗",
            Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            "  ║║║║╠╣ ║  ╠═╣║ ║ ║ ╚═╗╠═╝║ ║ ║ ",
            Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            "  ╚╩╝╩╚  ╩  ╩ ╩╚═╝ ╩ ╚═╝╩  ╚═╝ ╩ ",
            Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            subtitle,
            Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        )),
    ];

    f.render_widget(Clear, area);
    let splash = Paragraph::new(lines)
        .alignment(Alignment::Center)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan)),
        );
    f.render_widget(splash, rect);
}

fn draw_warning_toast(f: &mut Frame, msg: &str) {
    let area = f.area();
    let w = (msg.len() as u16 + 6).min(area.width.saturating_sub(2)).max(24);
    let h = 3;
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.bottom().saturating_sub(5);
    let rect = Rect::new(x, y, w, h);
    f.render_widget(Clear, rect);
    let toast = Paragraph::new(Line::from(Span::styled(
        msg,
        Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
    )))
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Red))
            .title(" Peringatan "),
    );
    f.render_widget(toast, rect);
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
            Span::raw(format!(
                "  |  CPU: {:.1}%  |  RAM: {:.1} MB",
                app.cpu_usage_pct, app.mem_rss_mb
            )),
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

    let border_style = if app.focus_pane == FocusPane::Config {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default()
    };

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(border_style)
            .title(" Hotspot Configuration "),
    );
    f.render_widget(list, area);
}

fn draw_clients_table(f: &mut Frame, app: &App, area: ratatui::layout::Rect) {
    let all_headers = ["MAC", "IP", "Hostname", "Signal", "Ping", "Down", "Up"];
    let all_widths: [u16; 7] = [18, 15, 18, 14, 8, 11, 11];

    let offset = app.client_col_offset.min(6);
    let avail_w = area.width.saturating_sub(2);
    let mut used_w: u16 = 0;
    let mut end_col = offset;
    for i in offset..7 {
        let gap = if i > offset { 1 } else { 0 };
        if i == offset || used_w + gap + all_widths[i] <= avail_w {
            used_w += gap + all_widths[i];
            end_col = i + 1;
        } else {
            break;
        }
    }

    let visible_headers = &all_headers[offset..end_col];
    let visible_widths: Vec<Constraint> = all_widths[offset..end_col]
        .iter()
        .map(|&w| Constraint::Length(w))
        .collect();

    let header_cells = visible_headers
        .iter()
        .map(|h| Cell::from(*h).style(Style::default().add_modifier(Modifier::BOLD)));
    let header = Row::new(header_cells).height(1);

    let rows = app.clients.iter().enumerate().map(|(idx, c)| {
        let is_suspended = app.is_suspended(&c.mac);
        let is_selected = app.focus_pane == FocusPane::Clients && idx == app.selected_client;

        let mut row_style = if is_suspended {
            Style::default().fg(Color::DarkGray)
        } else {
            Style::default()
        };
        if is_selected {
            row_style = row_style.bg(Color::Rgb(40, 48, 64)).add_modifier(Modifier::BOLD);
        }

        let host_label = match (&c.hostname, is_suspended) {
            (Some(h), true) => format!("{} [SUSP]", h),
            (Some(h), false) => h.clone(),
            (None, true) => "- [SUSP]".to_string(),
            (None, false) => "-".to_string(),
        };

        let all_cells = vec![
            Cell::from(c.mac.clone()),
            Cell::from(c.ip.clone().unwrap_or_else(|| "-".to_string())),
            Cell::from(host_label),
            format_signal_cell(c.signal_dbm, is_suspended),
            format_ping_cell(c.ping_ms, is_suspended),
            format_rate_cell(c.download_bps, is_suspended),
            format_rate_cell(c.upload_bps, is_suspended),
        ];

        Row::new(
            all_cells
                .into_iter()
                .skip(offset)
                .take(end_col - offset)
                .collect::<Vec<_>>(),
        )
        .style(row_style)
    });

    let border_style = if app.focus_pane == FocusPane::Clients {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default()
    };

    let base_title = if app.responses.is_empty() {
        format!(" Connected Clients ({}) ", app.clients.len())
    } else {
        format!(
            " Connected Clients ({}) | {} Resp ",
            app.clients.len(),
            app.responses.len()
        )
    };
    let left_ind = if offset > 0 { "◄" } else { "" };
    let right_ind = if end_col < 7 { "►" } else { "" };
    let title = if !left_ind.is_empty() || !right_ind.is_empty() {
        format!("{}{}{} ", base_title, left_ind, right_ind)
    } else {
        base_title
    };

    let table = Table::new(rows, visible_widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(border_style)
                .title(title),
        );
    f.render_widget(table, area);

    for (idx, c) in app.clients.iter().enumerate() {
        if let Some(limit_str) = app.bandwidth_inputs.get(&c.mac) {
            if !limit_str.is_empty() {
                let row_y = area.y.saturating_add(2).saturating_add(idx as u16);
                if row_y < area.bottom().saturating_sub(1) {
                    let row_rect = Rect::new(
                        area.x.saturating_add(1),
                        row_y,
                        area.width.saturating_sub(2),
                        1,
                    );
                    let is_suspended = app.is_suspended(&c.mac);
                    let (badge, badge_style) = bandwidth_limit_badge(limit_str, is_suspended);
                    let side_len = (row_rect.width as usize).saturating_sub(badge.len()) / 2;
                    let left_blur = "░".repeat(side_len);
                    let right_blur = "░".repeat(
                        (row_rect.width as usize)
                            .saturating_sub(side_len)
                            .saturating_sub(badge.len()),
                    );
                    let line = Line::from(vec![
                        Span::styled(
                            left_blur,
                            Style::default().fg(Color::DarkGray).add_modifier(Modifier::DIM),
                        ),
                        Span::styled(badge, badge_style),
                        Span::styled(
                            right_blur,
                            Style::default().fg(Color::DarkGray).add_modifier(Modifier::DIM),
                        ),
                    ]);
                    f.render_widget(Clear, row_rect);
                    f.render_widget(Paragraph::new(line), row_rect);
                }
            }
        }
    }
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
        " Tab: Pane | Up/Down: Nav | Clients: ←/→ Cols, 0-9/Bksp Limit KBps, Enter Suspend, d Dismiss | r: Resp | F5: Start/Stop | q: Quit",
    )
    .style(Style::default().fg(Color::DarkGray));
    f.render_widget(help, area);
}

fn draw_inline_response_popups(f: &mut Frame, app: &App, clients_area: Rect) {
    let frame_area = f.area();
    for (idx, resp) in app.responses.iter().enumerate() {
        let row_idx = app
            .clients
            .iter()
            .position(|c| c.mac == resp.mac || c.ip.as_deref() == Some(resp.ip.as_str()))
            .unwrap_or(idx);

        let popup_w = clients_area.width.saturating_sub(2).clamp(24, 54);
        let popup_h: u16 = 6;

        let row_y = clients_area.y.saturating_add(2).saturating_add(row_idx as u16);
        let popup_y = row_y
            .saturating_sub(popup_h)
            .max(frame_area.y)
            .min(frame_area.bottom().saturating_sub(popup_h));
        let popup_x = clients_area
            .x
            .saturating_add(1)
            .min(frame_area.right().saturating_sub(popup_w));

        let popup_rect = Rect::new(popup_x, popup_y, popup_w, popup_h);
        let who = resp.hostname.as_deref().unwrap_or(&resp.ip);
        let text = vec![
            Line::from(Span::styled(
                format!("Alasan: {}", resp.answer_why),
                Style::default().fg(Color::White),
            )),
            Line::from(Span::styled(
                format!("Tau PW: {}", resp.answer_pw_source),
                Style::default().fg(Color::White),
            )),
            Line::from(Span::styled(
                "[d: Dismiss | Enter: Unsuspend]",
                Style::default().fg(Color::DarkGray),
            )),
        ];

        f.render_widget(Clear, popup_rect);
        let popup = Paragraph::new(text)
            .wrap(Wrap { trim: true })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Yellow))
                    .title(format!(" Jawaban: {} ", who)),
            );
        f.render_widget(popup, popup_rect);
    }
}

fn draw_responses_window(f: &mut Frame, app: &App) {
    let area = f.area();
    let w = (area.width * 80 / 100).max(40).min(area.width);
    let h = (area.height * 75 / 100).max(12).min(area.height);
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    let modal_rect = Rect::new(x, y, w, h);

    let items: Vec<ListItem> = app
        .responses
        .iter()
        .enumerate()
        .map(|(idx, resp)| {
            let who = resp.hostname.as_deref().unwrap_or(&resp.ip);
            let is_sel = idx == app.selected_response;
            let prefix = if is_sel { "> " } else { "  " };
            let style = if is_sel {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(vec![
                Line::from(Span::styled(
                    format!("{}{} ({} / {})", prefix, who, resp.ip, resp.mac),
                    style,
                )),
                Line::from(format!("   Ngapain: {}", resp.answer_why)),
                Line::from(format!("   Tau PW : {}", resp.answer_pw_source)),
            ])
        })
        .collect();

    f.render_widget(Clear, modal_rect);
    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Yellow))
            .title(format!(
                " Semua Jawaban ({}) [d: Dismiss | D: All | Enter: Unsuspend | Esc: Close] ",
                app.responses.len()
            )),
    );
    f.render_widget(list, modal_rect);
}

fn signal_bar_parts(dbm: i32) -> (&'static str, &'static str, Color) {
    if dbm >= -55 {
        ("▂▄▆█", "", Color::Green)
    } else if dbm >= -67 {
        ("▂▄▆", "█", Color::Green)
    } else if dbm >= -75 {
        ("▂▄", "▆█", Color::Yellow)
    } else if dbm >= -85 {
        ("▂", "▄▆█", Color::Red)
    } else {
        ("", "▂▄▆█", Color::DarkGray)
    }
}

fn format_signal_cell(signal_dbm: Option<i32>, is_suspended: bool) -> Cell<'static> {
    match signal_dbm {
        Some(dbm) => {
            let (active, inactive, color) = signal_bar_parts(dbm);
            let active_style = if is_suspended {
                Style::default().fg(Color::DarkGray).add_modifier(Modifier::DIM)
            } else {
                Style::default().fg(color)
            };
            let inactive_style = if is_suspended {
                Style::default().fg(Color::DarkGray).add_modifier(Modifier::DIM)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            Cell::from(Line::from(vec![
                Span::raw(format!("{} dBm ", dbm)),
                Span::styled(active, active_style),
                Span::styled(inactive, inactive_style),
            ]))
        }
        None => Cell::from("-"),
    }
}

pub fn format_rate_bps(bps: f64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bps < KB {
        format!("{:.0} B/s", bps)
    } else if bps < MB {
        format!("{:.1} KB/s", bps / KB)
    } else if bps < GB {
        format!("{:.1} MB/s", bps / MB)
    } else {
        format!("{:.2} GB/s", bps / GB)
    }
}

fn rate_style(bps: f64, is_suspended: bool) -> Style {
    if is_suspended {
        return Style::default().fg(Color::DarkGray);
    }
    const KB_128: f64 = 128.0 * 1024.0;
    const MB_1: f64 = 1024.0 * 1024.0;
    const MB_4: f64 = 4.0 * 1024.0 * 1024.0;

    if bps > MB_4 {
        Style::default()
            .fg(Color::Red)
            .add_modifier(Modifier::SLOW_BLINK)
    } else if bps > MB_1 {
        Style::default().fg(Color::Red)
    } else if bps > KB_128 {
        Style::default().fg(Color::Rgb(255, 165, 0))
    } else {
        Style::default()
    }
}

fn format_rate_cell(bps: Option<f64>, is_suspended: bool) -> Cell<'static> {
    match bps {
        Some(rate) => Cell::from(Span::styled(
            format_rate_bps(rate),
            rate_style(rate, is_suspended),
        )),
        None => Cell::from("-"),
    }
}

fn bandwidth_limit_badge(limit_str: &str, is_suspended: bool) -> (String, Style) {
    let base = Style::default()
        .bg(Color::Rgb(30, 35, 45))
        .add_modifier(Modifier::BOLD);
    if is_suspended {
        (
            format!(" [ Limit: {} KBps | SUSP ] ", limit_str),
            base.fg(Color::Red),
        )
    } else {
        (
            format!(" [ Limit: {} KBps ] ", limit_str),
            base.fg(Color::Yellow),
        )
    }
}

fn format_ping_cell(ping_ms: Option<f64>, is_suspended: bool) -> Cell<'static> {
    match ping_ms {
        Some(ms) => {
            let color = if is_suspended {
                Color::DarkGray
            } else if ms < 50.0 {
                Color::Green
            } else if ms < 120.0 {
                Color::Yellow
            } else {
                Color::Red
            };
            let label = if ms < 10.0 {
                format!("{:.1}ms", ms)
            } else {
                format!("{:.0}ms", ms)
            };
            Cell::from(Span::styled(label, Style::default().fg(color)))
        }
        None => Cell::from("-"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_signal_bar_parts_thresholds() {
        assert_eq!(signal_bar_parts(-50), ("▂▄▆█", "", Color::Green));
        assert_eq!(signal_bar_parts(-55), ("▂▄▆█", "", Color::Green));
        assert_eq!(signal_bar_parts(-60), ("▂▄▆", "█", Color::Green));
        assert_eq!(signal_bar_parts(-67), ("▂▄▆", "█", Color::Green));
        assert_eq!(signal_bar_parts(-70), ("▂▄", "▆█", Color::Yellow));
        assert_eq!(signal_bar_parts(-75), ("▂▄", "▆█", Color::Yellow));
        assert_eq!(signal_bar_parts(-80), ("▂", "▄▆█", Color::Red));
        assert_eq!(signal_bar_parts(-85), ("▂", "▄▆█", Color::Red));
        assert_eq!(signal_bar_parts(-90), ("", "▂▄▆█", Color::DarkGray));
    }

    #[test]
    fn test_format_rate_bps() {
        assert_eq!(format_rate_bps(512.0), "512 B/s");
        assert_eq!(format_rate_bps(2048.0), "2.0 KB/s");
        assert_eq!(format_rate_bps(5.0 * 1024.0 * 1024.0), "5.0 MB/s");
        assert_eq!(format_rate_bps(2.0 * 1024.0 * 1024.0 * 1024.0), "2.00 GB/s");
    }

    #[test]
    fn test_rate_style_thresholds() {
        const KB_128: f64 = 128.0 * 1024.0;
        const MB_1: f64 = 1024.0 * 1024.0;
        const MB_4: f64 = 4.0 * 1024.0 * 1024.0;

        assert_eq!(rate_style(0.0, false), Style::default());
        assert_eq!(rate_style(KB_128, false), Style::default());
        assert_eq!(
            rate_style(KB_128 + 1.0, false),
            Style::default().fg(Color::Rgb(255, 165, 0))
        );
        assert_eq!(
            rate_style(MB_1, false),
            Style::default().fg(Color::Rgb(255, 165, 0))
        );
        assert_eq!(
            rate_style(MB_1 + 1.0, false),
            Style::default().fg(Color::Red)
        );
        assert_eq!(rate_style(MB_4, false), Style::default().fg(Color::Red));
        assert_eq!(
            rate_style(MB_4 + 1.0, false),
            Style::default()
                .fg(Color::Red)
                .add_modifier(Modifier::SLOW_BLINK)
        );
        assert_eq!(
            rate_style(MB_4 + 1.0, true),
            Style::default().fg(Color::DarkGray)
        );
    }

    #[test]
    fn test_bandwidth_limit_badge() {
        let (text, style) = bandwidth_limit_badge("128", false);
        assert_eq!(text, " [ Limit: 128 KBps ] ");
        assert_eq!(style.fg, Some(Color::Yellow));

        let (text_susp, style_susp) = bandwidth_limit_badge("128", true);
        assert_eq!(text_susp, " [ Limit: 128 KBps | SUSP ] ");
        assert_eq!(style_susp.fg, Some(Color::Red));
    }
}
