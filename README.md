<div align="center">

<img src="assets/ecoqos_winmod.ico" width="84" height="84" alt="EcoQoS WinMod Logo" />

# EcoQoS WinMod

**任意 Windows 10 / 11 笔记本通用的免管理员权限混合核调度与智能显示切换工具**

Intel / AMD 通用核心拓扑识别 & 手动指定 P / E / LPE · Windows 11 EcoQoS & 单独核心调度 · 内屏动态刷新率与 HDR 切换（直切 / 交互通知）· 多品牌电源模式插件 Mod（GitHub 自选拉取）· 内置检查更新

<p>
  <a href="https://github.com/Aragamiz/EcoQoS_WinMod/releases"><img src="https://img.shields.io/github/v/release/Aragamiz/EcoQoS_WinMod?style=flat-square&color=3186ff&label=Release" alt="Release" /></a>
  <img src="https://img.shields.io/badge/Version-0.1.0-0f172a?style=flat-square" alt="Version 0.1.0" />
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011%20x64-1e293b?style=flat-square" alt="Platform" />
  <img src="https://img.shields.io/badge/CPU-Intel%20%7C%20AMD-334155?style=flat-square" alt="CPU" />
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-2563eb?style=flat-square" alt="License: GPL-3.0" /></a>
</p>

</div>

---

## 核心特性

- **Intel / AMD 全平台通用（自动识别 + 手动覆写核心拓扑）**：
  - 基于 `GetSystemCpuSetInformation` 自动探测 `EfficiencyClass`、`LLC (CCX)` 与 `CoreIndex`（SMT 归组），覆盖 Intel 12–Ultra 3 代与 AMD Zen + Zen-c 混合架构；
  - 内置「**核心拓扑**」可视化覆写页，支持任意处理器按物理核手动指定 `P / E / LPE` 或一键恢复自动探测；无 LPE 核机型自动优雅回退至 `E 核`。
- **融合式省电调度（免管理员权限）**：
  - 自动将非前景有窗口程序压入 Windows 11 **EcoQoS（效率模式）**，切回前台秒级恢复；
  - 支持多条件共存的后台低功耗核优先（`电池供电` / `节电模式` / `拔电+省电双模式` / `低电量阈值`，OR/AND 组合）；
  - **单独核心调度（针对个别耗电后台或游戏进行单独调度）**：支持 `CpuSets` 软优先 / `AffinityMask` 硬绑定、递归子进程树、P 核自动豁免降频，附带按实时 CPU% 排序的可搜索应用选择器弹窗。
- **统一智能显示切换（动态刷新率，仅限内屏）**：
  - 自动枚举本机内屏实际支持的刷新率（如 `60 / 90 / 120 / 144 / 165 / 240 Hz`），不再写死固定档位；
  - 支持「直接切换（OSD）」或「弹出通知（提供内屏刷新率与 HDR 切换按钮 + 全部切换 + 忽略）」；外接显示器仅只读提示状态，永不误改。
- **多品牌电源模式插件 Mod（安全声明式 JSON）**：
  - 内置通用 Windows 原生电源模式探测（开箱即用）；
  - 支持在「**品牌插件**」页自动识别本机品牌并从 GitHub `mods/registry.json` 自选拉取品牌 Mod（支持只读 `wmi_event` / `registry` / `windows_overlay` 探测），联动省电条件。
- **关于与 GitHub 检查更新**：
  - 基于 Windows 原生 `WinHTTP`（自动遵循系统代理，零额外 TLS 依赖）一键检查 GitHub Releases 新版本。

---

## 本地构建

```powershell
# 1. 准备 GNU 构建工具对（首次需要）
.\tools\install-mingw.ps1

# 2. 构建 Release 单文件
.\build.cmd -Release
```

产物输出至 `build\obj\release\ecoqos_winmod.exe`。

---

## 开源许可与致谢

- 依据 **[GNU GPL-3.0](./LICENSE)** 开源发布。
- 脱胎于 [`Aragamiz/MP14tools`](https://github.com/Aragamiz/MP14tools)，并致谢 [`YingQiu0871/MP14tools`](https://github.com/YingQiu0871/MP14tools) 与 [`leehyukshuai/Meow-Box`](https://github.com/leehyukshuai/Meow-Box)。
