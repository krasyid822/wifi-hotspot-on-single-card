mod app;
mod backend;
mod hotspot;
mod model;
mod parsers;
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
use model::{ConcurrencyCapability, HotspotStatus};
use parsers::{parse_dnsmasq_leases, parse_iw_dev, parse_iw_list_concurrency, parse_station_dump};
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
    )
    .await;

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
) -> Result<()> {
    let mut poll_interval = tokio::time::interval(Duration::from_secs(3));

    loop {
        while let Ok(msg) = log_rx.try_recv() {
            app.push_log(msg);
        }

        terminal.draw(|f| ui::draw(f, app))?;

        if app.should_quit {
            break;
        }

        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                app.should_quit = true;
            }
            _ = poll_interval.tick() => {
                if app.status == HotspotStatus::Running && !backend.is_dry_run() {
                    if let Some(ref ap) = manager.active_ap_iface {
                        if let Ok(dump) = backend.run_cmd("iw", &["dev", ap, "station", "dump"]) {
                            let mut clients = parse_station_dump(&dump);
                            if let Ok(leases_str) = std::fs::read_to_string(manager.lease_file_path()) {
                                let lease_map = parse_dnsmasq_leases(&leases_str);
                                for c in &mut clients {
                                    if let Some((ip, host)) = lease_map.get(&c.mac) {
                                        c.ip = Some(ip.clone());
                                        c.hostname = Some(host.clone());
                                    }
                                }
                            }
                            app.clients = clients;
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
                            app.should_quit = true;
                            break;
                        }
                        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
                            app.mask_password = !app.mask_password;
                            continue;
                        }
                        match key.code {
                            KeyCode::Tab | KeyCode::Down => app.next_field(),
                            KeyCode::BackTab | KeyCode::Up => app.prev_field(),
                            KeyCode::Left => app.cycle_option(false),
                            KeyCode::Right => app.cycle_option(true),
                            KeyCode::Char(' ') if !app.is_text_field() => app.cycle_option(true),
                            KeyCode::Char('q') if !app.is_text_field() => {
                                app.should_quit = true;
                                break;
                            }
                            KeyCode::Backspace => app.handle_backspace(),
                            KeyCode::Char(c) => app.handle_char(c),
                            KeyCode::Enter | KeyCode::F(5) => {
                                if app.status == HotspotStatus::Running {
                                    app.status = HotspotStatus::Stopping;
                                    let _ = manager.stop(backend, log_tx).await;
                                    app.clients.clear();
                                    app.status = HotspotStatus::Stopped;
                                } else if let Some(ref sta) = app.sta_info {
                                    let _ = app.config.save();
                                    app.status = HotspotStatus::Starting;
                                    match manager.start(backend, sta, &app.config, app.capability, log_tx).await {
                                        Ok(()) => app.status = HotspotStatus::Running,
                                        Err(e) => app.status = HotspotStatus::Error(e.to_string()),
                                    }
                                } else {
                                    app.push_log("[ERROR] No active STA interface found.".to_string());
                                }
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
