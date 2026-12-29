# 笔记本端部署清单（待实机验收）

稳定性观察期仅供主机负责人规划。笔记本 Agent 只汇报文字，不执行本文步骤。

本清单用于在 Windows 笔记本上快速接入 `desk-bridge` 双机协同体系，与主机（如 `HZC`）实现无感跨屏、双向剪贴板与唤醒自愈。

---

## 步骤 1：路由器固定 IP（推荐，一劳永逸）
1. 在笔记本终端运行 `hostname` 和 `ipconfig /all`，记下**计算机名**和当前 Wi-Fi 网卡的 **物理地址（MAC）**。
2. 在路由器后台（DHCP 静态地址分配）为主机和笔记本绑定固定局域网 IP（例如主机 `192.168.1.5`、笔记本 `192.168.1.6`）。

## 步骤 2：安装 PowerToys（与可选的 LocalSend）
在笔记本终端执行：
```powershell
winget install --id Microsoft.PowerToys -e
winget install --id LocalSend.LocalSend -e
```

## 步骤 3：配置 PowerToys 无界鼠标（两端配对）
1. 打开 PowerToys → 左侧选择 **无界鼠标（Mouse Without Borders）** → 开启开关。
2. **先在主机端**：点击 **新密钥（New Key）**，开启 **使用服务（Use Service）**（需要管理员权限重启一次 PowerToys）。
3. **再在笔记本端**：
   - 同样开启 **使用服务（Use Service）**；
   - 填入主机端显示的**安全密钥**和**主机计算机名**，点击连接；
   - 拖拽两台机器的左右排列顺序（与你桌面的物理摆放一致）。
4. **开启推荐舒适项**（两端同步勾选）：
   - ✅ 共享剪贴板（Share clipboard）
   - ✅ 传输文件（Transfer file）
   - ✅ 移动鼠标相对位置（Move mouse relatively）
   - ✅ 全屏模式下禁用快捷键/防误触（按需勾选 `Hide mouse at screen edge` 或游戏防飞屏）

## 步骤 4：拷入 `desk-bridge.exe` 完成底座加固与自愈守护
1. 把主机编译好的单个文件 `desk-bridge.exe` 拷到笔记本（如 `D:\desk-bridge\desk-bridge.exe`）。
2. 在笔记本上生成配置并修改 `[peer]` 为主机信息：
   ```powershell
   .\desk-bridge.exe init
   # 编辑 desk-bridge.toml，把 [peer] 的 hostname 和 ip 改成主机的值
   ```
3. 以**管理员身份**运行：
   ```powershell
   .\desk-bridge.exe validate
   # 校验失败时停止，先修正配置。
   # 如果笔记本之前也装过互拷线软件，先清理旧钩子：
   .\desk-bridge.exe cleanup-legacy

   # 一键底座加固（防火墙 + 禁网卡省电 + 写入 MWB 静态 IP 映射）
   .\desk-bridge.exe harden

   # 注册登录静默后台守护（休眠唤醒自动自愈）
   .\desk-bridge.exe install-autostart

   # 最终体检，确认全部绿灯
   .\desk-bridge.exe doctor
   ```

## 步骤 5：日常应急快捷键（备用）
- `Ctrl + Alt + Win + R`：PowerToys 无界鼠标原生手动刷新连接。
- `.\desk-bridge.exe heal`：手动一键重启底层服务。
- 守护进程日志路径：`%LOCALAPPDATA%\desk-bridge\desk-bridge.log`
