# desk-bridge AI Agent 协同与开发规则

> 本文件面向所有接管本仓库的 AI Agent（如 Antigravity、Codex、Claude Code、Cursor、DeepSeek Harness 等），定义**双机 Agent 联动协议**与**工程安全红线**。

---

## 一、通用双机 Agent 联动协议（第三方用户直接可用）

当你被部署在双 Windows 局域网环境中的某一台电脑（主机或副机/笔记本）时，请按以下协议与另一台电脑上的 Agent 协同工作：

### 1. 角色分工（避免双端同时改代码打架）
- **主机 Agent（Host / Primary）**：负责源码编辑、编译构建（`cargo test --locked` / `cargo build --release --locked`）、生成单文件产物 `desk-bridge.exe`、维护主机端配置与验收汇总。
- **副机/笔记本 Agent（Peer / Secondary）**：负责采集本机网络信息（`hostname`、局域网 IPv4、网卡名称与网络类别）、与主机端交换配置参数、部署或只读验证副机侧环境，不与主机 Agent 并发改写同一份源码。

### 2. 如何定位并联动另一台机器的 Agent
双机 Agent 之间通过以下 **4 个确定性锚点** 完成发现与对齐（可通过局域网 A2A 中继、共享目录、或由用户复制摘要中转）：
1. **身份锚点**：各自计算机名（`hostname`）与静态局域网 IPv4（`ipconfig`）。
2. **协议端口**：PowerToys 无界鼠标主/辅端口 `TCP 15100` / `15101`，大文件通道 LocalSend `TCP/UDP 53317`。
3. **静态映射对齐**：两端 PowerToys 的 `MouseWithoutBorders\settings.json` 中的 `Name2IP` 必须写入完全一致的两行映射（`<HostName> <HostIP>` 与 `<PeerName> <PeerIP>`），**写回时必须使用无 BOM UTF-8**（PowerShell 5.1 下严禁用 `Set-Content -Encoding UTF8`）。
4. **机器可读探针**：两端统一使用 `desk-bridge snapshot --config desk-bridge.toml` 输出 JSON（`service` / `processRunning` / `peerTcp`）互相核验连通性，不依赖肉眼猜测。

### 3. 标准 4 步联动流程
1. **信息交换**：主机与副机各自输出 `hostname` + 物理局域网 IPv4，分别生成本地 `desk-bridge.toml`（互填 `[local]` 与 `[peer]`），并运行 `desk-bridge validate`。
2. **底座准备**：两端安装 PowerToys（及可选 LocalSend），开启无界鼠标与双向剪贴板/文件传输，写入对称的 `Name2IP`。
3. **人工密钥配对 + 只读验收**：由用户在两端 PowerToys 界面输入配对密钥并勾选「使用服务（Use Service）」；随后双机 Agent 跑 `desk-bridge snapshot` 与 `desk-bridge doctor` 验证 `peerTcp: true`、无冲突进程、防火墙类别匹配。
4. **退役旧方案与加固**：确认无界鼠标丝滑接管后，再拔除旧 USB 互拷线并执行 `cleanup-legacy` → `harden` → `install-autostart`。

### 4. 通用工程红线
- **严禁提交私人信息**：不得将 `desk-bridge.toml`、配对密钥（`SecurityKey`）、真实个人主机名/MAC/日志或 `dist-laptop/` 提交到任何公开或共享仓库。
- **构建与测试规范**：在本仓库根目录执行 `cargo test --locked`、`cargo clippy --all-targets -- -D warnings` 与 `cargo build --release --locked`；保留用户已有改动，测试严禁触碰真实系统服务或防火墙。
- **保守自愈边界**：`watch` 自动恢复只允许启动确认 `Stopped` 的本机服务；远端端口异常、服务未安装或状态未知时，绝不重启本机服务。
- **诚实验收**：真实休眠唤醒、跨屏手感、双向剪贴板与模拟消息单测必须分开记录；未经明确授权不执行系统加固、注册任务、清理旧软件或 `git commit`/`git push`。

---

## 二、AsOne 母目录集成补充规则（仅在 `AsOne/` 目录内生效）

当本仓库作为 `AsOne/desk-bridge` 子工程运行时，须同时遵守上级母目录规则：
- 开发前先读上级 `AGENTS.md` 与 `docs/STATUS.md`。
- 仅主机 Agent 负责编辑、编译与测试；笔记本 Agent 在稳定性观察期仅汇报主机给出的文字，不访问文件、不调用工具、不执行命令。
- 遵守母目录的双机存储规则：安装包放目标设备实际使用者的 Windows“下载”目录（`shell:Downloads`）；软件非必要不安装到 C 盘，主机优先 E 盘，笔记本优先 D 或 E 盘（强制路径或兼容性例外须说明原因）。
