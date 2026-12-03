mod app;
mod backend;
mod hotspot;
mod model;
mod parsers;
mod portal;
mod ui;

use anyhow::Result;
use app::App;
use backend::{DryRunBackend, RealSystemBackend, SystemBackend};
use clap::Parser;
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use hotspot::HotspotManager;
use model::{ConcurrencyCapability, FocusPane, HotspotStatus, PortalSubmission};
use parsers::{
    mac_fallback_label, parse_avahi_resolve, parse_dnsmasq_leases, parse_ip_neigh, parse_iw_dev,
    parse_iw_list_concurrency, parse_ping_ms, parse_station_dump,
};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::io;
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Parser, Debug)]
#[command(
    name = "wifi-hotspot-tui",
    about = "Concurrent Wi-Fi STA + AP (Hotspot) TUI for single-card adapters on CachyOS/Arch Linux"
)]
struct Cli {
    /// Simulate hardware detection and log commands without modifying network state
    #[arg(long)]
    dry_run: bool,
}

const REQUIRED_BINS: &[&str] = &["iw", "hostapd", "dnsmasq", "nft", "ip", "nmcli", "sysctl"];

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let (log_tx, mut log_rx) = mpsc::unbounded_channel::<String>();
    let (portal_tx, mut portal_rx) = mpsc::unbounded_channel::<PortalSubmission>();

    let backend: Box<dyn SystemBackend> = if cli.dry_run {
        Box::new(DryRunBackend {
            log_tx: log_tx.clone(),
        })
    } else {
        Box::new(RealSystemBackend)
    };

    if !cli.dry_run {
        if !backend.is_root() {
            eprintln!("Error: wifi-hotspot-tui requires root privileges (use `sudo wifi-hotspot-tui` or `--dry-run`).");
            std::process::exit(1);
        }
        let missing: Vec<&str> = REQUIRED_BINS
            .iter()
            .copied()
            .filter(|b| !backend.check_binary(b))
            .collect();
        if !missing.is_empty() {
            eprintln!("Error: Missing required system binaries: {}", missing.join(", "));
            eprintln!("Install them on CachyOS/Arch with: sudo pacman -S iw hostapd dnsmasq nftables iproute2 networkmanager procps-ng");
            std::process::exit(1);
        }
    }

    let iw_dev_out = backend.run_cmd("iw", &["dev"]).unwrap_or_default();
    let sta_list = parse_iw_dev(&iw_dev_out);
    let sta_info = sta_list
        .iter()
        .find(|s| s.ssid.is_some())
        .cloned()
        .or_else(|| sta_list.into_iter().next());

    let capability = if let Some(ref sta) = sta_info {
        let iw_list_out = backend.run_cmd("iw", &["list"]).unwrap_or_default();
        parse_iw_list_concurrency(&iw_list_out, &sta.phy)
    } else {
        ConcurrencyCapability::Unsupported
    };

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let term_backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(term_backend)?;

    let mut app = App::new(sta_info, capability, cli.dry_run);
    let mut manager = HotspotManager::new();

    let res = run_event_loop(
        &mut terminal,
        &mut app,
        &mut manager,
        backend.as_ref(),
        &log_tx,
        &mut log_rx,
        &portal_tx,
        &mut portal_rx,
    )
    .await;

    app.sync_suspended_to_config();
    let _ = app.config.save();

    if manager.is_active {
        let _ = manager.stop(backend.as_ref(), &log_tx).await;
    }

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    if let Err(e) = res {
        eprintln!("Application error: {}", e);
    }

    Ok(())
}

async fn run_event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    manager: &mut HotspotManager,
    backend: &dyn SystemBackend,
    log_tx: &mpsc::UnboundedSender<String>,
    log_rx: &mut mpsc::UnboundedReceiver<String>,
    portal_tx: &mpsc::UnboundedSender<PortalSubmission>,
    portal_rx: &mut mpsc::UnboundedReceiver<PortalSubmission>,
) -> Result<()> {
    let mut poll_interval = tokio::time::interval(Duration::from_secs(3));
    let (ping_tx, mut ping_rx) = mpsc::unbounded_channel::<(String, Option<f64>)>();
    app.update_system_stats();

    loop {
        while let Ok(msg) = log_rx.try_recv() {
            app.push_log(msg);
        }
        while let Ok((mac, ping_ms)) = ping_rx.try_recv() {
            app.client_pings.insert(mac.clone(), ping_ms);
            if let Some(c) = app.clients.iter_mut().find(|c| c.mac == mac) {
                c.ping_ms = ping_ms;
            }
        }
        while let Ok(sub) = portal_rx.try_recv() {
            app.push_log(format!(
                "[PORTAL] Jawaban dari {}: {} | {}",
                sub.client_ip, sub.answer_why, sub.answer_pw_source
            ));
            app.push_portal_submission(sub);
        }

        app.tick_splash();
        app.clear_expired_warning();

        terminal.draw(|f| ui::draw(f, app))?;

        if app.should_quit {
            break;
        }

        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                app.start_shutdown_splash();
            }
            _ = poll_interval.tick() => {
                app.update_system_stats();
                if app.status == HotspotStatus::Running && !backend.is_dry_run() {
                    if let Some(ref ap) = manager.active_ap_iface {
                        if let Ok(dump) = backend.run_cmd("iw", &["dev", ap, "station", "dump"]) {
                            let mut clients = parse_station_dump(&dump);
                            if let Ok(leases_str) = std::fs::read_to_string(manager.lease_file_path()) {
                                let lease_map = parse_dnsmasq_leases(&leases_str);
                                for c in &mut clients {
                                    if let Some((ip, host)) = lease_map.get(&c.mac) {
                                        c.ip = Some(ip.clone());
                                        if host != "*" {
                                            c.hostname = Some(host.clone());
                                        }
                                    }
                                }
                            }
                            if clients.iter().any(|c| c.ip.is_none()) {
                                if let Ok(neigh_out) = backend.run_cmd("ip", &["neigh", "show", "dev", ap]) {
                                    let neigh_map = parse_ip_neigh(&neigh_out);
                                    for c in &mut clients {
                                        if c.ip.is_none() {
                                            if let Some(ip) = neigh_map.get(&c.mac) {
                                                c.ip = Some(ip.clone());
                                            }
                                        }
                                    }
                                }
                            }
                            app.clients = clients;
                            for c in &mut app.clients {
                                if c.hostname.is_none() {
                                    if let Some(cached) = app.resolved_hostnames.get(&c.mac) {
                                        c.hostname = Some(cached.clone());
                                    } else if let Some(ref ip) = c.ip {
                                        if backend.check_binary("avahi-resolve") {
                                            if let Ok(out) = backend.run_cmd("avahi-resolve", &["-a", ip]) {
                                                if let Some(name) = parse_avahi_resolve(&out) {
                                                    app.resolved_hostnames.insert(c.mac.clone(), name.clone());
                                                    c.hostname = Some(name);
                                                }
                                            }
                                        }
                                    }
                                    if c.hostname.is_none() {
                                        c.hostname = mac_fallback_label(&c.mac);
                                    }
                                }
                            }
                            app.clamp_selected_client();
                            app.update_client_traffic();
                            for c in &app.clients {
                                if let Some(ref ip) = c.ip {
                                    let mac = c.mac.clone();
                                    let ip_clone = ip.clone();
                                    let ap_clone = ap.clone();
                                    let ptx = ping_tx.clone();
                                    tokio::spawn(async move {
                                        let res = tokio::process::Command::new("ping")
                                            .env("LC_ALL", "C")
                                            .args(["-I", &ap_clone, "-c", "1", "-W", "2", &ip_clone])
                                            .output()
                                            .await;
                                        let ms = res
                                            .ok()
                                            .filter(|o| o.status.success())
                                            .and_then(|o| parse_ping_ms(&String::from_utf8_lossy(&o.stdout)));
                                        let _ = ptx.send((mac, ms));
                                    });
                                }
                            }
                            let pending_ips: Vec<String> = app
                                .clients
                                .iter()
                                .filter(|c| app.suspended_macs.contains(&c.mac))
                                .filter_map(|c| c.ip.clone())
                                .filter(|ip| !app.suspended_ips.contains(ip))
                                .collect();
                            for ip in pending_ips {
                                if manager.suspend_ip(backend, &ip).is_ok() {
                                    app.suspended_ips.insert(ip);
                                }
                            }
                        }
                    }
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(50)) => {
                while event::poll(Duration::from_millis(0))? {
                    if let Event::Key(key) = event::read()? {
                        if key.kind != KeyEventKind::Press {
                            continue;
                        }
                        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                            if app.splash.is_some() {
                                app.should_quit = true;
                            } else {
                                app.start_shutdown_splash();
                            }
                            break;
                        }
                        if app.splash.is_some() {
                            continue;
                        }
                        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
                            app.mask_password = !app.mask_password;
                            continue;
                        }
                        if app.show_responses_window {
                            match key.code {
                                KeyCode::Up => app.prev_response(),
                                KeyCode::Down => app.next_response(),
                                KeyCode::Char('d') | KeyCode::Delete => app.dismiss_selected_response(),
                                KeyCode::Char('D') => app.dismiss_all_responses(),
                                KeyCode::Enter => {
                                    if let Some(resp) = app.responses.get(app.selected_response).cloned() {
                                        unsuspend_device(app, manager, backend, &resp.mac, Some(&resp.ip));
                                    }
                                }
                                KeyCode::Esc | KeyCode::Char('r') => app.show_responses_window = false,
                                KeyCode::Char('q') => {
                                    app.start_shutdown_splash();
                                    break;
                                }
                                _ => {}
                            }
                            continue;
                        }

                        match key.code {
                            KeyCode::Tab | KeyCode::BackTab => app.toggle_focus_pane(),
                            KeyCode::Char('r') if !app.is_text_field() || app.focus_pane == FocusPane::Clients => {
                                if !app.responses.is_empty() {
                                    app.show_responses_window = !app.show_responses_window;
                                }
                            }
                            KeyCode::F(5) => {
                                toggle_hotspot(app, manager, backend, log_tx, portal_tx).await;
                            }
                            _ if app.focus_pane == FocusPane::Clients => match key.code {
                                KeyCode::Up => app.prev_client(),
                                KeyCode::Down => app.next_client(),
                                KeyCode::Left => app.scroll_clients_left(),
                                KeyCode::Right => app.scroll_clients_right(),
                                KeyCode::Char(c) if c.is_ascii_digit() => {
                                    if let Some(client) = app.selected_client_ref().cloned() {
                                        let entry = app.bandwidth_inputs.entry(client.mac.clone()).or_default();
                                        if entry.len() < 6 {
                                            entry.push(c);
                                        }
                                        if let Ok(kbps) = entry.parse::<u32>() {
                                            if kbps > 0 {
                                                app.bandwidth_limits_kbps.insert(client.mac.clone(), kbps);
                                                if let Some(ref ip) = client.ip {
                                                    let _ = manager.set_bandwidth_limit(backend, ip, kbps);
                                                }
                                            }
                                        }
                                    }
                                }
                                KeyCode::Backspace => {
                                    if let Some(client) = app.selected_client_ref().cloned() {
                                        let mut removed = false;
                                        if let Some(entry) = app.bandwidth_inputs.get_mut(&client.mac) {
                                            entry.pop();
                                            if entry.is_empty() {
                                                removed = true;
                                            } else if let Ok(kbps) = entry.parse::<u32>() {
                                                if kbps > 0 {
                                                    app.bandwidth_limits_kbps.insert(client.mac.clone(), kbps);
                                                    if let Some(ref ip) = client.ip {
                                                        let _ = manager.set_bandwidth_limit(backend, ip, kbps);
                                                    }
                                                }
                                            }
                                        }
                                        if removed {
                                            app.bandwidth_inputs.remove(&client.mac);
                                            app.bandwidth_limits_kbps.remove(&client.mac);
                                            if let Some(ref ip) = client.ip {
                                                let _ = manager.clear_bandwidth_limit(backend, ip);
                                            }
                                        }
                                    }
                                }
                                KeyCode::Char('d') | KeyCode::Esc => {
                                    if let Some(c) = app.selected_client_ref().cloned() {
                                        app.dismiss_responses_for_mac(&c.mac);
                                    }
                                }
                                KeyCode::Enter => {
                                    if let Some(c) = app.selected_client_ref().cloned() {
                                        if app.is_suspended(&c.mac) {
                                            unsuspend_device(app, manager, backend, &c.mac, c.ip.as_deref());
                                        } else {
                                            suspend_device(app, manager, backend, &c.mac, c.ip.as_deref());
                                        }
                                    }
                                }
                                KeyCode::Char('q') => {
                                    app.start_shutdown_splash();
                                    break;
                                }
                                _ => {}
                            },
                            KeyCode::Down => app.next_field(),
                            KeyCode::Up => app.prev_field(),
                            KeyCode::Left => app.cycle_option(false),
                            KeyCode::Right => app.cycle_option(true),
                            KeyCode::Char(' ') if !app.is_text_field() => app.cycle_option(true),
                            KeyCode::Char('q') if app.is_text_field() => {
                                app.show_warning(
                                    "Fokus sedang di SSID/Passphrase! Pindah field (Up/Down/Tab) lalu tekan 'q' untuk keluar."
                                        .to_string(),
                                );
                                app.handle_char('q');
                            }
                            KeyCode::Char('q') if !app.is_text_field() => {
                                app.start_shutdown_splash();
                                break;
                            }
                            KeyCode::Backspace => app.handle_backspace(),
                            KeyCode::Char(c) => app.handle_char(c),
                            KeyCode::Enter => {
                                toggle_hotspot(app, manager, backend, log_tx, portal_tx).await;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

async fn toggle_hotspot(
    app: &mut App,
    manager: &mut HotspotManager,
    backend: &dyn SystemBackend,
    log_tx: &mpsc::UnboundedSender<String>,
    portal_tx: &mpsc::UnboundedSender<PortalSubmission>,
) {
    if app.status == HotspotStatus::Running {
        app.status = HotspotStatus::Stopping;
        let _ = manager.stop(backend, log_tx).await;
        app.clear_hotspot_session();
        app.status = HotspotStatus::Stopped;
    } else if let Some(sta) = app.sta_info.clone() {
        app.sync_suspended_to_config();
        let _ = app.config.save();
        app.status = HotspotStatus::Starting;
        match manager
            .start(backend, &sta, &app.config, app.capability, log_tx, portal_tx.clone())
            .await
        {
            Ok(()) => app.status = HotspotStatus::Running,
            Err(e) => app.status = HotspotStatus::Error(e.to_string()),
        }
    } else {
        app.push_log("[ERROR] No active STA interface found.".to_string());
    }
}

fn suspend_device(
    app: &mut App,
    manager: &HotspotManager,
    backend: &dyn SystemBackend,
    mac: &str,
    ip: Option<&str>,
) {
    app.suspended_macs.insert(mac.to_string());
    app.sync_suspended_to_config();
    let _ = app.config.save();
    if let Some(ip_str) = ip {
        match manager.suspend_ip(backend, ip_str) {
            Ok(()) => {
                app.suspended_ips.insert(ip_str.to_string());
                app.push_log(format!("[SUSPEND] {} ({}) suspended.", mac, ip_str));
            }
            Err(e) => {
                app.push_log(format!("[ERROR] Failed to suspend {}: {}", ip_str, e));
            }
        }
    } else {
        app.push_log(format!("[SUSPEND] {} marked suspended (waiting for IP).", mac));
    }
}

fn unsuspend_device(
    app: &mut App,
    manager: &HotspotManager,
    backend: &dyn SystemBackend,
    mac: &str,
    ip: Option<&str>,
) {
    app.suspended_macs.remove(mac);
    app.sync_suspended_to_config();
    let _ = app.config.save();
    if let Some(ip_str) = ip {
        let _ = manager.unsuspend_ip(backend, ip_str);
        app.suspended_ips.remove(ip_str);
    }
    app.dismiss_responses_for_mac(mac);
    app.push_log(format!("[UNSUSPEND] {} restored.", mac));
}
