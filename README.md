# desk-bridge

> **面向双 Windows 局域网工作站的“无感双机融合”工程底座**：以微软开源 **PowerToys 无界鼠标（Service 服务模式）** 为 KVM 协议内核，配合 **纯 Rust 零依赖控制面 CLI + 唤醒自愈常驻守护进程（`desk-bridge.exe`）**，彻底替代老旧、易断联的 USB 互拷线（OTi-2213 / Mac KM Link）。

---

## 一、背景与痛点溯源

传统 USB 物理互拷线（如 OTi-2213 / `Mac KM Link` / `GO!Bridge`）采用 2010 年代的**双轨虚拟设备架构**：
- `MI_01` / `MI_02` 虚拟物理 HID 键鼠（不依赖对端软件，按快捷键强制切屏）；
- `MI_00` 虚拟出假磁盘 `Virtual Link`（借壳 SCSI 命令传输边缘穿越信令、剪贴板与文件）。

这种硬件方案在现代 Windows 11 环境下存在三大结构性缺陷：
1. **开机时序脆弱**：两台电脑开机时间差超过约 30 秒，先开机端的数据通道握手超时进入半死锁态，降级为“剪贴板复制失效 + 只能快捷键切鼠标”。
2. **单通道阻塞**：边缘信令与剪贴板/文件共享同一条低速虚拟存储总线，剪贴板传图或频繁复制极易卡死整个链路。
3. **电源休眠断链**：Windows USB 选择性暂停与现代待机（Modern Standby）会导致老引擎设备句柄失效，只能拔插线重启。

---

## 二、为什么选择「PowerToys 内核 + Rust 工程底座」的混合架构？

在技术选型上，我们严格遵循 **“不重复造劣质轮子，只在关键短板处用 Rust 精准发力”** 的工程原则：

| 层级 | 负责组件 | 为什么这样选型 |
| :--- | :--- | :--- |
| **KVM 协议层（键鼠 + 剪贴板 + 小文件）** | **Microsoft PowerToys**<br>Mouse Without Borders（Service 模式） | 微软官方开源（110k+ Stars），深耕 Windows 十余年。原生支持 SYSTEM 服务穿透锁屏/UAC、高分屏 DPI 缩放、文字/截图/100MB 内文件直接 `Ctrl+C/V` 与跨屏拖拽。用 Rust 从零重写一套达到同等 UAC/锁屏/剪贴板兼容度的协议成本极高且收益低。 |
| **大文件数据面（>100MB / 文件夹）** | **LocalSend**（50k+ Stars）或 **SMB 局域网共享盘** | 将大流量 IO 与低延迟键鼠钩子（`WH_MOUSE_LL`）彻底解耦，防止大文件传输触发 Windows `LowLevelHooksTimeout` 拖垮鼠标手感。 |
| **控制面 / 底座加固 / 自愈守护进程** | **`desk-bridge.exe`（纯 Rust 零依赖编写）** | 编译为单个 **< 500KB 原生 `.exe`**，双机拷贝即用、零运行库依赖；常驻内存仅约 **2~4 MB**、0% 空闲 CPU；直接通过 Win32 FFI（`user32`/`kernel32`）挂载隐藏消息窗口监听 `WM_POWERBROADCAST` 睡眠/唤醒事件，比 PowerShell 脚本或计划任务轮询更稳定、更干净、永不闪黑框。 |

---

## 三、整体工程架构

```mermaid
flowchart TB
    subgraph ControlPlane["控制面与自愈底座 (desk-bridge.exe · Rust)"]
        CLI["CLI 工具箱<br/>doctor / harden / heal / cleanup-legacy"]
        PowerHook["Win32 消息窗口 (HWND_MESSAGE)<br/>实时监听 WM_POWERBROADCAST 睡眠/唤醒"]
        StateMachine["智能健康状态机<br/>Online / PeerOffline / Degraded / Cooldown"]
        Healer["无感自愈执行器 (CREATE_NO_WINDOW)<br/>启动已停止的 MWB Service"]
        PowerHook -->|"唤醒事件 + 延迟缓冲"| StateMachine
        StateMachine -->|"仅本机服务确认停止且允许恢复时触发"| Healer
    end

    subgraph Host["主机 (Windows · 静态 IP)"]
        H_MWB["PowerToys 无界鼠标<br/>SYSTEM Service 模式 (TCP 15100/15101)"]
        H_Data["大文件数据面<br/>LocalSend (53317) / SMB 共享"]
    end

    subgraph Laptop["笔记本 (Windows · 静态 IP)"]
        L_MWB["PowerToys 无界鼠标<br/>SYSTEM Service 模式 (TCP 15100/15101)"]
        L_Data["大文件数据面<br/>LocalSend (53317) / SMB 挂载 Z:"]
    end

    Healer -.->|"守护 & 重启服务"| H_MWB
    H_MWB <-->|"低延迟键鼠 / 剪贴板 / <=100MB 文件<br/>静态 IP 映射直连 (绕过广播玄学)"| L_MWB
    H_Data <-->|"大文件 / 文件夹满速传输<br/>与键鼠控制面完全隔离"| L_Data
```

watch 对消息窗口显式注册睡眠和恢复通知。唤醒后延迟探测，监听失效时继续周期检查。仅远端端口异常、服务未安装或状态未知时不重启本机服务。手动 heal 才会尝试重启。实际休眠唤醒和跨屏体验待双机验收。

### 核心状态机设计（杜绝“对端关机时反复重启”）

很多简陋的看门狗脚本在笔记本带出门关机时，会因为连不上对端而无限重启本机服务，反而制造卡顿。`desk-bridge watch` 采用 **本机服务与对端探测分开判断的状态机**：

```mermaid
stateDiagram-v2
    [*] --> Init
    Init --> Online: 本地服务正常 & 对端 TCP 15100 可达
    Init --> PeerOffline: 对端 IP 不可达 (笔记本关机/离家)
    Init --> Degraded: 本地服务停摆 或 对端主机可达但 MWB 端口拒绝

    Online --> PeerOffline: 探测对端主机离线
    Online --> Degraded: 收到 WM_POWERBROADCAST 唤醒后端口异常 / 本地服务崩溃
    PeerOffline --> Degraded: 检测到对端主机重新上线但 MWB 端口未通
    PeerOffline --> Online: 对端上线且端口直接连通

    Degraded --> Healing: 仅本机服务已停止且冷却结束并开启自动恢复
    Healing --> Cooldown: 尝试启动本机服务并复检
    Cooldown --> Online: 探测恢复连通
    Cooldown --> PeerOffline: 对端已离线
```

---

## 四、目录结构

```text
E:\AsOne\desk-bridge\
├── Cargo.toml                  # 零外部依赖配置，LTO + strip 极致体积优化
├── desk-bridge.example.toml    # 双机静态 IP 与守护参数配置模板
├── README.md                   # 本文档（整体架构与操作手册）
├── docs/
│   └── laptop-setup-guide.md   # 笔记本端 3 分钟极速配对清单
└── src/
    ├── main.rs                 # CLI 命令路由与帮助文档
    ├── config.rs               # 零依赖 TOML 解析/生成与校验（含单元测试）
    ├── logger.rs               # 轮转日志器 (%LOCALAPPDATA%\desk-bridge\desk-bridge.log)
    ├── win32.rs                # 原生 Win32 FFI (HWND_MESSAGE / WM_POWERBROADCAST / 无黑框执行)
    ├── doctor.rs               # 8 维体检引擎（旧互拷线冲突 / 代理 TUN 网卡 / 火绒 / 防火墙 / 网卡省电 / 服务 / 用户名空格 / 对端探测）
    ├── harden.rs               # 一键系统加固（防火墙放行 / 禁网卡节能 / 写入 MWB 静态 IP 映射）
    ├── legacy.rs               # 旧 OTi MacKMLink 冲突进程检测与可逆禁用清理
    ├── heal.rs                 # 原子化自愈管线（无感恢复 PowerToys.MouseWithoutBordersService）
    └── watch.rs                # 双线程常驻守护进程（事件驱动唤醒监听 + 周期智能心跳）
```

---

## 五、功能命令一览

先运行 `desk-bridge validate`。除初始化、卸载自启和清理预演外，命令需要能通过校验的配置。两个节点都必须给出不同的 hostname 和 IPv4 地址，并显式填写 watch.auto_heal。配置无效时返回非零退出码，不再采用内置示例继续操作。

doctor 对配置中的本机 IP 查找网络类别，检查 ActiveStore 中 DeskBridge-MWB-TCP 的启用状态、方向、动作、类别、协议及两个本地端口。结果仅指该专用规则，不能证明其他策略、第三方防火墙或对端允许连接。harden 的规则限定 Private/Domain，不会覆盖 Public。

| 命令 | 权限要求 | 说明 |
| :--- | :--- | :--- |
| `desk-bridge init` | 普通用户 | 交互/自动探测本机主机名与物理局域网 IP，生成 `desk-bridge.toml` |
| `desk-bridge doctor` | 普通用户 | 运行 **8 项深度体检**：旧互拷线钩子冲突、PowerToys/MWB 服务、用户名空格隐患、Clash/Meta TUN 虚拟网卡提示、防火墙与火绒检测、网卡省电策略、MWB 静态 IP 映射、对端连通性 |
| `desk-bridge harden` | **管理员** | 执行底座加固：放行 Windows 防火墙端口（`15100`/`15101`/`53317`）、关闭物理网卡省电休眠、同步写入 MWB `IP Mapping` |
| `desk-bridge cleanup-legacy` | 普通/管理员 | 安全停止 OTi `MacKMLink`/`LinkEngKM`/`LEWD`/`SKLoader` 并备份后移除注册表自启项（支持 `--dry-run` 预览） |
| `desk-bridge heal` | **管理员** | 手动触发一次毫秒级无感自愈（平滑重启 MWB Service 并复检状态） |
| `desk-bridge watch` | 建议管理员 | 启动超轻量后台守护进程（监听 `WM_POWERBROADCAST` 唤醒 + 智能状态机心跳） |
| `desk-bridge install-autostart` | **管理员** | 注册 Windows 计划任务，实现登录时最高权限静默后台自启 `desk-bridge watch` |
| `desk-bridge uninstall-autostart` | **管理员** | 卸载自启计划任务 |

---

## 六、长驻不掉线的 4 条环境加固铁律

1. **路由器绑定静态 DHCP + 配置 MWB `IP Mapping`**
   - 在路由器中为两台电脑的 MAC 地址分配固定局域网 IP（如主机 `192.168.1.5`，笔记本 `192.168.1.6`），再通过 `desk-bridge harden` 写入无界鼠标的 `IP 映射`，彻底绕过 Wi-Fi 广播/mDNS 发现失灵。
2. **特别注意 Clash / Mihomo TUN 模式（`Meta` / `cfw-tap` 虚拟网卡）**
   - 如果任一电脑开启了代理 TUN 模式，务必确保代理规则对局域网段（`192.168.0.0/16`、`10.0.0.0/8`）执行 `DIRECT` 直连且开启绕过局域网，避免跨机 TCP `15100` 流量被虚拟网卡劫持。
3. **火绒安全 / Windows 防火墙放行**
   - `desk-bridge harden` 会自动放行 Windows Defender 防火墙的 `15100`/`15101`/`53317` 端口；若机器安装了**火绒安全**，请在火绒的「访问控制 / 联网控制」中放行 `PowerToys.MouseWithoutBorders.exe` 与 `PowerToys.MouseWithoutBordersService.exe`。
4. **单钩子原则：彻底卸载/禁用旧互拷线**
   - 切换完成后务必拔掉 OTi 互拷线并执行 `desk-bridge cleanup-legacy`，避免两套全局键鼠与剪贴板钩子互相抢占。

---

## 七、快速构建与部署

### 1. 本地编译（零外部依赖，秒级完成）
```powershell
cd E:\AsOne\desk-bridge
cargo test
cargo build --release
```
编译产物位于 `E:\AsOne\desk-bridge\target\release\desk-bridge.exe`（单文件，可直接拷贝至笔记本运行）。

### 2. 主机端一键落地
```powershell
# 1. 安装 Microsoft PowerToys 与 LocalSend（可选）
winget install --id Microsoft.PowerToys -e
winget install --id LocalSend.LocalSend -e

# 2. 生成本地配置并体检
.\target\release\desk-bridge.exe init
.\target\release\desk-bridge.exe doctor

# 3. 管理员终端下：清理旧互拷线 + 底座加固 + 注册静默守护
.\target\release\desk-bridge.exe cleanup-legacy
.\target\release\desk-bridge.exe harden
.\target\release\desk-bridge.exe install-autostart
```

### 3. 笔记本端部署
请直接按照 [docs/laptop-setup-guide.md](docs/laptop-setup-guide.md) 的 3 分钟清单完成配对即可。

---

## 八、Plan B 备选说明

若未来笔记本更换为 **macOS / Linux**，或完全不需要“直接 `Ctrl+C/V` 传文件”而追求更极致的跨平台 C/S 架构，可将 KVM 内核替换为开源的 **[Deskflow](https://github.com/deskflow/deskflow)**（端口 `TCP 24800`），`desk-bridge` 的静态 IP、网络体检与唤醒自愈架构同样适用。

## 只读状态

运行 `desk-bridge snapshot` 输出本机 MWB 服务检测结果和对端 TCP 探测结果。不会启动服务或执行自愈。端口探测最长 3 秒。not_detected 指未检测到指定服务名，unknown 表示状态不确定。实际跨屏与剪贴板体验需要单独验证。

processRunning 字段显示桌面进程探测结果，和 service 独立。普通桌面模式无需安装系统服务。修改 IP 映射时脚本使用无 BOM UTF-8 写回。
