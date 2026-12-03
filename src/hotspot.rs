use crate::backend::SystemBackend;
use crate::model::{Band, ConcurrencyCapability, HotspotConfig, PortalSubmission, SecurityMode, StaInfo};
use crate::parsers::derive_ap_mac;
use crate::portal::{start_portal_server, PORTAL_PORT};
use anyhow::{anyhow, Result};
use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

pub struct HotspotManager {
    pub runtime_dir: PathBuf,
    pub active_ap_iface: Option<String>,
    pub active_sta_iface: Option<String>,
    pub ufw_rules_added: bool,
    hostapd_child: Option<Child>,
    dnsmasq_child: Option<Child>,
    portal_handle: Option<JoinHandle<()>>,
    pub is_active: bool,
}

impl HotspotManager {
    pub fn new() -> Self {
        let pid = std::process::id();
        Self {
            runtime_dir: PathBuf::from(format!("/tmp/wifi-hotspot-tui-{}", pid)),
            active_ap_iface: None,
            active_sta_iface: None,
            ufw_rules_added: false,
            hostapd_child: None,
            dnsmasq_child: None,
            portal_handle: None,
            is_active: false,
        }
    }

    pub fn lease_file_path(&self) -> PathBuf {
        self.runtime_dir.join("dnsmasq.leases")
    }

    pub fn build_hostapd_conf(cfg: &HotspotConfig) -> String {
        let (hw_mode, extra_band) = match cfg.band {
            Band::Band24GHz => ("g", "ieee80211n=1\n"),
            Band::Band5GHz => ("a", "ieee80211n=1\nieee80211ac=1\n"),
        };

        let security_block = match cfg.security {
            SecurityMode::Wpa2Psk => format!(
                "wpa=2\nwpa_passphrase={}\nwpa_key_mgmt=WPA-PSK\nrsn_pairwise=CCMP\n",
                cfg.passphrase
            ),
            SecurityMode::Wpa3Sae => format!(
                "wpa=2\nwpa_passphrase={}\nwpa_key_mgmt=SAE\nrsn_pairwise=CCMP\nieee80211w=2\n",
                cfg.passphrase
            ),
        };

        format!(
            "interface={iface}\ndriver=nl80211\nssid={ssid}\nhw_mode={hw_mode}\nchannel={channel}\nwmm_enabled=1\n{extra_band}{security_block}",
            iface = cfg.ap_interface,
            ssid = cfg.ssid,
            hw_mode = hw_mode,
            channel = cfg.channel,
            extra_band = extra_band,
            security_block = security_block,
        )
    }

    pub fn build_dnsmasq_conf(cfg: &HotspotConfig, lease_file: &str) -> String {
        let gateway = cfg.subnet_cidr.split('/').next().unwrap_or("192.168.49.1");
        format!(
            "user=root\ninterface={iface}\nbind-interfaces\nexcept-interface=lo\ndhcp-range={start},{end},255.255.255.0,12h\ndhcp-option=option:router,{gw}\ndhcp-option=option:dns-server,1.1.1.1,8.8.8.8\nserver=1.1.1.1\nserver=8.8.8.8\ndhcp-leasefile={lease}\n",
            iface = cfg.ap_interface,
            start = cfg.dhcp_range_start,
            end = cfg.dhcp_range_end,
            gw = gateway,
            lease = lease_file,
        )
    }

    pub fn build_nft_script(ap_iface: &str, _sta_iface: &str) -> String {
        format!(
            "add table inet single_card_hotspot\n\
             add set inet single_card_hotspot suspended_ips {{ type ipv4_addr; }}\n\
             add chain inet single_card_hotspot prerouting {{ type nat hook prerouting priority dstnat; policy accept; }}\n\
             add rule inet single_card_hotspot prerouting iifname \"{ap}\" ip saddr @suspended_ips tcp dport 80 redirect to :{port}\n\
             add chain inet single_card_hotspot postrouting {{ type nat hook postrouting priority srcnat; policy accept; }}\n\
             add rule inet single_card_hotspot postrouting iifname \"{ap}\" oifname != \"{ap}\" masquerade\n\
             add chain inet single_card_hotspot forward {{ type filter hook forward priority filter; policy accept; }}\n\
             add rule inet single_card_hotspot forward iifname \"{ap}\" ip saddr @suspended_ips udp dport 53 accept\n\
             add rule inet single_card_hotspot forward iifname \"{ap}\" ip saddr @suspended_ips tcp dport 53 accept\n\
             add rule inet single_card_hotspot forward iifname \"{ap}\" ip saddr @suspended_ips meta l4proto tcp reject with tcp reset\n\
             add rule inet single_card_hotspot forward iifname \"{ap}\" ip saddr @suspended_ips reject\n\
             add rule inet single_card_hotspot forward iifname \"{ap}\" accept\n\
             add rule inet single_card_hotspot forward oifname \"{ap}\" ct state related,established accept\n",
            ap = ap_iface,
            port = PORTAL_PORT,
        )
    }

    pub fn suspend_ip(&self, backend: &dyn SystemBackend, ip: &str) -> Result<()> {
        let elem = format!("{{ {} }}", ip);
        backend.run_cmd(
            "nft",
            &["add", "element", "inet", "single_card_hotspot", "suspended_ips", &elem],
        )?;
        Ok(())
    }

    pub fn unsuspend_ip(&self, backend: &dyn SystemBackend, ip: &str) -> Result<()> {
        let elem = format!("{{ {} }}", ip);
        backend.run_cmd(
            "nft",
            &["delete", "element", "inet", "single_card_hotspot", "suspended_ips", &elem],
        )?;
        Ok(())
    }

    fn class_id_for_ip(ip: &str) -> u32 {
        ip.split('.')
            .last()
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&id| id >= 2 && id <= 998)
            .unwrap_or(10)
    }

    pub fn set_bandwidth_limit(&self, backend: &dyn SystemBackend, ip: &str, kbps: u32) -> Result<()> {
        let ap = self
            .active_ap_iface
            .as_deref()
            .ok_or_else(|| anyhow!("No active AP interface"))?;
        let class_id = Self::class_id_for_ip(ip);
        let prio = (100 + class_id).to_string();
        let class_ref = format!("1:{}", class_id);
        let kbit = format!("{}kbit", (kbps as u64).saturating_mul(8).max(8));
        let dst_ip = format!("{}/32", ip);

        backend.run_cmd(
            "tc",
            &["qdisc", "replace", "dev", ap, "root", "handle", "1:", "htb", "default", "999"],
        )?;
        backend.run_cmd(
            "tc",
            &["class", "replace", "dev", ap, "parent", "1:", "classid", "1:999", "htb", "rate", "1000mbit"],
        )?;
        backend.run_cmd(
            "tc",
            &["class", "replace", "dev", ap, "parent", "1:", "classid", &class_ref, "htb", "rate", &kbit, "ceil", &kbit],
        )?;
        let _ = backend.run_cmd("tc", &["filter", "del", "dev", ap, "parent", "1:", "prio", &prio]);
        backend.run_cmd(
            "tc",
            &["filter", "add", "dev", ap, "protocol", "ip", "parent", "1:", "prio", &prio, "u32", "match", "ip", "dst", &dst_ip, "flowid", &class_ref],
        )?;
        Ok(())
    }

    pub fn clear_bandwidth_limit(&self, backend: &dyn SystemBackend, ip: &str) -> Result<()> {
        let ap = match self.active_ap_iface.as_deref() {
            Some(ap) => ap,
            None => return Ok(()),
        };
        let class_id = Self::class_id_for_ip(ip);
        let prio = (100 + class_id).to_string();
        let class_ref = format!("1:{}", class_id);
        let _ = backend.run_cmd("tc", &["filter", "del", "dev", ap, "parent", "1:", "prio", &prio]);
        let _ = backend.run_cmd("tc", &["class", "del", "dev", ap, "classid", &class_ref]);
        Ok(())
    }

    pub async fn start(
        &mut self,
        backend: &dyn SystemBackend,
        sta: &StaInfo,
        cfg: &HotspotConfig,
        capability: ConcurrencyCapability,
        log_tx: &UnboundedSender<String>,
        portal_tx: UnboundedSender<PortalSubmission>,
    ) -> Result<()> {
        if cfg.ssid.trim().is_empty() {
            return Err(anyhow!("SSID cannot be empty"));
        }
        if cfg.passphrase.len() < 8 {
            return Err(anyhow!("Passphrase must be at least 8 characters"));
        }
        if capability == ConcurrencyCapability::Unsupported {
            return Err(anyhow!(
                "Adapter does not support concurrent managed + AP mode"
            ));
        }

        let mut effective_cfg = cfg.clone();
        if capability == ConcurrencyCapability::SameChannelOnly {
            if let Some(sta_ch) = sta.channel {
                effective_cfg.channel = sta_ch;
                if let Some(sta_band) = sta.band {
                    effective_cfg.band = sta_band;
                }
                let _ = log_tx.send(format!(
                    "[INFO] Same-channel hardware: locked AP to STA channel {}",
                    sta_ch
                ));
            }
        }

        if let Err(e) = self.start_inner(backend, sta, &effective_cfg, log_tx, portal_tx).await {
            let _ = log_tx.send(format!("[ERROR] Startup failed: {}. Rolling back...", e));
            let _ = self.stop(backend, log_tx).await;
            return Err(e);
        }

        self.is_active = true;
        Ok(())
    }

    fn cleanup_stale_sessions(
        &self,
        backend: &dyn SystemBackend,
        log_tx: &UnboundedSender<String>,
    ) {
        if backend.is_dry_run() {
            return;
        }
        let killed_hostapd = backend
            .run_cmd("pkill", &["-TERM", "-f", "wifi-hotspot-tui-.*hostapd\\.conf"])
            .is_ok();
        let killed_dnsmasq = backend
            .run_cmd("pkill", &["-TERM", "-f", "wifi-hotspot-tui-.*dnsmasq\\.conf"])
            .is_ok();
        if killed_hostapd || killed_dnsmasq {
            let _ = log_tx.send(
                "[INFO] Cleaned up stale hostapd/dnsmasq process from previous session.".to_string(),
            );
        }
        if let Ok(entries) = fs::read_dir("/tmp") {
            for entry in entries.flatten() {
                let path = entry.path();
                if path != self.runtime_dir && path.is_dir() {
                    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                        if name.starts_with("wifi-hotspot-tui-") {
                            let _ = fs::remove_dir_all(path);
                        }
                    }
                }
            }
        }
    }

    async fn start_inner(
        &mut self,
        backend: &dyn SystemBackend,
        sta: &StaInfo,
        cfg: &HotspotConfig,
        log_tx: &UnboundedSender<String>,
        portal_tx: UnboundedSender<PortalSubmission>,
    ) -> Result<()> {
        self.cleanup_stale_sessions(backend, log_tx);

        let ap = &cfg.ap_interface;
        self.active_ap_iface = Some(ap.clone());
        self.active_sta_iface = Some(sta.interface.clone());

        let _ = log_tx.send(format!(
            "[INFO] Creating virtual AP interface '{}' on '{}'...",
            ap, sta.interface
        ));
        backend.run_cmd("iw", &["dev", &sta.interface, "interface", "add", ap, "type", "__ap"])?;

        let _ = log_tx.send(format!("[INFO] Marking '{}' unmanaged in NetworkManager...", ap));
        backend.run_cmd("nmcli", &["dev", "set", ap, "managed", "no"])?;

        let sta_mac_path = format!("/sys/class/net/{}/address", sta.interface);
        let ap_mac = fs::read_to_string(&sta_mac_path)
            .ok()
            .and_then(|s| derive_ap_mac(&s))
            .unwrap_or_else(|| "02:ca:c4:05:00:01".to_string());
        let _ = log_tx.send(format!("[INFO] Setting unique MAC {} on '{}'...", ap_mac, ap));
        backend.run_cmd("ip", &["link", "set", "dev", ap, "address", &ap_mac])?;

        let _ = log_tx.send(format!("[INFO] Assigning IP {} to '{}'...", cfg.subnet_cidr, ap));
        backend.run_cmd("ip", &["addr", "add", &cfg.subnet_cidr, "dev", ap])?;
        backend.run_cmd("ip", &["link", "set", ap, "up"])?;

        let _ = log_tx.send("[INFO] Enabling IPv4 forwarding...".to_string());
        backend.run_cmd("sysctl", &["-w", "net.ipv4.ip_forward=1"])?;

        fs::create_dir_all(&self.runtime_dir)?;
        let nft_path = self.runtime_dir.join("hotspot.nft");
        fs::write(&nft_path, Self::build_nft_script(ap, &sta.interface))?;

        let _ = log_tx.send("[INFO] Applying nftables NAT & forwarding rules...".to_string());
        backend.run_cmd("nft", &["-f", &nft_path.to_string_lossy()])?;

        if backend.check_binary("ufw") {
            let _ = log_tx.send("[INFO] Allowing hotspot forwarding/DHCP/DNS in ufw...".to_string());
            let _ = backend.run_cmd("ufw", &["route", "allow", "in", "on", ap]);
            let _ = backend.run_cmd("ufw", &["allow", "in", "on", ap, "to", "any", "port", "67", "proto", "udp"]);
            let _ = backend.run_cmd("ufw", &["allow", "in", "on", ap, "to", "any", "port", "53"]);
            let _ = backend.run_cmd("ufw", &["allow", "in", "on", ap, "to", "any", "port", "8080", "proto", "tcp"]);
            self.ufw_rules_added = true;
        }

        let hostapd_conf_path = self.runtime_dir.join("hostapd.conf");
        let dnsmasq_conf_path = self.runtime_dir.join("dnsmasq.conf");
        let lease_path = self.lease_file_path();

        fs::write(&hostapd_conf_path, Self::build_hostapd_conf(cfg))?;
        fs::write(
            &dnsmasq_conf_path,
            Self::build_dnsmasq_conf(cfg, &lease_path.to_string_lossy()),
        )?;

        if backend.is_dry_run() {
            let _ = log_tx.send(format!(
                "[DRY-RUN] hostapd {}",
                hostapd_conf_path.to_string_lossy()
            ));
            let _ = log_tx.send(format!(
                "[DRY-RUN] dnsmasq -k -C {}",
                dnsmasq_conf_path.to_string_lossy()
            ));
            return Ok(());
        }

        let _ = log_tx.send("[INFO] Starting hostapd...".to_string());
        let mut hostapd_child = Command::new("hostapd")
            .arg(&hostapd_conf_path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        pipe_child_logs(&mut hostapd_child, "hostapd", log_tx.clone());
        self.hostapd_child = Some(hostapd_child);

        let _ = log_tx.send("[INFO] Starting dnsmasq...".to_string());
        let mut dnsmasq_child = Command::new("dnsmasq")
            .arg("-k")
            .arg("-C")
            .arg(&dnsmasq_conf_path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        pipe_child_logs(&mut dnsmasq_child, "dnsmasq", log_tx.clone());
        self.dnsmasq_child = Some(dnsmasq_child);

        let gateway = cfg.subnet_cidr.split('/').next().unwrap_or("192.168.49.1");
        let bind_addr = format!("{}:{}", gateway, PORTAL_PORT);
        self.portal_handle = Some(start_portal_server(
            bind_addr,
            gateway.to_string(),
            portal_tx,
            log_tx.clone(),
        ));

        let _ = log_tx.send(format!("[OK] Hotspot '{}' is live on {}!", cfg.ssid, ap));
        Ok(())
    }

    pub async fn stop(
        &mut self,
        backend: &dyn SystemBackend,
        log_tx: &UnboundedSender<String>,
    ) -> Result<()> {
        if let Some(handle) = self.portal_handle.take() {
            handle.abort();
        }
        if let Some(mut child) = self.hostapd_child.take() {
            let _ = log_tx.send("[INFO] Stopping hostapd...".to_string());
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        if let Some(mut child) = self.dnsmasq_child.take() {
            let _ = log_tx.send("[INFO] Stopping dnsmasq...".to_string());
            let _ = child.kill().await;
            let _ = child.wait().await;
        }

        let _ = log_tx.send("[INFO] Removing nftables table single_card_hotspot...".to_string());
        let _ = backend.run_cmd("nft", &["delete", "table", "inet", "single_card_hotspot"]);

        if self.ufw_rules_added {
            if let Some(ap) = self.active_ap_iface.as_deref() {
                let _ = log_tx.send("[INFO] Removing ufw hotspot rules...".to_string());
                let _ = backend.run_cmd("ufw", &["route", "delete", "allow", "in", "on", ap]);
                let _ = backend.run_cmd("ufw", &["delete", "allow", "in", "on", ap, "to", "any", "port", "67", "proto", "udp"]);
                let _ = backend.run_cmd("ufw", &["delete", "allow", "in", "on", ap, "to", "any", "port", "53"]);
                let _ = backend.run_cmd("ufw", &["delete", "allow", "in", "on", ap, "to", "any", "port", "8080", "proto", "tcp"]);
            }
            self.ufw_rules_added = false;
        }
        self.active_sta_iface = None;

        if let Some(ap) = self.active_ap_iface.take() {
            let _ = log_tx.send(format!("[INFO] Removing virtual interface '{}'...", ap));
            let _ = backend.run_cmd("iw", &["dev", &ap, "del"]);
        }

        if self.runtime_dir.exists() {
            let _ = fs::remove_dir_all(&self.runtime_dir);
        }

        self.is_active = false;
        let _ = log_tx.send("[OK] Hotspot stopped and cleaned up.".to_string());
        Ok(())
    }
}

impl Drop for HotspotManager {
    fn drop(&mut self) {
        if let Some(handle) = self.portal_handle.take() {
            handle.abort();
        }
        if let Some(mut child) = self.hostapd_child.take() {
            let _ = child.start_kill();
        }
        if let Some(mut child) = self.dnsmasq_child.take() {
            let _ = child.start_kill();
        }
        if self.runtime_dir.exists() {
            let _ = fs::remove_dir_all(&self.runtime_dir);
        }
    }
}

fn pipe_child_logs(child: &mut Child, tag: &'static str, log_tx: UnboundedSender<String>) {
    if let Some(stdout) = child.stdout.take() {
        let tx = log_tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.trim().is_empty() {
                    let _ = tx.send(format!("[{}] {}", tag, line));
                }
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if !line.trim().is_empty() {
                    let _ = log_tx.send(format!("[{}] {}", tag, line));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_hostapd_conf_5ghz_wpa3() {
        let cfg = HotspotConfig {
            ssid: "TestNet".into(),
            passphrase: "supersecretpassword".into(),
            security: SecurityMode::Wpa3Sae,
            band: Band::Band5GHz,
            channel: 36,
            ..Default::default()
        };
        let conf = HotspotManager::build_hostapd_conf(&cfg);
        assert!(conf.contains("hw_mode=a"));
        assert!(conf.contains("ieee80211ac=1"));
        assert!(conf.contains("wpa_key_mgmt=SAE"));
        assert!(conf.contains("ieee80211w=2"));
    }

    #[test]
    fn test_build_dnsmasq_conf_binds_ap_only() {
        let cfg = HotspotConfig::default();
        let conf = HotspotManager::build_dnsmasq_conf(&cfg, "/tmp/test.leases");
        assert!(conf.contains("interface=ap0"));
        assert!(conf.contains("user=root"));
        assert!(conf.contains("bind-interfaces"));
        assert!(conf.contains("except-interface=lo"));
    }

    #[test]
    fn test_build_nft_script_includes_suspended_redirect() {
        let nft = HotspotManager::build_nft_script("ap0", "wlan0");
        assert!(nft.contains("suspended_ips"));
        assert!(nft.contains("tcp dport 80 redirect to :8080"));
        let reject_pos = nft.find("ip saddr @suspended_ips reject").unwrap();
        let accept_pos = nft.find("iifname \"ap0\" accept").unwrap();
        assert!(reject_pos < accept_pos);
    }
}
