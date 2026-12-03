use crate::model::{Band, ConcurrencyCapability, ConnectedClient, StaInfo};
use std::collections::HashMap;

pub fn freq_to_band(freq_mhz: u32) -> Option<Band> {
    match freq_mhz {
        2400..=2500 => Some(Band::Band24GHz),
        5000..=5900 => Some(Band::Band5GHz),
        _ => None,
    }
}

/// Parses `iw list` output for a specific `target_phy` (e.g. `"phy0"`),
/// inspecting `valid interface combinations:` for a combination that supports
/// both `managed` and `AP`, and extracting `#channels <= N`.
pub fn parse_iw_list_concurrency(iw_list_output: &str, target_phy: &str) -> ConcurrencyCapability {
    let target_header = format!("Wiphy {}", target_phy);
    let mut in_target_phy = false;
    let mut in_combinations = false;
    let mut best_channels: Option<u32> = None;

    let mut current_combo = String::new();

    let flush_combo = |combo: &mut String, best: &mut Option<u32>| {
        if !combo.is_empty() && has_managed_and_ap(combo) {
            if let Some(ch) = extract_max_channels(combo) {
                *best = Some(best.map_or(ch, |prev| prev.max(ch)));
            }
        }
        combo.clear();
    };

    for raw_line in iw_list_output.lines() {
        let trimmed = raw_line.trim();

        if raw_line.starts_with("Wiphy ") {
            if in_target_phy {
                flush_combo(&mut current_combo, &mut best_channels);
                break;
            }
            if trimmed == target_header {
                in_target_phy = true;
            }
            continue;
        }

        if !in_target_phy {
            continue;
        }

        if trimmed.starts_with("valid interface combinations:") {
            in_combinations = true;
            continue;
        }

        if in_combinations {
            if trimmed.starts_with('*') {
                flush_combo(&mut current_combo, &mut best_channels);
                current_combo.push_str(trimmed);
            } else if !trimmed.is_empty() && (raw_line.starts_with('\t') || raw_line.starts_with("  ")) {
                current_combo.push(' ');
                current_combo.push_str(trimmed);
            } else if !trimmed.is_empty() {
                flush_combo(&mut current_combo, &mut best_channels);
                in_combinations = false;
            }
        }
    }

    flush_combo(&mut current_combo, &mut best_channels);

    match best_channels {
        Some(n) if n >= 2 => ConcurrencyCapability::DualChannel { max_channels: n },
        Some(1) => ConcurrencyCapability::SameChannelOnly,
        _ => ConcurrencyCapability::Unsupported,
    }
}

fn has_managed_and_ap(line: &str) -> bool {
    let has_managed = line
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|tok| tok == "managed");
    let has_ap = line
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|tok| tok == "AP");
    has_managed && has_ap
}

fn extract_max_channels(line: &str) -> Option<u32> {
    let marker = "#channels <= ";
    let idx = line.find(marker)?;
    let rest = &line[idx + marker.len()..];
    let num_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    num_str.parse::<u32>().ok()
}

/// Parses `iw dev` output into a list of `StaInfo` for `type managed` interfaces.
pub fn parse_iw_dev(iw_dev_output: &str) -> Vec<StaInfo> {
    let mut results = Vec::new();
    let mut current_phy = String::new();
    let mut current_iface: Option<String> = None;
    let mut current_type: Option<String> = None;
    let mut current_ssid: Option<String> = None;
    let mut current_channel: Option<u32> = None;
    let mut current_freq: Option<u32> = None;

    let flush = |results: &mut Vec<StaInfo>,
                 phy: &str,
                 iface: &mut Option<String>,
                 iface_type: &mut Option<String>,
                 ssid: &mut Option<String>,
                 channel: &mut Option<u32>,
                 freq: &mut Option<u32>| {
        if let (Some(name), Some(t)) = (iface.take(), iface_type.take()) {
            if t == "managed" {
                let f = freq.take();
                results.push(StaInfo {
                    interface: name,
                    phy: phy.to_string(),
                    ssid: ssid.take(),
                    frequency_mhz: f,
                    channel: channel.take(),
                    band: f.and_then(freq_to_band),
                    ip_addr: None,
                });
            }
        }
        *ssid = None;
        *channel = None;
        *freq = None;
    };

    for raw_line in iw_dev_output.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("phy#") {
            flush(
                &mut results,
                &current_phy,
                &mut current_iface,
                &mut current_type,
                &mut current_ssid,
                &mut current_channel,
                &mut current_freq,
            );
            current_phy = format!("phy{}", trimmed.trim_start_matches("phy#"));
        } else if let Some(rest) = trimmed.strip_prefix("Interface ") {
            flush(
                &mut results,
                &current_phy,
                &mut current_iface,
                &mut current_type,
                &mut current_ssid,
                &mut current_channel,
                &mut current_freq,
            );
            current_iface = Some(rest.trim().to_string());
        } else if let Some(rest) = trimmed.strip_prefix("type ") {
            current_type = Some(rest.trim().to_string());
        } else if let Some(rest) = trimmed.strip_prefix("ssid ") {
            current_ssid = Some(rest.trim().to_string());
        } else if let Some(rest) = trimmed.strip_prefix("channel ") {
            // e.g. "channel 36 (5180 MHz), width: 80 MHz, center1: 5210 MHz"
            let mut parts = rest.split_whitespace();
            if let Some(ch_str) = parts.next() {
                current_channel = ch_str.parse::<u32>().ok();
            }
            if let Some(paren_start) = rest.find('(') {
                let after = &rest[paren_start + 1..];
                let freq_str: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                current_freq = freq_str.parse::<u32>().ok();
            }
        }
    }

    flush(
        &mut results,
        &current_phy,
        &mut current_iface,
        &mut current_type,
        &mut current_ssid,
        &mut current_channel,
        &mut current_freq,
    );

    results
}

/// Parses `iw dev <ap_iface> station dump` output.
pub fn parse_station_dump(output: &str) -> Vec<ConnectedClient> {
    let mut clients = Vec::new();
    let mut current: Option<ConnectedClient> = None;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if let Some(rest) = trimmed.strip_prefix("Station ") {
            if let Some(c) = current.take() {
                clients.push(c);
            }
            let mac = rest.split_whitespace().next().unwrap_or("").to_lowercase();
            current = Some(ConnectedClient {
                mac,
                ip: None,
                hostname: None,
                signal_dbm: None,
                rx_bytes: None,
                tx_bytes: None,
                ping_ms: None,
                upload_bps: None,
                download_bps: None,
            });
        } else if let Some(ref mut c) = current {
            if let Some(rest) = trimmed.strip_prefix("signal:") {
                let num_str: String = rest
                    .trim()
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                c.signal_dbm = num_str.parse::<i32>().ok();
            } else if let Some(rest) = trimmed.strip_prefix("rx bytes:") {
                c.rx_bytes = rest.trim().parse::<u64>().ok();
            } else if let Some(rest) = trimmed.strip_prefix("tx bytes:") {
                c.tx_bytes = rest.trim().parse::<u64>().ok();
            }
        }
    }

    if let Some(c) = current.take() {
        clients.push(c);
    }

    clients
}

/// Derives a unique, locally-administered unicast MAC address from an existing STA MAC.
pub fn derive_ap_mac(sta_mac: &str) -> Option<String> {
    let parts: Vec<&str> = sta_mac.trim().split(':').collect();
    if parts.len() != 6 {
        return None;
    }
    let mut bytes = [0u8; 6];
    for (i, p) in parts.iter().enumerate() {
        bytes[i] = u8::from_str_radix(p, 16).ok()?;
    }
    let orig = bytes;
    bytes[0] = (bytes[0] | 0x02) & 0xfe;
    bytes[5] ^= 0x01;
    if bytes == orig {
        bytes[4] ^= 0x01;
    }
    Some(format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]
    ))
}

/// Parses `dnsmasq.leases` into a map of `mac_lowercase -> (ip, hostname)`.
pub fn parse_dnsmasq_leases(content: &str) -> HashMap<String, (String, String)> {
    let mut map = HashMap::new();
    for line in content.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 4 {
            let mac = parts[1].to_lowercase();
            let ip = parts[2].to_string();
            let hostname = parts[3].to_string();
            map.insert(mac, (ip, hostname));
        }
    }
    map
}

/// Parses `ip neigh show dev <ap>` into a map of `mac_lowercase -> ip` (IPv4 only, excluding FAILED).
pub fn parse_ip_neigh(output: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in output.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() || parts.last() == Some(&"FAILED") {
            continue;
        }
        let ip = parts[0];
        if ip.contains(':') {
            continue;
        }
        if let Some(idx) = parts.iter().position(|&p| p == "lladdr") {
            if let Some(mac) = parts.get(idx + 1) {
                map.insert(mac.to_lowercase(), ip.to_string());
            }
        }
    }
    map
}

/// Parses `avahi-resolve -a <ip>` output (`<ip>\t<hostname>.local`) into a clean hostname.
pub fn parse_avahi_resolve(output: &str) -> Option<String> {
    let line = output.lines().next()?.trim();
    let host = line.split_whitespace().nth(1)?;
    let trimmed = host.trim_end_matches('.');
    let without_local = if trimmed.len() >= 6
        && trimmed[trimmed.len() - 6..].eq_ignore_ascii_case(".local")
    {
        &trimmed[..trimmed.len() - 6]
    } else {
        trimmed
    };
    if without_local.is_empty() {
        None
    } else {
        Some(without_local.to_string())
    }
}

/// Returns `"Private Device"` when the MAC has the locally-administered bit (0x02) set.
pub fn mac_fallback_label(mac: &str) -> Option<String> {
    let first_octet = mac.split(':').next()?;
    let byte = u8::from_str_radix(first_octet, 16).ok()?;
    if byte & 0x02 != 0 {
        Some("Private Device".to_string())
    } else {
        None
    }
}

/// Parses `ping -c 1 -W 1 <ip>` output to extract `time=<num> ms`.
pub fn parse_ping_ms(output: &str) -> Option<f64> {
    for line in output.lines() {
        if let Some(idx) = line.find("time=") {
            let rest = &line[idx + 5..];
            let num_str: String = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            if let Ok(val) = num_str.parse::<f64>() {
                return Some(val);
            }
        }
    }
    None
}

/// Parses `/proc/<pid>/stat` and returns `utime + stime` in clock ticks.
pub fn parse_proc_pid_stat_ticks(content: &str) -> Option<u64> {
    let rparen = content.rfind(')')?;
    let after = content.get(rparen + 1..)?.trim_start();
    let fields: Vec<&str> = after.split_whitespace().collect();
    // After `comm`, field 3 (`state`) is index 0, so field 14 (`utime`) is index 11 and field 15 (`stime`) is index 12.
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some(utime + stime)
}

/// Parses `VmRSS:` (in kB) from `/proc/<pid>/status`.
pub fn parse_proc_pid_rss_kb(content: &str) -> Option<u64> {
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const IW_LIST_INTEL_DUAL: &str = r#"Wiphy phy0
	max # scan SSIDs: 20
	valid interface combinations:
		 * #{ managed } <= 1, #{ AP, P2P-client, P2P-GO } <= 1, #{ P2P-device } <= 1,
		   total <= 3, #channels <= 2
	HT Capability overrides:
"#;

    const IW_LIST_REALTEK_SINGLE: &str = r#"Wiphy phy0
	valid interface combinations:
		 * #{ managed } <= 1, #{ AP } <= 1,
		   total <= 2, #channels <= 1
"#;

    const IW_LIST_UNSUPPORTED: &str = r#"Wiphy phy0
	valid interface combinations:
		 * #{ managed } <= 1, #{ P2P-client } <= 1,
		   total <= 2, #channels <= 1
"#;

    #[test]
    fn test_parse_iw_list_dual_channel() {
        assert_eq!(
            parse_iw_list_concurrency(IW_LIST_INTEL_DUAL, "phy0"),
            ConcurrencyCapability::DualChannel { max_channels: 2 }
        );
    }

    #[test]
    fn test_parse_iw_list_same_channel_only() {
        assert_eq!(
            parse_iw_list_concurrency(IW_LIST_REALTEK_SINGLE, "phy0"),
            ConcurrencyCapability::SameChannelOnly
        );
    }

    #[test]
    fn test_parse_iw_list_unsupported() {
        assert_eq!(
            parse_iw_list_concurrency(IW_LIST_UNSUPPORTED, "phy0"),
            ConcurrencyCapability::Unsupported
        );
    }

    #[test]
    fn test_parse_iw_dev() {
        let sample = r#"phy#0
	Interface wlan0
		ifindex 3
		wdev 0x1
		addr aa:bb:cc:dd:ee:ff
		ssid MyHomeWiFi
		type managed
		channel 36 (5180 MHz), width: 80 MHz, center1: 5210 MHz
"#;
        let devs = parse_iw_dev(sample);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].interface, "wlan0");
        assert_eq!(devs[0].phy, "phy0");
        assert_eq!(devs[0].ssid.as_deref(), Some("MyHomeWiFi"));
        assert_eq!(devs[0].channel, Some(36));
        assert_eq!(devs[0].frequency_mhz, Some(5180));
        assert_eq!(devs[0].band, Some(Band::Band5GHz));
    }

    #[test]
    fn test_parse_station_dump_and_leases() {
        let dump = r#"Station 11:22:33:44:55:66 (on ap0)
	rx bytes:	1024
	tx bytes:	2048
	signal:  	-52 dBm
"#;
        let clients = parse_station_dump(dump);
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].mac, "11:22:33:44:55:66");
        assert_eq!(clients[0].signal_dbm, Some(-52));
        assert_eq!(clients[0].rx_bytes, Some(1024));
        assert_eq!(clients[0].tx_bytes, Some(2048));

        let leases = "1700000000 11:22:33:44:55:66 192.168.49.15 Pixel-8 *\n";
        let map = parse_dnsmasq_leases(leases);
        assert_eq!(
            map.get("11:22:33:44:55:66"),
            Some(&("192.168.49.15".to_string(), "Pixel-8".to_string()))
        );
    }

    #[test]
    fn test_parse_ip_neigh() {
        let neigh = "\
192.168.49.15 lladdr 11:22:33:44:55:66 REACHABLE
192.168.49.20 lladdr AA:BB:CC:DD:EE:FF STALE
192.168.49.99 FAILED
fe80::1 lladdr 11:22:33:44:55:66 REACHABLE
";
        let map = parse_ip_neigh(neigh);
        assert_eq!(map.get("11:22:33:44:55:66"), Some(&"192.168.49.15".to_string()));
        assert_eq!(map.get("aa:bb:cc:dd:ee:ff"), Some(&"192.168.49.20".to_string()));
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn test_derive_ap_mac() {
        let sta = "aa:bb:cc:dd:ee:ff";
        let ap = derive_ap_mac(sta).expect("valid mac");
        assert_ne!(ap, sta);
        let first_byte = u8::from_str_radix(&ap[0..2], 16).unwrap();
        assert_eq!(first_byte & 0x01, 0, "must be unicast");
        assert_eq!(first_byte & 0x02, 0x02, "must be locally administered");
    }

    #[test]
    fn test_parse_avahi_resolve() {
        assert_eq!(
            parse_avahi_resolve("192.168.49.15\tPixel-8.local\n"),
            Some("Pixel-8".to_string())
        );
        assert_eq!(
            parse_avahi_resolve("192.168.49.20\tMyLaptop.LOCAL."),
            Some("MyLaptop".to_string())
        );
        assert_eq!(parse_avahi_resolve(""), None);
    }

    #[test]
    fn test_mac_fallback_label() {
        assert_eq!(
            mac_fallback_label("02:aa:bb:cc:dd:ee"),
            Some("Private Device".to_string())
        );
        assert_eq!(mac_fallback_label("00:aa:bb:cc:dd:ee"), None);
    }

    #[test]
    fn test_parse_ping_ms() {
        let out = "PING 192.168.49.10 (192.168.49.10) 56(84) bytes of data.\n64 bytes from 192.168.49.10: icmp_seq=1 ttl=64 time=12.4 ms\n";
        assert_eq!(parse_ping_ms(out), Some(12.4));
        assert_eq!(parse_ping_ms("100% packet loss"), None);
    }

    #[test]
    fn test_parse_proc_pid_stat_ticks() {
        let stat = "1234 (wifi-hotspot-tui) S 1 1234 1234 0 -1 4194304 100 0 0 0 15 5 0 0 20 0 1 0 100 1000 500";
        assert_eq!(parse_proc_pid_stat_ticks(stat), Some(20));
    }

    #[test]
    fn test_parse_proc_pid_rss_kb() {
        let status = "Name:\twifi-hotspot-tui\nVmSize:\t  120000 kB\nVmRSS:\t   14336 kB\n";
        assert_eq!(parse_proc_pid_rss_kb(status), Some(14336));
    }
}
