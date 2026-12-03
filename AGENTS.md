# AGENTS.md

## 1. Project Overview & Goal

This project is a Terminal User Interface (TUI) application for **CachyOS** (Arch Linux-based) that enables **concurrent Wi-Fi Station (STA) and Access Point (AP) / Hotspot** operation on a **single Wi-Fi adapter**—similar to Android 10+ dual-band/concurrent Wi-Fi + Hotspot sharing.

### Core Objectives
- Keep the existing Wi-Fi connection (STA) active and uninterrupted while broadcasting a local Wi-Fi hotspot (AP).
- Support **different frequencies/bands** simultaneously (e.g., STA connected on 5 GHz, AP broadcasting on 2.4 GHz) when the hardware and driver support `#channels >= 2` (Multi-Channel Concurrency / MCC or Dual-Band Simultaneous / DBS).
- Gracefully fall back to **same-channel STA+AP** when the adapter only supports `#channels <= 1`, with a clear UI warning and automatic channel matching to the active STA connection.

---

## 2. Target Environment & System Dependencies

- **OS**: CachyOS / Arch Linux (`systemd`, `NetworkManager` as default network manager).
- **Required System Binaries** (must be checked at startup):
  - `iw` (`iw` package) — wireless capability inspection and virtual interface management.
  - `hostapd` — AP management daemon.
  - `dnsmasq` — lightweight DHCP & DNS forwarder for hotspot clients.
  - `nft` (`nftables`, preferred on CachyOS/Arch) — NAT/masquerade and packet forwarding.
  - `ip` (`iproute2`) — interface addressing and link state.
  - `nmcli` (`networkmanager`) — reading active STA state and marking the virtual AP interface as unmanaged.
  - `sysctl` (`procps-ng`) — enabling IPv4 forwarding.
- **Privileges**: Creating virtual interfaces, running `hostapd`/`dnsmasq`, and modifying `nftables` require root privileges (via `sudo`, `pkexec`, or `CAP_NET_ADMIN`). The TUI should check privileges on startup and fail fast with a clear message if insufficient.

---

## 3. Core Technical Architecture

### 3.1 Hardware Capability Detection (`iw list`)
Before starting a hotspot, inspect the physical Wi-Fi device (`phy#`) associated with the active STA interface:
- Parse `iw list` output under `valid interface combinations`:
  - Verify that `managed` (STA) and `AP` can coexist in the same combination.
  - Extract `#channels <= N`:
    - **`N >= 2`**: Hardware supports concurrent STA + AP on **different frequencies/bands** (Android 10+ style). Allow independent band/channel selection for the AP.
    - **`N == 1`**: Hardware only supports **same-channel** STA + AP. Lock or warn the user that the AP must use the exact same frequency/channel as the active STA connection.
    - **No `managed` + `AP` combination**: Report clearly in the TUI that the adapter/driver does not support concurrent STA+AP.

### 3.2 Virtual Interface Lifecycle
- **Never** hardcode `wlan0` or `ap0` without checking existing interfaces.
- Dynamically detect the active STA interface (e.g., via `iw dev` or `nmcli -t -f DEVICE,TYPE,STATE dev`).
- Create a dedicated virtual AP interface (e.g., `ap0` or `uap0`) on the same `phy`:
  ```bash
  iw dev <sta_iface> interface add <ap_iface> type __ap
  ```
- Immediately instruct NetworkManager to ignore the virtual interface so it does not attempt to manage, scan, or disrupt either `<ap_iface>` or `<sta_iface>`:
  ```bash
  nmcli dev set <ap_iface> managed no
  ```

### 3.3 Isolated Networking Stack
- **IP Addressing**: Assign a dedicated private subnet to `<ap_iface>` (e.g., `192.168.49.1/24`) using `ip addr add` and bring the link up (`ip link set <ap_iface> up`).
- **IP Forwarding**: Enable `net.ipv4.ip_forward=1` via `sysctl` (store previous value if needed).
- **NAT & Forwarding (`nftables`)**:
  - Use a **dedicated `nftables` table** (e.g., `inet single_card_hotspot`) rather than appending rules to default chains.
  - Configure masquerading from `<ap_iface>` out through `<sta_iface>` and allow forwarding between `<ap_iface>` and `<sta_iface>`.
  - Teardown becomes atomic and safe: `nft delete table inet single_card_hotspot`.
- **DHCP & DNS (`dnsmasq`)**:
  - Run `dnsmasq` with `--interface=<ap_iface> --bind-interfaces --except-interface=lo` so it **never** collides with `systemd-resolved` or other local DNS listeners on port 53.
  - Write temporary `hostapd.conf` and `dnsmasq.conf` files into a runtime directory (e.g., `/run/wifi-hotspot-tui/` or a secure `tempfile` dir) and remove them on exit.

### 3.4 Strict Cleanup & Crash Safety
- **Never** restart `NetworkManager` or bring down `<sta_iface>`.
- Handle `SIGINT`, `SIGTERM`, and panics/errors cleanly using RAII (`Drop`) or structured teardown hooks.
- Teardown order:
  1. Stop `hostapd` child process.
  2. Stop `dnsmasq` child process.
  3. Delete the dedicated `nftables` table (`nft delete table inet single_card_hotspot`).
  4. Remove the virtual AP interface (`iw dev <ap_iface> del`).
  5. Clean up temporary config/lease files.

---

## 4. TUI Features & UX

- **Status Header**:
  - Active STA interface name, connected SSID, current band/channel/frequency, and IP.
  - Hardware concurrency badge (e.g., `Dual-Band Concurrent (#channels >= 2)`, `Same-Channel Only (#channels = 1)`, or `Unsupported`).
- **Hotspot Configuration Form**:
  - SSID, Passphrase (masked toggle), Security (`WPA2-PSK` / `WPA3-SAE`), Target Band (`2.4 GHz` / `5 GHz`), Channel (auto-filtered based on capability & STA channel).
- **Controls**:
  - Start / Stop Hotspot toggle.
  - Keyboard-driven navigation (`Tab`, `Enter`, `Space`, `q` / `Ctrl+C` for clean exit).
- **Live Monitoring**:
  - Connected clients table (MAC, IP, hostname, signal/RX/TX from `iw dev <ap_iface> station dump` and `dnsmasq.leases`).
  - Scrollable live log pane showing `hostapd`, `dnsmasq`, and system command output.
- **Optional UX Enhancement**:
  - Terminal QR code (`WIFI:T:WPA;S:<SSID>;P:<PASS>;;`) for instant phone connection.

---

## 5. Recommended Tech Stack

- **Language**: **Rust** (aligns with CachyOS/Arch TUI ecosystem tools such as `impala`, `bluetui`, `wiremix`).
- **TUI Framework**: `ratatui` + `crossterm`.
- **Async / Process Management**: `tokio` (for managing `hostapd`/`dnsmasq` child processes, signal handling, and periodic station polling).
- **CLI / Config**: `clap` (for `--dry-run`, config path, etc.) and `serde` / `toml` (for saving non-sensitive defaults).

*(Note: If the user prefers Go (`bubbletea`) or Python (`textual`), confirm before scaffolding.)*

---

## 6. Architecture & Testing Guidelines

- **Command & System Abstraction**:
  - Wrap all external commands (`iw`, `nmcli`, `hostapd`, `dnsmasq`, `nft`, `ip`, `sysctl`) behind a trait/interface (e.g., `SystemBackend`).
  - Keep `iw list`, `iw dev`, and `nmcli` output parsers as pure functions so they can be thoroughly unit-tested with real-world command output fixtures.
- **Dry-Run Mode (`--dry-run`)**:
  - Support a `--dry-run` flag that simulates hardware capability detection and logs all commands that *would* be executed without modifying any network state.
- **Safety Invariants**:
  - Never hardcode interface names (`wlan0`, `wlp2s0`).
  - Never modify or disconnect the primary STA interface.
  - Never leave orphaned `ap0` interfaces, `hostapd`/`dnsmasq` processes, or `nftables` tables on exit.
