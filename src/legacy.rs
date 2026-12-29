use crate::win32::run_powershell;

#[derive(Debug, Default)]
pub struct LegacyStatus {
    pub running_processes: Vec<String>,
    pub autorun_present: bool,
    pub autorun_value: Option<String>,
    pub usb_cable_connected: bool,
}

impl LegacyStatus {
    pub fn has_any_conflict(&self) -> bool {
        !self.running_processes.is_empty() || self.autorun_present || self.usb_cable_connected
    }
}

pub fn detect_legacy_oti() -> LegacyStatus {
    let mut status = LegacyStatus::default();

    let script = r#"
$procs = Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.ProcessName -match '^(MacKMLink|LinkEngKM|LEWD|SKLoader|GO!Bridge)$' } | Select-Object -ExpandProperty ProcessName -Unique
$runVal = (Get-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'CS Dispatch' -ErrorAction SilentlyContinue).'CS Dispatch'
$usb = Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.InstanceId -match 'VID_0EA0&PID_2213' } | Select-Object -First 1
Write-Output ("PROCS=" + ($procs -join ','))
Write-Output ("RUN=" + $(if ($runVal) { $runVal } else { '' }))
Write-Output ("USB=" + $(if ($usb) { '1' } else { '0' }))
"#;

    if let Ok((true, stdout, _)) = run_powershell(script) {
        for line in stdout.lines() {
            if let Some(rest) = line.strip_prefix("PROCS=") {
                status.running_processes = rest
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect();
            } else if let Some(rest) = line.strip_prefix("RUN=") {
                let trimmed = rest.trim();
                if !trimmed.is_empty() {
                    status.autorun_present = true;
                    status.autorun_value = Some(trimmed.to_string());
                }
            } else if let Some(rest) = line.strip_prefix("USB=") {
                status.usb_cable_connected = rest.trim() == "1";
            }
        }
    }

    status
}

/// Safely stop legacy OTi MacKMLink processes and remove HKCU autorun entry (with backup).
pub fn cleanup_legacy_oti(dry_run: bool) -> Result<(), String> {
    let st = detect_legacy_oti();
    if !st.has_any_conflict() {
        println!("[OK] 未检测到旧 OTi 互拷线（MacKMLink）进程、自启项或硬件连接，无需清理。");
        return Ok(());
    }

    println!("检测到以下旧互拷线（OTi-2213 / MacKMLink）残留:");
    if !st.running_processes.is_empty() {
        println!("  - 运行中进程: {}", st.running_processes.join(", "));
    }
    if let Some(val) = &st.autorun_value {
        println!("  - 注册表自启 (HKCU\\...\\Run\\CS Dispatch): {val}");
    }
    if st.usb_cable_connected {
        println!("  - 物理 USB 设备 VID_0EA0&PID_2213 仍插在电脑上（建议清理后手动拔除）");
    }

    if dry_run {
        println!("\n[DRY-RUN] 演练模式未执行任何修改。去掉 --dry-run 即可执行实际清理。");
        return Ok(());
    }

    let script = r#"
$names = @('MacKMLink', 'SKLoader', 'LEWD', 'LinkEngKM', 'GO!Bridge')
foreach ($n in $names) {
    Get-Process -Name $n -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
}
$runPath = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$val = (Get-ItemProperty -Path $runPath -Name 'CS Dispatch' -ErrorAction SilentlyContinue).'CS Dispatch'
if ($val) {
    $backupDir = Join-Path $env:LOCALAPPDATA 'desk-bridge'
    New-Item -ItemType Directory -Force -Path $backupDir | Out-Null
    $backupFile = Join-Path $backupDir 'legacy-autorun-backup.txt'
    Set-Content -Path $backupFile -Value $val -Encoding UTF8
    Remove-ItemProperty -Path $runPath -Name 'CS Dispatch' -ErrorAction Stop
    Write-Output "REMOVED_AUTORUN=$backupFile"
}
"#;

    let (ok, stdout, stderr) = run_powershell(script)?;
    if !ok {
        return Err(format!(
            "清理旧互拷线时出错（若 LinkEngKM/LEWD 提权运行，请以管理员身份重试）: {stderr}"
        ));
    }

    for line in stdout.lines() {
        if let Some(backup) = line.strip_prefix("REMOVED_AUTORUN=") {
            println!("[OK] 已备份并移除注册表自启项 `CS Dispatch`（备份位置: {backup}）");
        }
    }
    println!("[OK] 旧互拷线进程已尝试终止。如仍插着 USB 互拷线，请顺手拔除防止系统重新挂载。");
    Ok(())
}
