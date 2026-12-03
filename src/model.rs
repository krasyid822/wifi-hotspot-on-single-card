use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Band {
    Band24GHz,
    Band5GHz,
}

impl Band {
    pub fn default_channels(self) -> &'static [u32] {
        match self {
            Band::Band24GHz => &[1, 6, 11],
            Band::Band5GHz => &[36, 40, 44, 48, 149, 153, 157, 161],
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Band::Band24GHz => Band::Band5GHz,
            Band::Band5GHz => Band::Band24GHz,
        }
    }
}

impl fmt::Display for Band {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Band::Band24GHz => write!(f, "2.4 GHz"),
            Band::Band5GHz => write!(f, "5 GHz"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SecurityMode {
    Wpa2Psk,
    Wpa3Sae,
}

impl SecurityMode {
    pub fn toggle(self) -> Self {
        match self {
            SecurityMode::Wpa2Psk => SecurityMode::Wpa3Sae,
            SecurityMode::Wpa3Sae => SecurityMode::Wpa2Psk,
        }
    }
}

impl fmt::Display for SecurityMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SecurityMode::Wpa2Psk => write!(f, "WPA2-PSK"),
            SecurityMode::Wpa3Sae => write!(f, "WPA3-SAE"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConcurrencyCapability {
    DualChannel { max_channels: u32 },
    SameChannelOnly,
    Unsupported,
}

impl ConcurrencyCapability {
    pub fn badge(&self) -> String {
        match self {
            ConcurrencyCapability::DualChannel { max_channels } => {
                format!("Dual-Band Concurrent (#channels <= {})", max_channels)
            }
            ConcurrencyCapability::SameChannelOnly => {
                "Same-Channel Only (#channels = 1)".to_string()
            }
            ConcurrencyCapability::Unsupported => "Unsupported (No managed+AP)".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaInfo {
    pub interface: String,
    pub phy: String,
    pub ssid: Option<String>,
    pub frequency_mhz: Option<u32>,
    pub channel: Option<u32>,
    pub band: Option<Band>,
    pub ip_addr: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotspotConfig {
    pub ssid: String,
    pub passphrase: String,
    pub security: SecurityMode,
    pub band: Band,
    pub channel: u32,
    pub ap_interface: String,
    pub subnet_cidr: String,
    pub dhcp_range_start: String,
    pub dhcp_range_end: String,
    #[serde(default)]
    pub suspended_macs: Vec<String>,
}

impl Default for HotspotConfig {
    fn default() -> Self {
        Self {
            ssid: "CachyOS-Hotspot".to_string(),
            passphrase: "changeme123".to_string(),
            security: SecurityMode::Wpa2Psk,
            band: Band::Band24GHz,
            channel: 6,
            ap_interface: "ap0".to_string(),
            subnet_cidr: "192.168.49.1/24".to_string(),
            dhcp_range_start: "192.168.49.10".to_string(),
            dhcp_range_end: "192.168.49.100".to_string(),
            suspended_macs: Vec::new(),
        }
    }
}

impl HotspotConfig {
    pub fn config_path() -> std::path::PathBuf {
        if let Ok(sudo_user) = std::env::var("SUDO_USER") {
            if !sudo_user.is_empty() && sudo_user != "root" {
                return std::path::PathBuf::from(format!(
                    "/home/{}/.config/wifi-hotspot-tui/config.toml",
                    sudo_user
                ));
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return std::path::PathBuf::from(home)
                    .join(".config/wifi-hotspot-tui/config.toml");
            }
        }
        std::path::PathBuf::from("/tmp/wifi-hotspot-tui-config.toml")
    }

    pub fn load_or_default() -> Self {
        let path = Self::config_path();
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self)?;
        std::fs::write(&path, content)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConnectedClient {
    pub mac: String,
    pub ip: Option<String>,
    pub hostname: Option<String>,
    pub signal_dbm: Option<i32>,
    pub rx_bytes: Option<u64>,
    pub tx_bytes: Option<u64>,
    pub ping_ms: Option<f64>,
    pub upload_bps: Option<f64>,
    pub download_bps: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplashMode {
    Startup,
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotspotStatus {
    Stopped,
    Starting,
    Running,
    Stopping,
    Error(String),
}

impl fmt::Display for HotspotStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HotspotStatus::Stopped => write!(f, "Stopped"),
            HotspotStatus::Starting => write!(f, "Starting..."),
            HotspotStatus::Running => write!(f, "Running"),
            HotspotStatus::Stopping => write!(f, "Stopping..."),
            HotspotStatus::Error(e) => write!(f, "Error: {}", e),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPane {
    Config,
    Clients,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalSubmission {
    pub client_ip: String,
    pub answer_why: String,
    pub answer_pw_source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuspendResponse {
    pub id: u64,
    pub mac: String,
    pub ip: String,
    pub hostname: Option<String>,
    pub answer_why: String,
    pub answer_pw_source: String,
}
