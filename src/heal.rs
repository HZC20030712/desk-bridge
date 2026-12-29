use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use crate::config::Config;
use crate::logger::log;
use crate::win32::{is_elevated, run_hidden, run_powershell};

pub const MWB_SERVICE_NAME: &str = "PowerToys.MouseWithoutBordersService";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceState {
    Running,
    Stopped,
    NotInstalled,
    Other(String),
}

pub fn query_mwb_service_state() -> ServiceState {
    let script = format!(
        "$s = Get-Service -Name '{}' -ErrorAction SilentlyContinue; if ($null -eq $s) {{ 'NOT_INSTALLED' }} else {{ $s.Status.ToString() }}",
        MWB_SERVICE_NAME
    );
    match run_powershell(&script) {
        Ok((true, stdout, _)) => match stdout.trim() {
            "Running" => ServiceState::Running,
            "Stopped" => ServiceState::Stopped,
            "NOT_INSTALLED" => ServiceState::NotInstalled,
            other => ServiceState::Other(other.to_string()),
        },
        _ => ServiceState::Other("Unknown".to_string()),
    }
}

pub fn is_mwb_process_running() -> bool {
    let script = "if (Get-Process -Name 'PowerToys.MouseWithoutBorders' -ErrorAction SilentlyContinue) { '1' } else { '0' }";
    matches!(run_powershell(script), Ok((true, out, _)) if out.trim() == "1")
}

/// Fast TCP probe to check if peer's MWB port is accepting connections.
pub fn probe_tcp_port(ip: &str, port: u16, timeout_ms: u64) -> bool {
    let addr_str = format!("{ip}:{port}");
    let Ok(addr) = addr_str.parse::<SocketAddr>() else {
        return false;
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms)).is_ok()
}

/// Check if peer host is online on LAN via single fast ICMP ping (1 packet, 800ms timeout).
pub fn probe_peer_icmp(ip: &str) -> bool {
    match run_hidden("ping.exe", &["-n", "1", "-w", "800", ip]) {
        Ok(out) => out.status.success(),
        Err(_) => false,
    }
}

/// Execute atomic recovery of PowerToys Mouse Without Borders Service & helper.
pub fn heal_mwb(cfg: &Config, echo: bool) -> Result<(), String> {
    log("HEAL", "开始执行无界鼠标自愈管线...", echo);

    let state = query_mwb_service_state();
    match state {
        ServiceState::NotInstalled => {
            let msg = format!(
                "未检测到系统服务 `{MWB_SERVICE_NAME}`。请先在 PowerToys -> 无界鼠标中开启「使用服务（Use Service）」后再启用自愈。"
            );
            log("WARN", &msg, echo);
            return Err(msg);
        }
        _ => {
            if !is_elevated() {
                let msg = "当前非管理员权限，无法重启系统服务。请以管理员身份运行或通过 `desk-bridge install-autostart` 注册高权限自启任务。".to_string();
                log("WARN", &msg, echo);
                return Err(msg);
            }
        }
    }

    // Smooth restart of PowerToys.MouseWithoutBordersService without flashing console windows
    let script = format!(
        "Restart-Service -Name '{}' -Force -ErrorAction Stop",
        MWB_SERVICE_NAME
    );
    let (ok, _, stderr) = run_powershell(&script)?;
    if !ok {
        let msg = format!("重启服务 `{MWB_SERVICE_NAME}` 失败: {stderr}");
        log("ERROR", &msg, echo);
        return Err(msg);
    }

    std::thread::sleep(Duration::from_millis(1200));

    let post_state = query_mwb_service_state();
    let tcp_ok = probe_tcp_port(&cfg.peer.ip, cfg.peer.mwb_port, cfg.watch.tcp_timeout_ms);
    log(
        "HEAL",
        &format!(
            "服务重启完成 (当前状态: {:?}, 对端 {}:{} 连通: {})",
            post_state, cfg.peer.ip, cfg.peer.mwb_port, tcp_ok
        ),
        echo,
    );
    Ok(())
}
