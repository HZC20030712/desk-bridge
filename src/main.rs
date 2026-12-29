mod config;
mod doctor;
mod harden;
mod heal;
mod legacy;
mod logger;
mod watch;
mod win32;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::config::Config;
use crate::win32::run_powershell;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print_help();
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("desk-bridge {VERSION}");
        return ExitCode::SUCCESS;
    }

    let cmd = args[0].as_str();
    let explicit_cfg = parse_flag_value(&args[1..], "--config").map(PathBuf::from);
    let dry_run = args[1..].iter().any(|a| a == "--dry-run");
    let verbose = args[1..].iter().any(|a| a == "--verbose" || a == "-v");

    let result = match cmd {
        "init" => cmd_init(explicit_cfg.as_deref()),
        "doctor" => {
            let (cfg, path) = Config::load_or_default(explicit_cfg.as_deref());
            doctor::run_doctor(&cfg, path.as_ref());
            Ok(())
        }
        "harden" => {
            let (cfg, _) = Config::load_or_default(explicit_cfg.as_deref());
            harden::run_harden(&cfg)
        }
        "cleanup-legacy" => legacy::cleanup_legacy_oti(dry_run),
        "heal" => {
            let (cfg, _) = Config::load_or_default(explicit_cfg.as_deref());
            heal::heal_mwb(&cfg, true)
        }
        "watch" => {
            let (cfg, _) = Config::load_or_default(explicit_cfg.as_deref());
            watch::run_watch(&cfg, verbose)
        }
        "install-autostart" => {
            let (_, path) = Config::load_or_default(explicit_cfg.as_deref());
            harden::install_autostart(path.as_deref())
        }
        "uninstall-autostart" => harden::uninstall_autostart(),
        other => Err(format!(
            "未知子命令 `{other}`。运行 `desk-bridge --help` 查看全部命令。"
        )),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[ERROR] {err}");
            ExitCode::FAILURE
        }
    }
}

fn parse_flag_value(args: &[String], flag: &str) -> Option<String> {
    for i in 0..args.len() {
        if args[i] == flag {
            return args.get(i + 1).cloned();
        }
        if let Some(rest) = args[i].strip_prefix(&format!("{flag}=")) {
            return Some(rest.to_string());
        }
    }
    None
}

fn cmd_init(explicit: Option<&std::path::Path>) -> Result<(), String> {
    let target = explicit
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("desk-bridge.toml"));

    if target.exists() {
        println!(
            "[SKIP] 配置文件 {} 已存在，未覆盖。如需重新生成请先删除或备份。",
            target.display()
        );
        return Ok(());
    }

    let mut cfg = Config::default();
    if let Some(detected_ip) = detect_primary_lan_ip() {
        cfg.local.ip = detected_ip;
    }

    fs::write(&target, cfg.to_toml_string())
        .map_err(|e| format!("写入 {} 失败: {e}", target.display()))?;

    println!("[OK] 已生成本地配置文件: {}", target.display());
    println!("     已自动探测本机: {} ({})", cfg.local.hostname, cfg.local.ip);
    println!("     下一步: 请打开该文件将 `[peer]` 的 hostname 与 ip 修改为你笔记本的实际值，然后运行 `desk-bridge doctor`。");
    Ok(())
}

fn detect_primary_lan_ip() -> Option<String> {
    let script = r#"
Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue |
  Where-Object {
    $_.InterfaceAlias -notmatch 'Loopback|vEthernet|WSL|Meta|Clash|cfw|Wintun|Tailscale|ZeroTier' -and
    $_.IPAddress -match '^(192\.168\.|10\.|172\.(1[6-9]|2[0-9]|3[0-1])\.)'
  } |
  Sort-Object InterfaceMetric |
  Select-Object -First 1 -ExpandProperty IPAddress
"#;
    match run_powershell(script) {
        Ok((true, stdout, _)) => {
            let ip = stdout.trim();
            if ip.is_empty() {
                None
            } else {
                Some(ip.to_string())
            }
        }
        _ => None,
    }
}

fn print_help() {
    println!(
        "\
desk-bridge {VERSION} — 双 Windows 局域网无感融合控制面与唤醒自愈守护进程

用法:
  desk-bridge <COMMAND> [OPTIONS]

命令:
  init                  自动探测本机局域网信息并生成 desk-bridge.toml
  doctor                执行 8 维深度体检（旧互拷线冲突/服务/TUN 网卡/火绒/防火墙/网卡省电/对端连通）
  harden                [需管理员] 一键加固（防火墙放行 + 禁网卡节能 + 写入 MWB 静态 IP 映射）
  cleanup-legacy        安全停止旧 OTi MacKMLink 进程并备份移除注册表自启项（支持 --dry-run）
  heal                  [需管理员] 手动触发一次毫秒级无感服务自愈
  watch                 启动超轻量后台常驻守护进程（监听 Win32 WM_POWERBROADCAST 唤醒 + 智能心跳）
  install-autostart     [需管理员] 注册 Windows 计划任务，登录时自动静默运行 watch
  uninstall-autostart   [需管理员] 卸载自启计划任务

选项:
  --config <PATH>       指定配置文件路径（默认自动查找当前目录 / 程序目录 / %LOCALAPPDATA%\\desk-bridge）
  --dry-run             仅用于 cleanup-legacy，演练模式不执行实际修改
  -v, --verbose         用于 watch，在前台打印实时状态与事件日志
  -h, --help            显示此帮助信息
  -V, --version         显示版本号"
    );
}
