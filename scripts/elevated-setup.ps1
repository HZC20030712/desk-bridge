<#
.SYNOPSIS
    desk-bridge 一键管理员提权执行脚本（可逆清理旧互拷线 + 系统底座加固 + 注册唤醒自愈守护）
.DESCRIPTION
    如果当前不是管理员身份，自动弹出一次 UAC 提权并依次执行：
      1. desk-bridge cleanup-legacy（可选 -SkipLegacyCleanup 跳过）
      2. desk-bridge harden（防火墙放行 + 禁网卡节能 + 写入 MWB 静态 IP 映射）
      3. desk-bridge install-autostart（注册登录静默常驻守护任务）
      4. desk-bridge doctor（输出完整 8 维体检报告）
#>
param(
    [switch]$SkipLegacyCleanup
)

$ErrorActionPreference = 'Continue'
$repoRoot = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $repoRoot 'target\release\desk-bridge.exe'
$cfg = Join-Path $repoRoot 'desk-bridge.toml'

if (-not (Test-Path $exe)) {
    Write-Error "未找到 $exe，请先在项目根目录运行 cargo build --release"
    exit 1
}

& $exe validate --config $cfg
if ($LASTEXITCODE -ne 0) { exit 1 }

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator
)

if (-not $isAdmin) {
    $passArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"")
    if ($SkipLegacyCleanup) { $passArgs += '-SkipLegacyCleanup' }
    Write-Host "正在请求管理员权限（单次 UAC 确认）..." -ForegroundColor Cyan
    Start-Process powershell.exe -Verb RunAs -ArgumentList $passArgs
    exit 0
}

Set-Location $repoRoot
Write-Host "============================================================" -ForegroundColor Cyan
Write-Host "  desk-bridge 管理员一键落地执行" -ForegroundColor Cyan
Write-Host "============================================================" -ForegroundColor Cyan

if (-not $SkipLegacyCleanup) {
    Write-Host "`n>>> [1/4] 清理旧 OTi 互拷线残留进程与自启..." -ForegroundColor Yellow
    & $exe cleanup-legacy --config $cfg
    if ($LASTEXITCODE -ne 0) { exit 1 }
} else {
    Write-Host "`n>>> [1/4] 已跳过旧互拷线清理 (-SkipLegacyCleanup)" -ForegroundColor DarkGray
}

Write-Host "`n>>> [2/4] 执行系统与局域网底座加固..." -ForegroundColor Yellow
& $exe harden --config $cfg
    if ($LASTEXITCODE -ne 0) { exit 1 }

Write-Host "`n>>> [3/4] 注册登录静默自启唤醒守护..." -ForegroundColor Yellow
& $exe install-autostart --config $cfg
    if ($LASTEXITCODE -ne 0) { exit 1 }

Write-Host "`n>>> [4/4] 运行最终 8 维体检..." -ForegroundColor Yellow
& $exe doctor --config $cfg
    if ($LASTEXITCODE -ne 0) { exit 1 }

Write-Host "`n全部操作完成！按回车键关闭窗口..." -ForegroundColor Green
Read-Host | Out-Null
