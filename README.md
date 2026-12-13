<div align="center">

<img src="assets/ecoqos_winmod.png" width="96" height="96" alt="EcoQoS WinMod Logo" />

# EcoQoS WinMod

**任意 Windows 10 / 11 笔记本通用的免管理员权限混合核调度与智能显示切换工具**

**简体中文（当前）** | [English](./docs/README.en.md)

Intel / AMD 通用核心拓扑自动识别 & 手动指定 P / E / LPE · Windows 11 EcoQoS & 单独核心调度 · 内屏动态刷新率与 HDR 切换（直切 / 交互通知）· 多品牌电源模式插件 Mod（GitHub 自选拉取）· 原生 WinHTTP 检查更新

[**版本发布 (Releases)**](https://github.com/Aragamiz/EcoQos_WinMod/releases) · [**v0.1.0-beta.1 更新日志**](./docs/releases/v0.1.0-beta.1.md) · [**品牌插件清单**](./mods/registry.json) · [**问题反馈 (Issues)**](https://github.com/Aragamiz/EcoQos_WinMod/issues)

<p>
  <a href="https://github.com/Aragamiz/EcoQos_WinMod/releases"><img src="https://img.shields.io/github/v/release/Aragamiz/EcoQos_WinMod?include_prereleases&style=flat-square&color=3186ff&label=Release" alt="Latest Release" /></a>
  <img src="https://img.shields.io/badge/Version-0.1.0--beta.1-0f172a?style=flat-square" alt="Version 0.1.0-beta.1" />
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011%20x64-1e293b?style=flat-square" alt="Platform" />
  <img src="https://img.shields.io/badge/CPU-Intel%20%7C%20AMD%20Hybrid-0891b2?style=flat-square" alt="CPU Support" />
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-2563eb?style=flat-square" alt="License: GPL-3.0" /></a>
</p>

</div>

> **非官方声明与安全边界**
>
> **EcoQoS WinMod 是独立开源项目，与 Microsoft、Intel、AMD 或任何笔记本 OEM 厂商均无官方关联或背书。**
> 全程纯用户态免管理员权限运行，不安装内核驱动、不修改 BIOS/EC 固件、不篡改系统电源方案。使用前请查阅文末完整的 [**五维免责声明与安全边界**](#免责声明与安全边界)。

---

## 核心亮点

- **Intel / AMD 全平台通用，自动识别 + 手动覆写核心拓扑（P / E / LPE）**：
  - 基于 `GetSystemCpuSetInformation` 自动探测 `EfficiencyClass`、`LLC (CCX)` 与 `CoreIndex`（SMT 超线程自动归组），完整支持 Intel 12–Ultra 3 代混合架构、AMD Zen + Zen-c 以及下一代三层 `P / E / LPE` 处理器；
  - 内置「**核心拓扑**」可视化覆写页，支持任意处理器按物理核手动指定 `P / E / LPE` 或一键恢复自动探测；无 LPE 核机型自动优雅回退至 `E 核`。
- **融合式省电调度：EcoQoS + 多条件低功耗核优先 + 单独核心调度**：
  - 自动将不在前台的有窗口程序设为 Windows 11 **效率模式（EcoQoS）**，切回前台秒级恢复（支持单独开关、仅电池启用与忽略列表）；
  - 支持多条件共存的 **后台进程优先低功耗核**（`电池供电时` / `节电模式开启时` / `拔电+省电双模式` / `电量低于阈值时`，支持 OR / AND 组合）；
  - **单独核心调度（针对个别耗电后台或游戏进行单独调度）**：支持 `CpuSets` 软优先（满载可弹性借核）与 `AffinityMask` 硬绑定、递归子进程树控制、P 核规则自动豁免后台降频，并内置**按实时 CPU% 排序的可搜索应用选择弹窗**。
- **统一智能显示切换（动态刷新率，仅限内屏）**：
  - 自动枚举本机内屏真实支持的刷新率（如 `60 / 90 / 120 / 144 / 165 / 240 Hz`），不再写死固定档位；
  - 支持 **插电 / 电池 / 节电模式** 三档策略与两种执行方式：**直接切换（OSD 提示）** 或 **弹出通知（底部半透明交互浮窗，提供内屏低/高刷切换按钮、HDR 开关按钮、全部切换与常驻「忽略」）**；
  - **外接显示器只提示状态**：外屏永不被强行修改，仅在界面与通知中只读展示分辨率、刷新率与 HDR 状态。
- **多品牌电源模式插件 Mod（安全声明式 JSON，支持 GitHub 自选拉取）**：
  - 内置通用 Windows 原生电源覆盖档位探测（最佳能效 / 平衡 / 最佳性能），零插件开箱即用；
  - 自动识别本机 `SystemManufacturer / SystemProductName` 推荐对应品牌插件，支持从 GitHub `mods/registry.json` 一键拉取、启用、卸载品牌 Mod（支持只读 `wmi_event`、`registry`、`windows_overlay` 探测），联动「拔电+省电双模式」。
- **单进程极简原生架构 + 内置 GitHub 检查更新**：
  - 纯 Rust + `eframe`/`egui` + `windows-rs` 编写，无外部运行时依赖，自适应 Windows 11 浅/深色主题与圆角；
  - 「关于」页内置基于系统原生 **WinHTTP** 的 GitHub Releases 检查更新（自动遵循系统代理，零额外 TLS 依赖）。

---

## 功能概览

### 1. 六大一级页面

| 菜单页 | 核心能力 | 权限要求 |
|---|---|---|
| **省电调度** | EcoQoS 后台效率模式、多条件低功耗核优先、忽略列表、针对个别耗电后台或游戏的单独核心调度（含 CPU 排序应用选择器） | 免管理员 |
| **显示切换** | 动态枚举内屏刷新率的三档自动切换（直切 OSD 或弹出 60/高刷 + HDR 按钮通知）与当前显示器状态（外屏只读） | 免管理员 |
| **核心拓扑** | 展示 CPU 型号、`EffClass`、`LLC 域` 与自动分类结果，支持逐物理核手动指定 `P / E / LPE` 或一键恢复自动 | 免管理员 |
| **品牌插件** | 本机品牌自动识别、当前探测电源模式展示、已安装插件管理、从 GitHub `mods/registry.json` 自选拉取品牌 Mod | 免管理员 |
| **通用与日志** | 开机自启（`HKCU\...\Run`）、托盘图标开关、OSD 停留时长、实时日志控制台与日志/配置目录管理 | 免管理员 |
| **关于** | 版本与设备拓扑信息、GitHub 仓库与 Releases 直达链接、原生 WinHTTP 一键检查更新、GPL-3.0 许可与致谢 | 免管理员 |

<details>
<summary><strong>技术细节：配置文件 Schema、插件 Mod 格式与目录结构（点击展开）</strong></summary>

#### 配置文件（`%LOCALAPPDATA%\EcoQoS_WinMod\config.json`）

```jsonc
{
  "version": 1,
  "log": { "console": false, "directory": "" },
  "start_with_windows": false,
  "show_tray_icon": true,
  "osd": { "enabled": true, "duration_ms": 5000 },
  "efficiency": {
    "enabled": true,
    "eco_qos_enabled": true,
    "only_on_battery": false,
    "prefer_lpe_for_background": false,
    "lpe_on_battery": false,
    "lpe_on_battery_saver": false,
    "lpe_on_dc_power_saving": false,
    "lpe_on_battery_below": false,
    "lpe_battery_threshold": 50,
    "lpe_match_all": false,
    "ignore": [],
    "interval_ms": 2000,
    "core_rules": []
  },
  "profiles": {
    "enabled": true,
    "mode": "battery_saver",      // battery_saver | ac_dc
    "action": "direct",           // direct | notify
    "high_only_on_ac": true,
    "poll_ms": 2000,
    "high":   { "refresh": 0,  "hdr": null,  "command": "" },
    "medium": { "refresh": 60, "hdr": false, "command": "" },
    "eco":    { "refresh": 60, "hdr": false, "command": "" }
  },
  "topology": {
    "manual_override": false,
    "core_tiers": {}              // 例如 { "2": "e", "3": "lpe" }
  },
  "mods": {
    "enabled_ids": ["windows-power-overlay"],
    "registry_url": "https://raw.githubusercontent.com/Aragamiz/EcoQos_WinMod/main/mods/registry.json"
  }
}
```

#### 目录结构
```text
EcoQoS_WinMod/
├── Cargo.toml / Cargo.lock        # 项目清单与依赖锁（v0.1.0-beta.1）
├── build.rs / build.ps1 / build.cmd
├── assets/                        # Eco 棱镜渐变图标 (.png / .ico) 与 .rc 资源
├── .github/workflows/release.yml  # Tag 自动发布 CI（自动识别 beta pre-release）
├── docs/                          # README.en.md 与 releases/v*.md
├── mods/                          # registry.json 及小米/联想/华硕/华为声明式 Mod
├── tools/install-mingw.ps1        # GNU 工具链局部 windres / dlltool / as 安装脚本
└── src/
    ├── main.rs / config.rs / state.rs
    ├── topology.rs                # Intel / AMD 通用核心识别与手动 P/E/LPE 覆写
    ├── efficiency.rs              # EcoQoS、多条件低功耗核优先与单独核心调度
    ├── profiles.rs / display.rs   # 动态刷新率内屏切换（直切 / 弹窗通知）
    ├── mods.rs                    # 多品牌只读探测引擎（WMI Event / Registry / Overlay）
    ├── updater.rs                 # WinHTTP GitHub Releases 检查更新与 Mod 拉取
    ├── ui.rs / tray.rs / osd.rs / notice.rs / icon.rs
    └── autostart.rs / console.rs / log.rs / win.rs
```

</details>

---

## 快速开始

### 方式 A：下载预编译单文件（推荐）
前往 [**GitHub Releases**](https://github.com/Aragamiz/EcoQos_WinMod/releases) 下载 `ecoqos_winmod.exe`，双击直接运行（无需安装、无需管理员权限；关闭窗口后驻留系统托盘）。
> 开源构建暂无商业 EV 代码签名证书，Windows SmartScreen 首次提示时点击 **「更多信息 → 仍要运行」** 即可，可对照 Release 页面的 SHA-256 校验文件。

### 方式 B：从源码构建（GNU 工具链，免管理员）
```powershell
.\tools\install-mingw.ps1
.\build.cmd -Release
```
产物输出至 `build\obj\release\ecoqos_winmod.exe`。

---

## 开源许可与致谢

- 依据 **[GNU General Public License v3.0](./LICENSE)** 开源发布。
- **上游灵感与致谢**：
  1. [`Aragamiz/MP14tools`](https://github.com/Aragamiz/MP14tools) — 本项目的直接前身，剥离硬件专属功能后独立重构为跨品牌通用版本。
  2. [`YingQiu0871/MP14tools`](https://github.com/YingQiu0871/MP14tools) — 提供了电源档位显示切换与 Windows 11 后台效率模式的重要思路启发。
  3. [`leehyukshuai/Meow-Box`](https://github.com/leehyukshuai/Meow-Box) — 奠定了轻量单进程 Rust + egui + Win32 托盘工具的基础架构。

---

## 免责声明与安全边界

1. **非官方归属与商标边界**：本项目为独立社区开源软件（`GPL-3.0`），与 Microsoft、Intel、AMD 或任何笔记本厂商均无官方关联。
2. **GPL-3.0 “AS IS” 无担保**：软件按现状提供，因系统更新、驱动变化或硬件差异引起的行为差异由使用者自行评估承担。
3. **纯用户态免权限边界**：不安装任何内核驱动、不读写硬件 MSR 寄存器、不修改 BIOS/EC，退出或关闭开关时自动完整恢复所有受调度进程的 EcoQoS 与亲和性属性。
4. **插件与下载安全**：请仅从官方 [**`Aragamiz/EcoQos_WinMod` Releases**](https://github.com/Aragamiz/EcoQos_WinMod/releases) 下载程序，并核对 SHA-256；声明式 Mod 仅执行内置只读探测，不包含可执行代码。
5. **自定义命令责任**：用户在档位配置中填写的外部命令行由用户自行配置并承担执行风险。
