use std::fs;
use std::path::PathBuf;

use crate::config::Config;
use crate::heal::{
    MWB_SERVICE_NAME, ServiceState, is_mwb_process_running, probe_peer_icmp, probe_tcp_port,
    query_mwb_service_state,
};
use crate::legacy::detect_legacy_oti;
use crate::win32::{is_elevated, run_powershell};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Pass,
    Warn,
    Fail,
}

impl Level {
    fn tag(self) -> &'static str {
        match self {
            Level::Pass => "[PASS]",
            Level::Warn => "[WARN]",
            Level::Fail => "[FAIL]",
        }
    }
}

pub fn mwb_settings_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| {
        PathBuf::from(d)
            .join("Microsoft")
            .join("PowerToys")
            .join("MouseWithoutBorders")
            .join("settings.json")
    })
}

pub fn run_doctor(cfg: &Config, cfg_path: Option<&PathBuf>) {
    println!("============================================================");
    println!("  desk-bridge 系统与局域网 KVM 8 维深度体检 (doctor)");
    println!("============================================================");
    println!(
        "当前权限: {} | 配置文件: {}",
        if is_elevated() {
            "管理员 (Elevated)"
        } else {
            "普通用户"
        },
        cfg_path
            .map(|p| p.display().to_string())
            .unwrap_or_else(
                || "未找到 desk-bridge.toml（使用内置默认参数，建议先运行 init）".into()
            )
    );
    println!();

    let mut pass = 0usize;
    let mut warn = 0usize;
    let mut fail = 0usize;

    let mut report = |level: Level, title: &str, detail: &str| {
        match level {
            Level::Pass => pass += 1,
            Level::Warn => warn += 1,
            Level::Fail => fail += 1,
        }
        println!("{} {}", level.tag(), title);
        for line in detail.lines() {
            println!("       {line}");
        }
    };

    // 1. Legacy OTi MacKMLink conflict check
    let legacy = detect_legacy_oti();
    if legacy.has_any_conflict() {
        let mut parts = Vec::new();
        if !legacy.running_processes.is_empty() {
            parts.push(format!(
                "运行中进程: {}",
                legacy.running_processes.join(", ")
            ));
        }
        if legacy.autorun_present {
            parts.push("存在注册表自启项: HKCU\\...\\Run\\CS Dispatch".to_string());
        }
        if legacy.usb_cable_connected {
            parts.push("USB 互拷线 (VID_0EA0&PID_2213) 仍处于连接状态".to_string());
        }
        parts.push(
            "建议: 切换完成后拔线并运行 `desk-bridge cleanup-legacy` 避免双全局钩子打架。"
                .to_string(),
        );
        report(
            Level::Warn,
            "1. 旧互拷线 (OTi MacKMLink) 冲突检测",
            &parts.join("\n"),
        );
    } else {
        report(
            Level::Pass,
            "1. 旧互拷线 (OTi MacKMLink) 冲突检测",
            "未检测到旧互拷线进程、自启项或物理设备冲突。",
        );
    }

    // 2. PowerToys & Mouse Without Borders Service check
    let svc = query_mwb_service_state();
    let proc_running = is_mwb_process_running();
    let pt_installed = check_powertoys_installed();
    match (&pt_installed, &svc, proc_running) {
        (false, ServiceState::NotInstalled, false) => report(
            Level::Fail,
            "2. PowerToys 与无界鼠标服务",
            "尚未安装 Microsoft PowerToys。\n建议: 运行 `winget install --id Microsoft.PowerToys -e` 安装后开启「无界鼠标 -> 使用服务」。",
        ),
        (_, ServiceState::Running, true) => report(
            Level::Pass,
            "2. PowerToys 与无界鼠标服务",
            &format!("`{MWB_SERVICE_NAME}` 运行中，且前端进程活跃（已具备锁屏/UAC 穿透能力）。"),
        ),
        (_, ServiceState::Running, false) => report(
            Level::Warn,
            "2. PowerToys 与无界鼠标服务",
            &format!(
                "`{MWB_SERVICE_NAME}` 运行中，但未检测到 `PowerToys.MouseWithoutBorders` 进程。请确认 PowerToys 中已启用无界鼠标开关。"
            ),
        ),
        (_, ServiceState::NotInstalled, true) => report(
            Level::Pass,
            "2. PowerToys 与无界鼠标",
            "无界鼠标桌面进程运行中，未检测到可选系统服务。配对与跨屏仍需确认。",
        ),
        (_, ServiceState::NotInstalled, false) => report(
            Level::Warn,
            "2. PowerToys 与无界鼠标服务",
            "已安装 PowerToys，但尚未开启「使用服务（Use Service）」。\n建议: 以管理员打开 PowerToys -> 无界鼠标 -> 开启「使用服务」，避免锁屏和 UAC 弹窗卡死鼠标。",
        ),
        (_, other, _) => report(
            Level::Fail,
            "2. PowerToys 与无界鼠标服务",
            &format!(
                "服务 `{MWB_SERVICE_NAME}` 当前状态异常: {other:?}。\n建议: 管理员运行 `desk-bridge heal` 尝试恢复。"
            ),
        ),
    }

    // 3. Username space hazard check (MWB Service mode bug)
    let userprofile = std::env::var("USERPROFILE").unwrap_or_default();
    if userprofile.contains(' ') {
        report(
            Level::Warn,
            "3. Windows 用户目录空格隐患（MWB 服务模式已知坑）",
            &format!(
                "检测到用户目录 `{userprofile}` 包含空格，可能触发 PowerToys Service 模式读取密钥异常。"
            ),
        );
    } else {
        report(
            Level::Pass,
            "3. Windows 用户目录空格隐患",
            &format!("用户目录 `{userprofile}` 无空格，完全兼容 SYSTEM 服务模式。"),
        );
    }

    // 4. Virtual / TUN proxy adapter detection (Clash / Meta / cfw-tap / Wintun)
    let tun_adapters = detect_virtual_tun_adapters();
    if tun_adapters.is_empty() {
        report(
            Level::Pass,
            "4. 虚拟网卡 / 代理 TUN 劫持风险检测",
            "未检测到活跃的代理 TUN 虚拟网卡。",
        );
    } else {
        report(
            Level::Warn,
            "4. 虚拟网卡 / 代理 TUN 劫持风险检测",
            &format!(
                "检测到活跃虚拟网卡: {}。\n提醒: 请确保代理配置已放行局域网段 (192.168.0.0/16 DIRECT)，并务必配置 MWB 静态 `IP Mapping` 绕过广播发现。",
                tun_adapters.join(", ")
            ),
        );
    }

    // 5. Firewall & Huorong security software check
    let (fw, hr, profile) = check_firewall_and_huorong(cfg);
    let note = if hr {
        " 检测到火绒，请另查第三方拦截策略。"
    } else {
        ""
    };
    report(
        if fw == Firewall::Match && !hr {
            Level::Pass
        } else {
            Level::Warn
        },
        "5. 防火墙与安全软件放行状态",
        &format!(
            "网卡类别 {profile}，MWB 入站规则{}。仅检查规则条件，未验证端到端通行。{note}",
            fw.label()
        ),
    );

    // 6. NIC power-saving status
    let power_saving_nics = detect_power_saving_nics();
    if power_saving_nics.is_empty() {
        report(
            Level::Pass,
            "6. 物理网卡节能休眠策略",
            "活跃物理网卡未开启节能自动关闭（或不支持该选项）。",
        );
    } else {
        report(
            Level::Warn,
            "6. 物理网卡节能休眠策略",
            &format!(
                "以下活跃网卡仍开启了「允许计算机关闭此设备以节约电源」:\n  - {}\n建议: 管理员运行 `desk-bridge harden` 一键关闭，杜绝休眠断联。",
                power_saving_nics.join("\n  - ")
            ),
        );
    }

    // 7. MWB settings.json & IP Mapping check
    if let Some(settings_path) = mwb_settings_path() {
        if settings_path.exists() {
            match fs::read_to_string(&settings_path) {
                Ok(content) => {
                    let parsed = inspect_mwb_settings(&content, &cfg.peer.ip);
                    let svc_note = match parsed.use_service {
                        Some(true) => "已开启",
                        Some(false) => "未开启，请在 PowerToys 中勾选「使用服务」",
                        None => "未知（settings.json 未解析到 UseService）",
                    };
                    if parsed.name2ip_has_peer {
                        report(
                            Level::Pass,
                            "7. 无界鼠标配置与静态 IP 映射 (Name2IP)",
                            &format!(
                                "已找到配置文件且 Name2IP 包含对端 IP `{}`（UseService: {svc_note}）。",
                                cfg.peer.ip
                            ),
                        );
                    } else {
                        report(
                            Level::Warn,
                            "7. 无界鼠标配置与静态 IP 映射 (Name2IP)",
                            &format!(
                                "MWB 配置文件的 Name2IP 中尚未包含对端静态 IP `{}`（UseService: {svc_note}）。\n建议: 运行 `desk-bridge harden` 自动写入 `Name2IP`。",
                                cfg.peer.ip
                            ),
                        );
                    }
                }
                Err(e) => report(
                    Level::Warn,
                    "7. 无界鼠标配置与静态 IP 映射",
                    &format!("无法读取 {}: {e}", settings_path.display()),
                ),
            }
        } else {
            report(
                Level::Warn,
                "7. 无界鼠标配置与静态 IP 映射",
                &format!(
                    "未找到 {}（安装并首次开启 PowerToys 无界鼠标后会自动生成）。",
                    settings_path.display()
                ),
            );
        }
    }

    // 8. Peer LAN reachability & MWB port check
    let icmp_ok = probe_peer_icmp(&cfg.peer.ip);
    let tcp_ok = probe_tcp_port(&cfg.peer.ip, cfg.peer.mwb_port, cfg.watch.tcp_timeout_ms);
    match (icmp_ok, tcp_ok) {
        (true, true) => report(
            Level::Pass,
            "8. 对端局域网连通性与端口探测",
            &format!(
                "对端 {} ({}) ICMP 在线，且无界鼠标端口 TCP {} 响应正常！",
                cfg.peer.hostname, cfg.peer.ip, cfg.peer.mwb_port
            ),
        ),
        (true, false) => report(
            Level::Warn,
            "8. 对端局域网连通性与端口探测",
            &format!(
                "对端 {} ({}) 网络可达（Ping 通），但 TCP {} 端口未响应。\n排查: 请确认笔记本端已开启 PowerToys 无界鼠标且防火墙已放行 {} 端口。",
                cfg.peer.hostname, cfg.peer.ip, cfg.peer.mwb_port, cfg.peer.mwb_port
            ),
        ),
        (false, true) => report(
            Level::Pass,
            "8. 对端局域网连通性与端口探测",
            &format!(
                "对端 {} ({}) 禁 Ping 但无界鼠标端口 TCP {} 正常连通！",
                cfg.peer.hostname, cfg.peer.ip, cfg.peer.mwb_port
            ),
        ),
        (false, false) => report(
            Level::Warn,
            "8. 对端局域网连通性与端口探测",
            &format!(
                "对端 {} ({}) 当前离线或 IP 未更新（Ping 与 TCP {} 均超时）。\n若笔记本未开机此项为正常；若已开机请核对 `desk-bridge.toml` 中 `[peer].ip`。",
                cfg.peer.hostname, cfg.peer.ip, cfg.peer.mwb_port
            ),
        ),
    }

    println!();
    println!("------------------------------------------------------------");
    println!("体检汇总: PASS={pass} | WARN={warn} | FAIL={fail}");
    println!("------------------------------------------------------------");
}

fn check_powertoys_installed() -> bool {
    let paths = [
        PathBuf::from(r"C:\Program Files\PowerToys\PowerToys.exe"),
        std::env::var_os("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join("PowerToys").join("PowerToys.exe"))
            .unwrap_or_default(),
    ];
    paths
        .iter()
        .any(|p| !p.as_os_str().is_empty() && p.exists())
}

fn detect_virtual_tun_adapters() -> Vec<String> {
    let script = r#"
Get-NetAdapter -ErrorAction SilentlyContinue |
  Where-Object { $_.Status -eq 'Up' -and ($_.Name -match 'Meta|Clash|cfw|Wintun|Tailscale|ZeroTier|WireGuard|TAP' -or $_.InterfaceDescription -match 'Meta|Wintun|TAP-Windows|WireGuard|Tailscale') } |
  ForEach-Object { "$($_.Name) ($($_.InterfaceDescription))" }
"#;
    match run_powershell(script) {
        Ok((true, stdout, _)) => stdout
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, PartialOrd, Ord)]
enum Firewall {
    Unknown,
    Missing,
    Disabled,
    PolicyMismatch,
    ProfileMismatch,
    PortMismatch,
    Match,
}

impl Firewall {
    fn label(self) -> &'static str {
        match self {
            Self::Unknown => "查询失败或网络类别未知",
            Self::Missing => "缺失",
            Self::Disabled => "未启用",
            Self::PolicyMismatch => "方向或操作不匹配",
            Self::ProfileMismatch => "不适用当前网络类别",
            Self::PortMismatch => "协议或端口不匹配",
            Self::Match => "条件匹配",
        }
    }
}

fn assess_rule(line: &str, profile: &str, ports: [u16; 2]) -> Firewall {
    let fields = line.split('|').collect::<Vec<_>>();
    let [enabled, direction, action, profiles, protocol, local] = fields.as_slice() else {
        return Firewall::Unknown;
    };
    if *enabled != "True" {
        return Firewall::Disabled;
    }
    if *direction != "Inbound" || *action != "Allow" {
        return Firewall::PolicyMismatch;
    }
    if !profiles
        .split(',')
        .any(|v| matches!(v.trim(), "Any") || v.trim() == profile)
    {
        return Firewall::ProfileMismatch;
    }
    let covers = |port| {
        local.split(',').any(|v| {
        let v=v.trim();
        if let Some((lo,hi)) = v.split_once('-') {
            return matches!((lo.parse::<u16>(),hi.parse::<u16>()),(Ok(l),Ok(h)) if l <= port && port <= h);
        }
        v=="Any" || v.parse::<u16>()==Ok(port)
    })
    };
    if !matches!(*protocol, "TCP" | "6" | "Any" | "256") || !ports.into_iter().all(covers) {
        return Firewall::PortMismatch;
    }
    Firewall::Match
}

fn firewall_status(raw: &str, ports: [u16; 2]) -> (Firewall, &str) {
    let profile = match raw.lines().find_map(|l| l.strip_prefix("NET=")) {
        Some("DomainAuthenticated") => "Domain",
        Some(p @ ("Private" | "Public")) => p,
        _ => return (Firewall::Unknown, "未知"),
    };
    if !raw.lines().any(|l| l == "DONE") {
        return (Firewall::Unknown, profile);
    }
    // Among duplicate managed rules, report the one satisfying the most checks.
    let status = raw
        .lines()
        .filter_map(|l| l.strip_prefix("RULE="))
        .map(|l| assess_rule(l, profile, ports))
        .max()
        .unwrap_or(Firewall::Missing);
    (status, profile)
}

fn check_firewall_and_huorong(cfg: &Config) -> (Firewall, bool, String) {
    let script = r#"
if (Get-Process -Name 'HipsTray','HipsDaemon' -ErrorAction SilentlyContinue) { 'HR=1' }
try {
    $nic = @(Get-NetIPAddress -IPAddress '__IP__' -AddressFamily IPv4 -ErrorAction Stop)
    if ($nic.Count -ne 1) { return }
    $net = @(Get-NetConnectionProfile -InterfaceIndex $nic[0].InterfaceIndex -ErrorAction Stop)
    if ($net.Count -ne 1) { return }
    'NET=' + $net[0].NetworkCategory
    $rules = Get-NetFirewallRule -PolicyStore ActiveStore -ErrorAction Stop | Where-Object DisplayName -eq 'DeskBridge-MWB-TCP'
    foreach ($r in $rules) {
        $f = Get-NetFirewallPortFilter -AssociatedNetFirewallRule $r -ErrorAction Stop
        if (!$f) { return }
        'RULE=' + (@($r.Enabled,$r.Direction,$r.Action,$r.Profile,$f.Protocol,($f.LocalPort -join ',')) -join '|')
    }
    'DONE'
} catch { 'ERROR' }
"#.replace("__IP__", &cfg.local.ip.parse::<std::net::Ipv4Addr>().expect("validated IPv4").to_string());
    let Ok((true, raw, _)) = run_powershell(&script) else {
        return (Firewall::Unknown, false, "未知".into());
    };
    let (fw, profile) = firewall_status(&raw, [cfg.peer.mwb_port, cfg.peer.mwb_aux_port]);
    (fw, raw.lines().any(|l| l == "HR=1"), profile.to_owned())
}

#[derive(Debug, PartialEq, Eq)]
struct MwbSettingsInspect {
    use_service: Option<bool>,
    name2ip_has_peer: bool,
}

/// Extract a PowerToys `{ "Key": { "value": ... } }` field value slice cleanly across
/// both compact and multi-line pretty-printed JSON without external dependencies.
fn extract_mwb_property_raw<'a>(json: &'a str, prop_name: &str) -> Option<&'a str> {
    let clean = json.trim_start_matches('\u{feff}');
    let needle = format!("\"{prop_name}\"");
    let mut search = clean;

    while let Some(pos) = search.find(&needle) {
        let after_key = search[pos + needle.len()..].trim_start();
        if let Some(after_colon) = after_key.strip_prefix(':') {
            let after_colon = after_colon.trim_start();
            if let Some(after_brace) = after_colon.strip_prefix('{') {
                // Find the matching closing brace for this flat `{ "value": ... }` object
                let mut depth = 1usize;
                let mut in_str = false;
                let mut esc = false;
                let mut end_idx = None;
                for (i, ch) in after_brace.char_indices() {
                    if in_str {
                        if esc {
                            esc = false;
                        } else if ch == '\\' {
                            esc = true;
                        } else if ch == '"' {
                            in_str = false;
                        }
                        continue;
                    }
                    match ch {
                        '"' => in_str = true,
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                end_idx = Some(i);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let obj_body = &after_brace[..end_idx?];
                let val_pos = obj_body.find("\"value\"")?;
                let after_val_key = obj_body[val_pos + "\"value\"".len()..].trim_start();
                let raw_val = after_val_key.strip_prefix(':')?.trim_start();
                return Some(raw_val);
            }
        }
        search = &search[pos + needle.len()..];
    }
    None
}

fn parse_json_string_prefix(raw: &str) -> Option<String> {
    let mut chars = raw.chars();
    if chars.next()? != '"' {
        return None;
    }
    let mut out = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

fn inspect_mwb_settings(json: &str, peer_ip: &str) -> MwbSettingsInspect {
    let use_service = extract_mwb_property_raw(json, "UseService").and_then(|v| {
        if v.starts_with("true") {
            Some(true)
        } else if v.starts_with("false") {
            Some(false)
        } else {
            None
        }
    });

    let name2ip_has_peer = extract_mwb_property_raw(json, "Name2IP")
        .and_then(parse_json_string_prefix)
        .map(|mapping| {
            mapping
                .lines()
                .any(|line| line.split_whitespace().any(|tok| tok == peer_ip))
        })
        .unwrap_or(false);

    MwbSettingsInspect {
        use_service,
        name2ip_has_peer,
    }
}

fn detect_power_saving_nics() -> Vec<String> {
    let script = r#"
$upNics = Get-NetAdapter -Physical -ErrorAction SilentlyContinue | Where-Object { $_.Status -eq 'Up' }
foreach ($nic in $upNics) {
    $pm = Get-CimInstance -Namespace root\wmi -ClassName MSPower_DeviceEnable -ErrorAction SilentlyContinue |
          Where-Object { $_.InstanceName -like "*$($nic.PnPDeviceID)*" } | Select-Object -First 1
    if ($pm -and $pm.Enable -eq $true) {
        Write-Output "$($nic.Name) ($($nic.InterfaceDescription))"
    }
}
"#;
    match run_powershell(script) {
        Ok((true, stdout, _)) => stdout
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn status(s: &str) -> Firewall {
        firewall_status(s, [15100, 15101]).0
    }
    const OK: &str = "NET=Private\nRULE=True|Inbound|Allow|Domain, Private|TCP|15100,15101\nDONE";

    #[test]
    fn profile_and_interface_must_match() {
        assert_eq!(status(OK), Firewall::Match);
        assert_eq!(
            status(&OK.replace("NET=Private", "NET=Public")),
            Firewall::ProfileMismatch
        );
        assert_eq!(
            status(&OK.replace("NET=Private", "NET=DomainAuthenticated")),
            Firewall::Match
        );
    }

    #[test]
    fn query_failure_is_not_missing() {
        assert_eq!(status("NET=Private\nERROR"), Firewall::Unknown);
        assert_eq!(status("NET=Private\nDONE"), Firewall::Missing);
        assert_eq!(status(&OK.replace("True", "False")), Firewall::Disabled);
    }

    #[test]
    fn checks_direction_action_protocol_and_both_ports() {
        for bad in [
            OK.replace("Inbound", "Outbound"),
            OK.replace("Allow", "Block"),
        ] {
            assert_eq!(status(&bad), Firewall::PolicyMismatch);
        }
        assert_eq!(status(&OK.replace("TCP", "UDP")), Firewall::PortMismatch);
        assert_eq!(status(&OK.replace(",15101", "")), Firewall::PortMismatch);
        assert_eq!(
            status(&OK.replace("15100,15101", "15100-15101")),
            Firewall::Match
        );
    }

    #[test]
    fn parses_multiline_and_compact_mwb_settings_accurately() {
        let pretty = "\u{feff}{\n  \"properties\": {\n    \"UseService\": {\n      \"value\": true\n    },\n    \"Name2IP\": {\n      \"value\": \"HOST-PC 192.168.1.5\\r\\nLAPTOP-WIN 192.168.1.6\"\n    }\n  }\n}";
        assert_eq!(
            inspect_mwb_settings(pretty, "192.168.1.6"),
            MwbSettingsInspect {
                use_service: Some(true),
                name2ip_has_peer: true,
            }
        );

        // Must NOT false-positive on IP prefix (192.168.1.6 vs 192.168.1.60)
        let prefix_trap = r#"{"properties":{"UseService":{"value":false},"Name2IP":{"value":"PC 192.168.1.60"}}}"#;
        assert_eq!(
            inspect_mwb_settings(prefix_trap, "192.168.1.6"),
            MwbSettingsInspect {
                use_service: Some(false),
                name2ip_has_peer: false,
            }
        );

        // Must NOT false-positive when IP appears in an unrelated field
        let wrong_field = r#"{"properties":{"SecurityKey":{"value":"192.168.1.6"},"UseService":{"value":false},"Name2IP":{"value":""}}}"#;
        assert_eq!(
            inspect_mwb_settings(wrong_field, "192.168.1.6"),
            MwbSettingsInspect {
                use_service: Some(false),
                name2ip_has_peer: false,
            }
        );
    }
}
