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
    fn test_derive_ap_mac() {
        let sta = "aa:bb:cc:dd:ee:ff";
        let ap = derive_ap_mac(sta).expect("valid mac");
        assert_ne!(ap, sta);
        let first_byte = u8::from_str_radix(&ap[0..2], 16).unwrap();
        assert_eq!(first_byte & 0x01, 0, "must be unicast");
        assert_eq!(first_byte & 0x02, 0x02, "must be locally administered");
    }
}
