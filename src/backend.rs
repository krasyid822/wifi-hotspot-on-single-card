use anyhow::{anyhow, Result};
use std::process::Command;
use tokio::sync::mpsc::UnboundedSender;

pub trait SystemBackend: Send + Sync {
    fn run_cmd(&self, program: &str, args: &[&str]) -> Result<String>;
    fn check_binary(&self, name: &str) -> bool;
    fn is_root(&self) -> bool;
    fn is_dry_run(&self) -> bool;
}

pub struct RealSystemBackend;

impl SystemBackend for RealSystemBackend {
    fn run_cmd(&self, program: &str, args: &[&str]) -> Result<String> {
        let output = Command::new(program).args(args).output()?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            Err(anyhow!(
                "`{} {}` failed ({}): {}{}",
                program,
                args.join(" "),
                output.status,
                stderr.trim(),
                if stderr.trim().is_empty() {
                    stdout.trim()
                } else {
                    ""
                }
            ))
        }
    }

    fn check_binary(&self, name: &str) -> bool {
        Command::new("which")
            .arg(name)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn is_root(&self) -> bool {
        Command::new("id")
            .arg("-u")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "0")
            .unwrap_or(false)
    }

    fn is_dry_run(&self) -> bool {
        false
    }
}

pub struct DryRunBackend {
    pub log_tx: UnboundedSender<String>,
}

impl SystemBackend for DryRunBackend {
    fn run_cmd(&self, program: &str, args: &[&str]) -> Result<String> {
        if program == "iw" && args == ["dev"] {
            return Ok(
                "phy#0\n\tInterface wlan0\n\t\tifindex 3\n\t\twdev 0x1\n\t\taddr aa:bb:cc:dd:ee:ff\n\t\tssid HomeWiFi-5G\n\t\ttype managed\n\t\tchannel 36 (5180 MHz), width: 80 MHz, center1: 5210 MHz\n"
                    .to_string(),
            );
        }
        if program == "iw" && args == ["list"] {
            return Ok(
                "Wiphy phy0\n\tvalid interface combinations:\n\t\t * #{ managed } <= 1, #{ AP } <= 1,\n\t\t   total <= 2, #channels <= 2\n"
                    .to_string(),
            );
        }
        let _ = self
            .log_tx
            .send(format!("[DRY-RUN] {} {}", program, args.join(" ")));
        Ok(String::new())
    }

    fn check_binary(&self, _name: &str) -> bool {
        true
    }

    fn is_root(&self) -> bool {
        true
    }

    fn is_dry_run(&self) -> bool {
        true
    }
}
