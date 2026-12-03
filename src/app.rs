use crate::model::{
    ConcurrencyCapability, ConnectedClient, HotspotConfig, HotspotStatus, StaInfo,
};

pub const FIELD_COUNT: usize = 5;

pub struct App {
    pub sta_info: Option<StaInfo>,
    pub capability: ConcurrencyCapability,
    pub config: HotspotConfig,
    pub status: HotspotStatus,
    pub clients: Vec<ConnectedClient>,
    pub logs: Vec<String>,
    pub focused_field: usize,
    pub mask_password: bool,
    pub dry_run: bool,
    pub should_quit: bool,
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
        Self {
            sta_info,
            capability,
            config,
            status: HotspotStatus::Stopped,
            clients: Vec::new(),
            logs: vec!["Ready. Press Enter or F5 to start hotspot.".to_string()],
            focused_field: 0,
            mask_password: true,
            dry_run,
            should_quit: false,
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
}
