use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub local: LocalConfig,
    pub peer: PeerConfig,
    pub watch: WatchConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalConfig {
    pub role: String,
    pub hostname: String,
    pub ip: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerConfig {
    pub hostname: String,
    pub ip: String,
    pub mwb_port: u16,
    pub mwb_aux_port: u16,
    pub localsend_port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchConfig {
    pub probe_interval_secs: u64,
    pub wake_delay_secs: u64,
    pub heal_cooldown_secs: u64,
    pub tcp_timeout_ms: u64,
    pub auto_heal: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            local: LocalConfig {
                role: "host".to_string(),
                hostname: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "LOCAL-PC".to_string()),
                ip: "192.168.1.5".to_string(),
            },
            peer: PeerConfig {
                hostname: "LAPTOP-WIN".to_string(),
                ip: "192.168.1.6".to_string(),
                mwb_port: 15100,
                mwb_aux_port: 15101,
                localsend_port: 53317,
            },
            watch: WatchConfig {
                probe_interval_secs: 30,
                wake_delay_secs: 4,
                heal_cooldown_secs: 45,
                tcp_timeout_ms: 1200,
                auto_heal: true,
            },
        }
    }
}

impl Config {
    /// Locate `desk-bridge.toml`: check explicit path, then current dir, then exe dir, then %LOCALAPPDATA%\desk-bridge.
    pub fn resolve_path(explicit: Option<&Path>) -> PathBuf {
        if let Some(p) = explicit {
            return p.to_path_buf();
        }
        let cwd_path = PathBuf::from("desk-bridge.toml");
        if cwd_path.exists() {
            return cwd_path;
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let near_exe = dir.join("desk-bridge.toml");
            if near_exe.exists() {
                return near_exe;
            }
        }
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            let app_cfg = PathBuf::from(local_app_data)
                .join("desk-bridge")
                .join("desk-bridge.toml");
            if app_cfg.exists() {
                return app_cfg;
            }
        }
        cwd_path
    }

    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("无法读取配置文件 {}: {e}", path.display()))?;
        Self::parse_toml(&raw)
    }

    pub fn load_or_default(explicit: Option<&Path>) -> (Self, Option<PathBuf>) {
        let path = Self::resolve_path(explicit);
        if path.exists() {
            match Self::load_from_path(&path) {
                Ok(cfg) => (cfg, Some(path)),
                Err(err) => {
                    eprintln!("[WARN] 配置文件解析失败，回退默认配置: {err}");
                    (Self::default(), None)
                }
            }
        } else {
            (Self::default(), None)
        }
    }

    pub fn parse_toml(input: &str) -> Result<Self, String> {
        let mut cfg = Self::default();
        let mut section = String::new();

        for (idx, raw_line) in input.lines().enumerate() {
            let line = strip_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                section = line[1..line.len() - 1].trim().to_ascii_lowercase();
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(format!("第 {} 行语法无效: {raw_line}", idx + 1));
            };
            let key = k.trim();
            let val = v.trim();

            match (section.as_str(), key) {
                ("local", "role") => cfg.local.role = unquote(val)?,
                ("local", "hostname") => cfg.local.hostname = unquote(val)?,
                ("local", "ip") => cfg.local.ip = unquote(val)?,
                ("peer", "hostname") => cfg.peer.hostname = unquote(val)?,
                ("peer", "ip") => cfg.peer.ip = unquote(val)?,
                ("peer", "mwb_port") => {
                    cfg.peer.mwb_port = parse_num(val, "peer.mwb_port", idx + 1)?
                }
                ("peer", "mwb_aux_port") => {
                    cfg.peer.mwb_aux_port = parse_num(val, "peer.mwb_aux_port", idx + 1)?
                }
                ("peer", "localsend_port") => {
                    cfg.peer.localsend_port = parse_num(val, "peer.localsend_port", idx + 1)?
                }
                ("watch", "probe_interval_secs") => {
                    cfg.watch.probe_interval_secs =
                        parse_num(val, "watch.probe_interval_secs", idx + 1)?
                }
                ("watch", "wake_delay_secs") => {
                    cfg.watch.wake_delay_secs = parse_num(val, "watch.wake_delay_secs", idx + 1)?
                }
                ("watch", "heal_cooldown_secs") => {
                    cfg.watch.heal_cooldown_secs =
                        parse_num(val, "watch.heal_cooldown_secs", idx + 1)?
                }
                ("watch", "tcp_timeout_ms") => {
                    cfg.watch.tcp_timeout_ms = parse_num(val, "watch.tcp_timeout_ms", idx + 1)?
                }
                ("watch", "auto_heal") => {
                    cfg.watch.auto_heal = match val {
                        "true" => true,
                        "false" => false,
                        _ => {
                            return Err(format!(
                                "第 {} 行 watch.auto_heal 必须为 true/false",
                                idx + 1
                            ));
                        }
                    }
                }
                _ => {}
            }
        }

        Ok(cfg)
    }

    pub fn to_toml_string(&self) -> String {
        format!(
            "# desk-bridge 本地配置文件 (由 `desk-bridge init` 生成)\n\
             \n\
             [local]\n\
             role = \"{}\"\n\
             hostname = \"{}\"\n\
             ip = \"{}\"\n\
             \n\
             [peer]\n\
             hostname = \"{}\"\n\
             ip = \"{}\"\n\
             mwb_port = {}\n\
             mwb_aux_port = {}\n\
             localsend_port = {}\n\
             \n\
             [watch]\n\
             probe_interval_secs = {}\n\
             wake_delay_secs = {}\n\
             heal_cooldown_secs = {}\n\
             tcp_timeout_ms = {}\n\
             auto_heal = {}\n",
            escape_toml(&self.local.role),
            escape_toml(&self.local.hostname),
            escape_toml(&self.local.ip),
            escape_toml(&self.peer.hostname),
            escape_toml(&self.peer.ip),
            self.peer.mwb_port,
            self.peer.mwb_aux_port,
            self.peer.localsend_port,
            self.watch.probe_interval_secs,
            self.watch.wake_delay_secs,
            self.watch.heal_cooldown_secs,
            self.watch.tcp_timeout_ms,
            self.watch.auto_heal,
        )
    }

    /// Build the `IPMapping` string expected by PowerToys Mouse Without Borders (`Hostname IP` per line).
    pub fn mwb_ip_mapping_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if !self.local.hostname.is_empty() && !self.local.ip.is_empty() {
            lines.push(format!("{} {}", self.local.hostname, self.local.ip));
        }
        if !self.peer.hostname.is_empty() && !self.peer.ip.is_empty() {
            lines.push(format!("{} {}", self.peer.hostname, self.peer.ip));
        }
        lines
    }
}

fn strip_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (i, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == '#' && !in_quotes {
            return &line[..i];
        }
    }
    line
}

fn unquote(val: &str) -> Result<String, String> {
    if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
        let inner = &val[1..val.len() - 1];
        Ok(inner.replace("\\\"", "\"").replace("\\\\", "\\"))
    } else {
        Ok(val.to_string())
    }
}

fn escape_toml(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn parse_num<T: std::str::FromStr>(val: &str, name: &str, line: usize) -> Result<T, String> {
    val.parse::<T>()
        .map_err(|_| format!("第 {line} 行 {name} 数值无效: {val}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_roundtrip_toml() {
        let cfg = Config {
            local: LocalConfig {
                role: "host".into(),
                hostname: "HZC".into(),
                ip: "192.168.1.5".into(),
            },
            peer: PeerConfig {
                hostname: "WIN-LAPTOP".into(),
                ip: "192.168.1.6".into(),
                mwb_port: 15100,
                mwb_aux_port: 15101,
                localsend_port: 53317,
            },
            watch: WatchConfig {
                probe_interval_secs: 20,
                wake_delay_secs: 5,
                heal_cooldown_secs: 60,
                tcp_timeout_ms: 1000,
                auto_heal: true,
            },
        };
        let serialized = cfg.to_toml_string();
        let parsed = Config::parse_toml(&serialized).expect("should parse generated toml");
        assert_eq!(cfg, parsed);
    }

    #[test]
    fn test_inline_comments() {
        let raw = r#"
            [local]
            role = "laptop" # inline comment
            hostname = "MY-LAPTOP"
            ip = "192.168.1.88"
            [watch]
            auto_heal = false # disabled
        "#;
        let parsed = Config::parse_toml(raw).expect("parse with inline comments");
        assert_eq!(parsed.local.role, "laptop");
        assert_eq!(parsed.local.ip, "192.168.1.88");
        assert!(!parsed.watch.auto_heal);
    }

    #[test]
    fn test_mwb_ip_mapping() {
        let cfg = Config::default();
        let lines = cfg.mwb_ip_mapping_lines();
        assert_eq!(lines.len(), 2);
        assert!(lines[1].contains("192.168.1.6"));
    }
}
