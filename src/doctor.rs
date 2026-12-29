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
            .unwrap_or_else(|| "未找到 desk-bridge.toml（使用内置默认参数，建议先运行 init）".into())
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
            parts.push(format!("运行中进程: {}", legacy.running_processes.join(", ")));
        }
        if legacy.autorun_present {
            parts.push("存在注册表自启项: HKCU\\...\\Run\\CS Dispatch".to_string());
        }
        if legacy.usb_cable_connected {
            parts.push("USB 互拷线 (VID_0EA0&PID_2213) 仍处于连接状态".to_string());
        }
        parts.push("建议: 切换完成后拔线并运行 `desk-bridge cleanup-legacy` 避免双全局钩子打架。".to_string());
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
            &format!("`{MWB_SERVICE_NAME}` 运行中，但未检测到 `PowerToys.MouseWithoutBorders` 进程。请确认 PowerToys 中已启用无界鼠标开关。"),
        ),
        (_, ServiceState::NotInstalled, _) => report(
            Level::Warn,
            "2. PowerToys 与无界鼠标服务",
            "已安装 PowerToys，但尚未开启「使用服务（Use Service）」。\n建议: 以管理员打开 PowerToys -> 无界鼠标 -> 开启「使用服务」，避免锁屏和 UAC 弹窗卡死鼠标。",
        ),
        (_, other, _) => report(
            Level::Fail,
            "2. PowerToys 与无界鼠标服务",
            &format!("服务 `{MWB_SERVICE_NAME}` 当前状态异常: {other:?}。\n建议: 管理员运行 `desk-bridge heal` 尝试恢复。"),
        ),
    }

    // 3. Username space hazard check (MWB Service mode bug)
    let userprofile = std::env::var("USERPROFILE").unwrap_or_default();
    if userprofile.contains(' ') {
        report(
            Level::Warn,
            "3. Windows 用户目录空格隐患（MWB 服务模式已知坑）",
            &format!("检测到用户目录 `{userprofile}` 包含空格，可能触发 PowerToys Service 模式读取密钥异常。"),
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
    let (fw_ok, huorong_running) = check_firewall_and_huorong(cfg);
    match (fw_ok, huorong_running) {
        (true, false) => report(
            Level::Pass,
            "5. 防火墙与安全软件放行状态",
            "已检测到 `desk-bridge` 防火墙放行规则，未检测到第三方拦截软件。",
        ),
        (true, true) => report(
            Level::Warn,
            "5. 防火墙与安全软件放行状态",
            "Windows 防火墙规则已就绪；但检测到「火绒安全 (HipsTray)」运行中。\n提醒: 若首次配对失败，请在火绒 -> 访问控制/联网控制中放行 PowerToys.MouseWithoutBorders*。",
        ),
        (false, true) => report(
            Level::Warn,
            "5. 防火墙与安全软件放行状态",
            "尚未写入 `desk-bridge` 防火墙放行规则，且检测到「火绒安全」运行中。\n建议: 管理员运行 `desk-bridge harden` 放行端口，并在火绒中信任无界鼠标进程。",
        ),
        (false, false) => report(
            Level::Warn,
            "5. 防火墙与安全软件放行状态",
            "尚未配置 `desk-bridge` 专用 Windows 防火墙放行规则。\n建议: 管理员运行 `desk-bridge harden` 自动放行 TCP 15100/15101/53317。",
        ),
    }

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
                    let has_peer_ip = content.contains(&cfg.peer.ip);
                    let use_service_true = content.contains("\"UseService\":{\"value\":true}")
                        || content.contains("\"UseService\": {\"value\": true}");
                    if has_peer_ip {
                        report(
                            Level::Pass,
                            "7. 无界鼠标配置与静态 IP 映射 (Name2IP)",
                            &format!(
                                "已找到配置文件且 Name2IP 包含对端 IP `{}`（UseService: {}）。",
                                cfg.peer.ip,
                                if use_service_true { "已开启" } else { "未开启，请在 PowerToys 中勾选「使用服务」" }
                            ),
                        );
                    } else {
                        report(
                            Level::Warn,
                            "7. 无界鼠标配置与静态 IP 映射 (Name2IP)",
                            &format!(
                                "MWB 配置文件的 Name2IP 中尚未包含对端静态 IP `{}`（UseService: {}）。\n建议: 运行 `desk-bridge harden` 自动写入 `Name2IP`。",
                                cfg.peer.ip,
                                if use_service_true { "已开启" } else { "未开启" }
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
    paths.iter().any(|p| !p.as_os_str().is_empty() && p.exists())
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

fn check_firewall_and_huorong(cfg: &Config) -> (bool, bool) {
    let script = format!(
        r#"
$fw = Get-NetFirewallRule -DisplayName 'DeskBridge-*' -ErrorAction SilentlyContinue | Select-Object -First 1
$hr = Get-Process -Name 'HipsTray','HipsDaemon' -ErrorAction SilentlyContinue | Select-Object -First 1
Write-Output ("FW=" + $(if ($fw) {{ '1' }} else {{ '0' }}))
Write-Output ("HR=" + $(if ($hr) {{ '1' }} else {{ '0' }}))
Write-Output ("PORT={}")
"#,
        cfg.peer.mwb_port
    );
    let mut fw_ok = false;
    let mut hr_on = false;
    if let Ok((true, stdout, _)) = run_powershell(&script) {
        for line in stdout.lines() {
            if line.trim() == "FW=1" {
                fw_ok = true;
            } else if line.trim() == "HR=1" {
                hr_on = true;
            }
        }
    }
    (fw_ok, hr_on)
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
