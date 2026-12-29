use std::fs;
use std::path::Path;

use crate::config::Config;
use crate::doctor::mwb_settings_path;
use crate::win32::{is_elevated, run_powershell};

const TASK_NAME: &str = "DeskBridgeWatchdog";

pub fn run_harden(cfg: &Config) -> Result<(), String> {
    if !is_elevated() {
        return Err(
            "执行底座加固 (`harden`) 需要管理员权限。请右键「以管理员身份运行终端」后再试。"
                .to_string(),
        );
    }

    println!("============================================================");
    println!("  desk-bridge 系统与局域网底座一键加固 (harden)");
    println!("============================================================");

    // 1. Windows Defender Firewall rules (Private LAN profile)
    println!(
        "[1/3] 配置 Windows 防火墙放行规则 (TCP {}/{}, TCP/UDP {})...",
        cfg.peer.mwb_port, cfg.peer.mwb_aux_port, cfg.peer.localsend_port
    );
    let fw_script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$rules = @(
    @{{ Name='DeskBridge-MWB-TCP'; Proto='TCP'; Ports=@('{p1}','{p2}') }},
    @{{ Name='DeskBridge-LocalSend-TCP'; Proto='TCP'; Ports=@('{p3}') }},
    @{{ Name='DeskBridge-LocalSend-UDP'; Proto='UDP'; Ports=@('{p3}') }}
)
foreach ($r in $rules) {{
    Get-NetFirewallRule -DisplayName $r.Name -ErrorAction SilentlyContinue | Remove-NetFirewallRule -ErrorAction SilentlyContinue
    Get-NetFirewallRule -DisplayName ($r.Name + '-Out') -ErrorAction SilentlyContinue | Remove-NetFirewallRule -ErrorAction SilentlyContinue
    New-NetFirewallRule -DisplayName $r.Name -Direction Inbound -Action Allow -Protocol $r.Proto -LocalPort $r.Ports -Profile Private,Domain | Out-Null
    New-NetFirewallRule -DisplayName ($r.Name + '-Out') -Direction Outbound -Action Allow -Protocol $r.Proto -LocalPort $r.Ports -Profile Private,Domain | Out-Null
}}
Write-Output 'FW_OK'
"#,
        p1 = cfg.peer.mwb_port,
        p2 = cfg.peer.mwb_aux_port,
        p3 = cfg.peer.localsend_port
    );
    let (ok, _, stderr) = run_powershell(&fw_script)?;
    if ok {
        println!("      [OK] 防火墙规则已写入（Private/Domain 网络生效）。");
    } else {
        println!("      [WARN] 防火墙规则写入异常: {stderr}");
    }

    // 2. Disable power-saving sleep on active physical network adapters
    println!("[2/3] 关闭活跃物理网卡「允许计算机关闭此设备以节约电源」...");
    let nic_script = r#"
$upNics = Get-NetAdapter -Physical -ErrorAction SilentlyContinue | Where-Object { $_.Status -eq 'Up' }
$changed = 0
foreach ($nic in $upNics) {
    $pm = Get-CimInstance -Namespace root\wmi -ClassName MSPower_DeviceEnable -ErrorAction SilentlyContinue |
          Where-Object { $_.InstanceName -like "*$($nic.PnPDeviceID)*" }
    foreach ($item in $pm) {
        if ($item.Enable -eq $true) {
            $item.Enable = $false
            Set-CimInstance -InputObject $item -ErrorAction SilentlyContinue
            Write-Output "DISABLED=$($nic.Name)"
            $changed++
        }
    }
}
Write-Output "CHANGED=$changed"
"#;
    let (ok, stdout, stderr) = run_powershell(nic_script)?;
    if ok {
        for line in stdout.lines() {
            if let Some(name) = line.strip_prefix("DISABLED=") {
                println!("      [OK] 已禁用网卡省电休眠: {name}");
            } else if line == "CHANGED=0" {
                println!("      [OK] 所有活跃物理网卡已处于防休眠状态，无需更改。");
            }
        }
    } else {
        println!("      [WARN] 网卡省电设置检查失败: {stderr}");
    }

    // 3. Patch PowerToys MouseWithoutBorders settings.json with static IPMapping
    println!("[3/3] 同步静态 IP 映射至 PowerToys 无界鼠标配置...");
    match patch_mwb_ip_mapping(cfg) {
        Ok(msg) => println!("      [OK] {msg}"),
        Err(msg) => println!("      [SKIP/WARN] {msg}"),
    }

    println!("\n加固完成！建议运行 `desk-bridge doctor` 复检全部状态。");
    Ok(())
}

fn patch_mwb_ip_mapping(cfg: &Config) -> Result<String, String> {
    let Some(path) = mwb_settings_path() else {
        return Err("无法解析 %LOCALAPPDATA% 路径。".to_string());
    };
    if !path.exists() {
        return Err(format!(
            "尚未找到 {}（请先安装并首次打开 PowerToys 无界鼠标后重新运行 `desk-bridge harden`）。",
            path.display()
        ));
    }

    let mapping_str = cfg.mwb_ip_mapping_lines().join("\r\n");
    let escaped_path = path.display().to_string().replace('\'', "''");
    let escaped_mapping = mapping_str.replace('\'', "''");

    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$p = '{escaped_path}'
Copy-Item -Path $p -Destination ($p + '.desk-bridge.bak') -Force
$json = Get-Content -Path $p -Raw -Encoding UTF8 | ConvertFrom-Json
if ($null -eq $json.properties) {{
    throw 'settings.json 缺少 properties 字段'
}}
if ($null -eq $json.properties.Name2IP) {{
    $json.properties | Add-Member -NotePropertyName 'Name2IP' -NotePropertyValue ([PSCustomObject]@{{ value = '{escaped_mapping}' }})
}} else {{
    $json.properties.Name2IP.value = '{escaped_mapping}'
}}
# Windows PowerShell 5.1 Set-Content -Encoding UTF8 adds a BOM.
[System.IO.File]::WriteAllText($p, ($json | ConvertTo-Json -Depth 10), [System.Text.UTF8Encoding]::new($false))
Write-Output 'PATCHED'
"#
    );

    let (ok, _, stderr) = run_powershell(&script)?;
    if ok {
        Ok(format!(
            "已备份原配置并写入静态 IP 映射:\n           {}",
            cfg.mwb_ip_mapping_lines().join(" | ")
        ))
    } else {
        Err(format!("写入 settings.json 失败: {stderr}"))
    }
}

pub fn install_autostart(cfg_path: Option<&Path>) -> Result<(), String> {
    if !is_elevated() {
        return Err("注册高权限静默自启计划任务需要管理员权限。".to_string());
    }
    let exe = std::env::current_exe().map_err(|e| format!("无法获取当前可执行文件路径: {e}"))?;
    let exe_str = exe.display().to_string().replace('\'', "''");

    let mut args = String::from("watch");
    if let Some(p) = cfg_path
        && p.exists()
    {
        let abs = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let cleaned = abs.display().to_string().replace(r"\\?\", "");
        args.push_str(&format!(" --config \"{}\"", cleaned.replace('\'', "''")));
    }

    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$action = New-ScheduledTaskAction -Execute '{exe_str}' -Argument '{args}'
$trigger = New-ScheduledTaskTrigger -AtLogOn
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Seconds 0) -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1) -MultipleInstances IgnoreNew
$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive -RunLevel Highest
Register-ScheduledTask -TaskName '{TASK_NAME}' -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null
Write-Output 'TASK_OK'
"#
    );

    let (ok, _, stderr) = run_powershell(&script)?;
    if !ok {
        return Err(format!("注册计划任务失败: {stderr}"));
    }

    println!(
        "[OK] 已注册 Windows 计划任务 `{TASK_NAME}`（登录时自动以最高权限静默常驻 `desk-bridge watch`）。"
    );
    println!("     提示: 你可以立即在后台测试运行，或下次开机自动生效。");
    Ok(())
}

pub fn uninstall_autostart() -> Result<(), String> {
    if !is_elevated() {
        return Err("卸载计划任务需要管理员权限。".to_string());
    }
    let script = format!(
        "Unregister-ScheduledTask -TaskName '{TASK_NAME}' -Confirm:$false -ErrorAction Stop"
    );
    let (ok, _, stderr) = run_powershell(&script)?;
    if !ok {
        return Err(format!(
            "卸载计划任务 `{TASK_NAME}` 失败（可能未安装）: {stderr}"
        ));
    }
    println!("[OK] 已卸载自启计划任务 `{TASK_NAME}`。");
    Ok(())
}
