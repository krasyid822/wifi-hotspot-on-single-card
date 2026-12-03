use crate::model::{
    ConcurrencyCapability, ConnectedClient, FocusPane, HotspotConfig, HotspotStatus,
    PortalSubmission, SplashMode, StaInfo, SuspendResponse,
};
use crate::parsers::{parse_proc_pid_rss_kb, parse_proc_pid_stat_ticks};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub const FIELD_COUNT: usize = 5;
pub const POPUP_OVERFLOW_THRESHOLD: usize = 3;

pub struct App {
    pub sta_info: Option<StaInfo>,
    pub capability: ConcurrencyCapability,
    pub config: HotspotConfig,
    pub status: HotspotStatus,
    pub clients: Vec<ConnectedClient>,
    pub logs: Vec<String>,
    pub focused_field: usize,
    pub focus_pane: FocusPane,
    pub selected_client: usize,
    pub suspended_macs: HashSet<String>,
    pub suspended_ips: HashSet<String>,
    pub resolved_hostnames: HashMap<String, String>,
    pub responses: Vec<SuspendResponse>,
    pub next_response_id: u64,
    pub show_responses_window: bool,
    pub selected_response: usize,
    pub mask_password: bool,
    pub dry_run: bool,
    pub should_quit: bool,
    pub client_col_offset: usize,
    pub prev_traffic: HashMap<String, (u64, u64, Instant)>,
    pub client_pings: HashMap<String, Option<f64>>,
    pub bandwidth_inputs: HashMap<String, String>,
    pub bandwidth_limits_kbps: HashMap<String, u32>,
    pub warning_message: Option<(String, Instant)>,
    pub splash: Option<(SplashMode, Instant)>,
    pub cpu_usage_pct: f32,
    pub mem_rss_mb: f32,
    pub prev_proc_cpu: Option<(u64, Instant)>,
}

impl App {
    pub fn new(
        sta_info: Option<StaInfo>,
        capability: ConcurrencyCapability,
        dry_run: bool,
    ) -> Self {
        let mut config = HotspotConfig::load_or_default();
        if capability == ConcurrencyCapability::SameChannelOnly {
            if let Some(ref sta) = sta_info {
                if let Some(ch) = sta.channel {
                    config.channel = ch;
                }
                if let Some(band) = sta.band {
                    config.band = band;
                }
            }
        }
        let suspended_macs = config.suspended_macs.iter().cloned().collect();
        Self {
            sta_info,
            capability,
            config,
            status: HotspotStatus::Stopped,
            clients: Vec::new(),
            logs: vec!["Ready. Press Enter or F5 to start hotspot.".to_string()],
            focused_field: 0,
            focus_pane: FocusPane::Config,
            selected_client: 0,
            suspended_macs,
            suspended_ips: HashSet::new(),
            resolved_hostnames: HashMap::new(),
            responses: Vec::new(),
            next_response_id: 1,
            show_responses_window: false,
            selected_response: 0,
            mask_password: true,
            dry_run,
            should_quit: false,
            client_col_offset: 0,
            prev_traffic: HashMap::new(),
            client_pings: HashMap::new(),
            bandwidth_inputs: HashMap::new(),
            bandwidth_limits_kbps: HashMap::new(),
            warning_message: None,
            splash: Some((SplashMode::Startup, Instant::now())),
            cpu_usage_pct: 0.0,
            mem_rss_mb: 0.0,
            prev_proc_cpu: None,
        }
    }

    pub fn push_log(&mut self, msg: String) {
        self.logs.push(msg);
        if self.logs.len() > 200 {
            let overflow = self.logs.len() - 200;
            self.logs.drain(0..overflow);
        }
    }

    pub fn next_field(&mut self) {
        self.focused_field = (self.focused_field + 1) % FIELD_COUNT;
    }

    pub fn prev_field(&mut self) {
        self.focused_field = (self.focused_field + FIELD_COUNT - 1) % FIELD_COUNT;
    }

    pub fn is_text_field(&self) -> bool {
        self.focused_field == 0 || self.focused_field == 1
    }

    pub fn handle_char(&mut self, c: char) {
        if self.status == HotspotStatus::Running {
            return;
        }
        match self.focused_field {
            0 => self.config.ssid.push(c),
            1 => self.config.passphrase.push(c),
            _ => {}
        }
    }

    pub fn handle_backspace(&mut self) {
        if self.status == HotspotStatus::Running {
            return;
        }
        match self.focused_field {
            0 => {
                self.config.ssid.pop();
            }
            1 => {
                self.config.passphrase.pop();
            }
            _ => {}
        }
    }

    pub fn cycle_option(&mut self, forward: bool) {
        if self.status == HotspotStatus::Running {
            return;
        }
        match self.focused_field {
            2 => {
                self.config.security = self.config.security.toggle();
            }
            3 => {
                if self.capability == ConcurrencyCapability::SameChannelOnly {
                    self.push_log(
                        "[WARN] Band locked to STA band (Same-Channel Only hardware).".to_string(),
                    );
                    return;
                }
                self.config.band = self.config.band.toggle();
                self.config.channel = self.config.band.default_channels()[0];
            }
            4 => {
                if self.capability == ConcurrencyCapability::SameChannelOnly {
                    self.push_log(
                        "[WARN] Channel locked to STA channel (Same-Channel Only hardware)."
                            .to_string(),
                    );
                    return;
                }
                let channels = self.config.band.default_channels();
                let pos = channels
                    .iter()
                    .position(|&ch| ch == self.config.channel)
                    .unwrap_or(0);
                let next = if forward {
                    (pos + 1) % channels.len()
                } else {
                    (pos + channels.len() - 1) % channels.len()
                };
                self.config.channel = channels[next];
            }
            _ => {}
        }
    }

    pub fn toggle_focus_pane(&mut self) {
        self.focus_pane = match self.focus_pane {
            FocusPane::Config => FocusPane::Clients,
            FocusPane::Clients => FocusPane::Config,
        };
    }

    pub fn next_client(&mut self) {
        if !self.clients.is_empty() {
            self.selected_client = (self.selected_client + 1) % self.clients.len();
        }
    }

    pub fn prev_client(&mut self) {
        if !self.clients.is_empty() {
            self.selected_client =
                (self.selected_client + self.clients.len() - 1) % self.clients.len();
        }
    }

    pub fn clamp_selected_client(&mut self) {
        if self.clients.is_empty() {
            self.selected_client = 0;
        } else if self.selected_client >= self.clients.len() {
            self.selected_client = self.clients.len() - 1;
        }
    }

    pub fn selected_client_ref(&self) -> Option<&ConnectedClient> {
        self.clients.get(self.selected_client)
    }

    pub fn is_suspended(&self, mac: &str) -> bool {
        self.suspended_macs.contains(mac)
    }

    pub fn push_portal_submission(&mut self, sub: PortalSubmission) {
        let matched = self
            .clients
            .iter()
            .find(|c| c.ip.as_deref() == Some(sub.client_ip.as_str()));
        let mac = matched
            .map(|c| c.mac.clone())
            .unwrap_or_else(|| sub.client_ip.clone());
        let hostname = matched.and_then(|c| c.hostname.clone());

        let id = self.next_response_id;
        self.next_response_id += 1;

        self.responses.push(SuspendResponse {
            id,
            mac,
            ip: sub.client_ip,
            hostname,
            answer_why: sub.answer_why,
            answer_pw_source: sub.answer_pw_source,
        });

        if self.responses.len() >= POPUP_OVERFLOW_THRESHOLD {
            self.show_responses_window = true;
        }
    }

    pub fn dismiss_responses_for_mac(&mut self, mac: &str) {
        self.responses.retain(|r| r.mac != mac);
        if self.responses.is_empty() {
            self.show_responses_window = false;
            self.selected_response = 0;
        } else if self.selected_response >= self.responses.len() {
            self.selected_response = self.responses.len() - 1;
        }
    }

    pub fn dismiss_selected_response(&mut self) {
        if self.selected_response < self.responses.len() {
            self.responses.remove(self.selected_response);
        }
        if self.responses.is_empty() {
            self.show_responses_window = false;
            self.selected_response = 0;
        } else if self.selected_response >= self.responses.len() {
            self.selected_response = self.responses.len() - 1;
        }
    }

    pub fn dismiss_all_responses(&mut self) {
        self.responses.clear();
        self.selected_response = 0;
        self.show_responses_window = false;
    }

    pub fn next_response(&mut self) {
        if !self.responses.is_empty() {
            self.selected_response = (self.selected_response + 1) % self.responses.len();
        }
    }

    pub fn prev_response(&mut self) {
        if !self.responses.is_empty() {
            self.selected_response =
                (self.selected_response + self.responses.len() - 1) % self.responses.len();
        }
    }

    pub fn sync_suspended_to_config(&mut self) {
        let mut macs: Vec<String> = self.suspended_macs.iter().cloned().collect();
        macs.sort();
        self.config.suspended_macs = macs;
    }

    pub fn clear_hotspot_session(&mut self) {
        self.clients.clear();
        self.selected_client = 0;
        self.suspended_ips.clear();
        self.resolved_hostnames.clear();
        self.responses.clear();
        self.selected_response = 0;
        self.show_responses_window = false;
        self.prev_traffic.clear();
        self.client_pings.clear();
        self.bandwidth_inputs.clear();
        self.bandwidth_limits_kbps.clear();
    }

    pub fn scroll_clients_left(&mut self) {
        self.client_col_offset = self.client_col_offset.saturating_sub(1);
    }

    pub fn scroll_clients_right(&mut self) {
        if self.client_col_offset < 6 {
            self.client_col_offset += 1;
        }
    }

    pub fn show_warning(&mut self, msg: String) {
        self.warning_message = Some((msg, Instant::now()));
    }

    pub fn clear_expired_warning(&mut self) {
        if let Some((_, since)) = self.warning_message {
            if since.elapsed() >= Duration::from_secs(3) {
                self.warning_message = None;
            }
        }
    }

    pub fn start_shutdown_splash(&mut self) {
        if !matches!(self.splash, Some((SplashMode::Shutdown, _))) {
            self.splash = Some((SplashMode::Shutdown, Instant::now()));
        }
    }

    pub fn tick_splash(&mut self) {
        if let Some((mode, since)) = self.splash {
            match mode {
                SplashMode::Startup => {
                    if since.elapsed() >= Duration::from_millis(1800) {
                        self.splash = None;
                    }
                }
                SplashMode::Shutdown => {
                    if since.elapsed() >= Duration::from_millis(1500) {
                        self.should_quit = true;
                    }
                }
            }
        }
    }

    pub fn update_system_stats(&mut self) {
        let now = Instant::now();
        if let Ok(stat) = std::fs::read_to_string("/proc/self/stat") {
            if let Some(ticks) = parse_proc_pid_stat_ticks(&stat) {
                if let Some((prev_ticks, prev_t)) = self.prev_proc_cpu {
                    let secs = now.duration_since(prev_t).as_secs_f32();
                    if secs > 0.05 {
                        let delta_ticks = ticks.saturating_sub(prev_ticks) as f32;
                        self.cpu_usage_pct = delta_ticks / secs;
                    }
                }
                self.prev_proc_cpu = Some((ticks, now));
            }
        }
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            if let Some(rss_kb) = parse_proc_pid_rss_kb(&status) {
                self.mem_rss_mb = rss_kb as f32 / 1024.0;
            }
        }
    }

    pub fn update_client_traffic(&mut self) {
        let now = Instant::now();
        for c in &mut self.clients {
            if let Some(ping) = self.client_pings.get(&c.mac) {
                c.ping_ms = *ping;
            }
            if let (Some(rx), Some(tx)) = (c.rx_bytes, c.tx_bytes) {
                if let Some((prev_rx, prev_tx, prev_t)) = self.prev_traffic.get(&c.mac) {
                    let secs = now.duration_since(*prev_t).as_secs_f64();
                    if secs > 0.05 {
                        c.upload_bps = Some(rx.saturating_sub(*prev_rx) as f64 / secs);
                        c.download_bps = Some(tx.saturating_sub(*prev_tx) as f64 / secs);
                    }
                }
                self.prev_traffic.insert(c.mac.clone(), (rx, tx, now));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_app_with_clients() -> App {
        let mut app = App::new(None, ConcurrencyCapability::Unsupported, true);
        app.clients = vec![
            ConnectedClient {
                mac: "11:22:33:44:55:66".to_string(),
                ip: Some("192.168.49.10".to_string()),
                hostname: Some("HP-Budi".to_string()),
                signal_dbm: Some(-55),
                rx_bytes: None,
                tx_bytes: None,
                ping_ms: None,
                upload_bps: None,
                download_bps: None,
            },
            ConnectedClient {
                mac: "aa:bb:cc:dd:ee:ff".to_string(),
                ip: Some("192.168.49.11".to_string()),
                hostname: Some("Laptop-Ani".to_string()),
                signal_dbm: Some(-70),
                rx_bytes: None,
                tx_bytes: None,
                ping_ms: None,
                upload_bps: None,
                download_bps: None,
            },
        ];
        app
    }

    #[test]
    fn test_push_portal_submission_overflow_opens_window() {
        let mut app = sample_app_with_clients();
        for i in 0..2 {
            app.push_portal_submission(PortalSubmission {
                client_ip: "192.168.49.10".to_string(),
                answer_why: format!("why {}", i),
                answer_pw_source: "friend".to_string(),
            });
        }
        assert!(!app.show_responses_window);
        app.push_portal_submission(PortalSubmission {
            client_ip: "192.168.49.11".to_string(),
            answer_why: "why 3".to_string(),
            answer_pw_source: "guessed".to_string(),
        });
        assert!(app.show_responses_window);
        assert_eq!(app.responses.len(), 3);
    }

    #[test]
    fn test_dismiss_responses_for_mac() {
        let mut app = sample_app_with_clients();
        app.push_portal_submission(PortalSubmission {
            client_ip: "192.168.49.10".to_string(),
            answer_why: "test".to_string(),
            answer_pw_source: "test".to_string(),
        });
        assert_eq!(app.responses.len(), 1);
        app.dismiss_responses_for_mac("11:22:33:44:55:66");
        assert!(app.responses.is_empty());
        assert!(!app.show_responses_window);
    }

    #[test]
    fn test_clear_hotspot_session_preserves_suspended_macs() {
        let mut app = sample_app_with_clients();
        app.suspended_macs.insert("11:22:33:44:55:66".to_string());
        app.sync_suspended_to_config();
        assert_eq!(app.config.suspended_macs, vec!["11:22:33:44:55:66".to_string()]);

        app.clear_hotspot_session();
        assert!(app.suspended_macs.contains("11:22:33:44:55:66"));
    }
}
