use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::heal::{
    ServiceState, heal_mwb, probe_peer_icmp, probe_tcp_port, query_mwb_service_state,
};
use crate::logger::{log, log_file_path};
use crate::win32::{PowerEvent, is_elevated, spawn_power_listener};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkState {
    Init,
    Online,
    PeerOffline,
    Degraded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthAction {
    None,
    Heal(&'static str),
}

/// Pure state transition logic (unit-testable without OS side effects).
pub fn evaluate_transition(
    prev: LinkState,
    svc_running: bool,
    peer_icmp: bool,
    peer_tcp: bool,
    just_woke: bool,
    auto_heal: bool,
    in_cooldown: bool,
) -> (LinkState, HealthAction) {
    // Healthy case: local service running & peer MWB port accepting connections
    if svc_running && peer_tcp {
        return (LinkState::Online, HealthAction::None);
    }

    // Local service stopped/crashed — always degraded regardless of peer
    if !svc_running {
        let action = if auto_heal && !in_cooldown {
            HealthAction::Heal("本地无界鼠标服务未运行")
        } else {
            HealthAction::None
        };
        return (LinkState::Degraded, action);
    }

    // Peer host is offline on LAN (laptop shut down or away from home): NEVER spam restarts!
    if !peer_icmp {
        return (LinkState::PeerOffline, HealthAction::None);
    }

    // Peer host IS online on LAN (ping succeeds), but MWB TCP port is NOT reachable
    if just_woke {
        let action = if auto_heal && !in_cooldown {
            HealthAction::Heal("系统休眠唤醒后对端在网但 MWB 端口未恢复")
        } else {
            HealthAction::None
        };
        return (LinkState::Degraded, action);
    }

    if prev == LinkState::PeerOffline || prev == LinkState::Online || prev == LinkState::Init {
        let action = if auto_heal && !in_cooldown {
            HealthAction::Heal("对端主机在网但 MWB 端口无响应")
        } else {
            HealthAction::None
        };
        return (LinkState::Degraded, action);
    }

    (LinkState::Degraded, HealthAction::None)
}

pub fn run_watch(cfg: &Config, verbose: bool) -> Result<(), String> {
    log(
        "INFO",
        &format!(
            "desk-bridge watch 启动 | 本机={} ({}) -> 对端={} ({}:{}) | 权限={} | 日志={}",
            cfg.local.hostname,
            cfg.local.ip,
            cfg.peer.hostname,
            cfg.peer.ip,
            cfg.peer.mwb_port,
            if is_elevated() { "管理员" } else { "普通用户" },
            log_file_path().display()
        ),
        verbose,
    );

    if cfg.watch.auto_heal && !is_elevated() {
        log(
            "WARN",
            "当前为普通用户权限，watch 可正常监测状态并写日志，但自动重启 SYSTEM 服务需要管理员权限（建议用 install-autostart 注册）。",
            verbose,
        );
    }

    let power_rx = spawn_power_listener();
    let probe_interval = Duration::from_secs(cfg.watch.probe_interval_secs.max(5));
    let wake_delay = Duration::from_secs(cfg.watch.wake_delay_secs);
    let cooldown = Duration::from_secs(cfg.watch.heal_cooldown_secs);

    let mut state = LinkState::Init;
    let mut last_heal: Option<Instant> = None;

    // Immediate startup evaluation
    run_probe_cycle(cfg, &mut state, &mut last_heal, cooldown, false, verbose);

    loop {
        match power_rx.recv_timeout(probe_interval) {
            Ok(PowerEvent::Suspend) => {
                log("POWER", "检测到系统即将进入睡眠/休眠 (PBT_APMSUSPEND)", verbose);
            }
            Ok(PowerEvent::ResumeAutomatic | PowerEvent::ResumeSuspend) => {
                log(
                    "POWER",
                    &format!(
                        "检测到系统唤醒 (WM_POWERBROADCAST)，等待 {}s 让 Wi-Fi/网卡重连...",
                        cfg.watch.wake_delay_secs
                    ),
                    verbose,
                );
                std::thread::sleep(wake_delay);
                run_probe_cycle(cfg, &mut state, &mut last_heal, cooldown, true, verbose);
            }
            Err(RecvTimeoutError::Timeout) => {
                run_probe_cycle(cfg, &mut state, &mut last_heal, cooldown, false, verbose);
            }
            Err(RecvTimeoutError::Disconnected) => {
                log("WARN", "Win32 电源事件监听线程意外退出，继续以周期模式运行。", verbose);
                std::thread::sleep(probe_interval);
                run_probe_cycle(cfg, &mut state, &mut last_heal, cooldown, false, verbose);
            }
        }
    }
}

fn run_probe_cycle(
    cfg: &Config,
    state: &mut LinkState,
    last_heal: &mut Option<Instant>,
    cooldown: Duration,
    just_woke: bool,
    verbose: bool,
) {
    let svc_state = query_mwb_service_state();
    let svc_running = svc_state == ServiceState::Running;
    let peer_tcp = probe_tcp_port(&cfg.peer.ip, cfg.peer.mwb_port, cfg.watch.tcp_timeout_ms);
    let peer_icmp = if peer_tcp {
        true
    } else {
        probe_peer_icmp(&cfg.peer.ip)
    };

    let in_cooldown = last_heal
        .map(|t| t.elapsed() < cooldown)
        .unwrap_or(false);

    let (next_state, action) = evaluate_transition(
        *state,
        svc_running,
        peer_icmp,
        peer_tcp,
        just_woke,
        cfg.watch.auto_heal,
        in_cooldown,
    );

    if next_state != *state || just_woke {
        log(
            "STATE",
            &format!(
                "状态切换: {:?} -> {:?} (svc={:?}, icmp={}, tcp={})",
                *state, next_state, svc_state, peer_icmp, peer_tcp
            ),
            verbose,
        );
        *state = next_state;
    }

    if let HealthAction::Heal(reason) = action {
        log("HEAL", &format!("触发自愈原因: {reason}"), verbose);
        *last_heal = Some(Instant::now());
        if let Err(err) = heal_mwb(cfg, verbose) {
            log("ERROR", &format!("自愈执行未完成: {err}"), verbose);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_never_heals_when_peer_offline_and_local_service_healthy() {
        let (next, action) =
            evaluate_transition(LinkState::Online, true, false, false, false, true, false);
        assert_eq!(next, LinkState::PeerOffline);
        assert_eq!(action, HealthAction::None);
    }

    #[test]
    fn test_heals_on_wake_when_peer_online_but_mwb_port_down() {
        let (next, action) =
            evaluate_transition(LinkState::Online, true, true, false, true, true, false);
        assert_eq!(next, LinkState::Degraded);
        assert!(matches!(action, HealthAction::Heal(_)));
    }

    #[test]
    fn test_respects_cooldown() {
        let (next, action) =
            evaluate_transition(LinkState::Online, true, true, false, true, true, true);
        assert_eq!(next, LinkState::Degraded);
        assert_eq!(action, HealthAction::None);
    }

    #[test]
    fn test_healthy_transition_to_online() {
        let (next, action) =
            evaluate_transition(LinkState::Degraded, true, true, true, false, true, false);
        assert_eq!(next, LinkState::Online);
        assert_eq!(action, HealthAction::None);
    }
}
