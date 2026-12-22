<div align="center">

<img src="../assets/ecoqos_winmod.png" width="96" height="96" alt="EcoQoS WinMod Logo" />

# EcoQoS WinMod

**Universal no-admin Windows 10/11 hybrid-core scheduler, dynamic display switcher & vendor power-mode mod platform**

[简体中文](../README.md) | **English (Current)**

Intel & AMD Hybrid Core Detection + Manual P / E / LPE Override · Windows 11 EcoQoS & Per-App Core Scheduling · Dynamic Internal Display Switching (Direct / Interactive Notice) · Pluggable Vendor Power-Mode Mods · Native WinHTTP Updater

[**Releases**](https://github.com/Aragamiz/EcoQos_WinMod/releases) · [**v0.1.0-beta.2 Notes**](./releases/v0.1.0-beta.2.md) · [**Mod Registry**](../mods/registry.json) · [**Issues**](https://github.com/Aragamiz/EcoQos_WinMod/issues)

<p>
  <a href="https://github.com/Aragamiz/EcoQos_WinMod/releases"><img src="https://img.shields.io/github/v/release/Aragamiz/EcoQos_WinMod?include_prereleases&style=flat-square&color=3186ff&label=Release" alt="Latest Release" /></a>
  <img src="https://img.shields.io/badge/Version-0.1.0--beta.2-0f172a?style=flat-square" alt="Version 0.1.0-beta.2" />
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011%20x64-1e293b?style=flat-square" alt="Platform" />
  <img src="https://img.shields.io/badge/CPU-Intel%20%7C%20AMD%20Hybrid-0891b2?style=flat-square" alt="CPU Support" />
  <a href="../LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-2563eb?style=flat-square" alt="License: GPL-3.0" /></a>
</p>

</div>

---

## Highlights

- **Universal Intel & AMD Core Topology + Manual P / E / LPE Override**: Automatically classifies hybrid cores via `GetSystemCpuSetInformation` (`EfficiencyClass`, `LLC/CCX`, `CoreIndex` SMT grouping) across Intel 12th–Ultra 3 and AMD Zen + Zen-c / next-gen 3-tier LPE CPUs, with full per-core manual override in the `Topology` tab and automatic `E`-core fallback when no `LPE` cores exist.
- **Merged EcoQoS & Individual Core Scheduling**: Throttles background windowed apps into Windows 11 Efficiency Mode (`EcoQoS`), supports multi-condition low-power core preference, and lets you target specific power-hungry background apps or games with `CpuSets` soft preference or `AffinityMask` hard pinning (including child-process trees and a live CPU%-sorted app picker).
- **Unified Dynamic Display Switching (Internal Panel Only)**: Dynamically enumerates your built-in panel's real refresh rates (`60 / 90 / 120 / 144 / 165 / 240 Hz`), supporting both Direct (OSD) and Interactive Popup Notice modes (`Refresh` + `HDR` + `Apply All` + `Ignore`). External monitors are status-only and never modified.
- **Pluggable Declarative Vendor Power-Mode Mods**: Ships with built-in Windows Power Overlay detection and lets you pull safe, read-only JSON vendor Mods (`wmi_event` / `registry`) from GitHub (`mods/registry.json`) with automatic laptop brand recommendation.
- **Zero-Admin Single Binary + WinHTTP GitHub Updater**: Pure Rust + `eframe`/`egui` + Win32 with native Windows proxy-aware update checks.

---

## License & Credits

Licensed under **[GNU GPL-3.0](../LICENSE)**. Evolved from [`Aragamiz/MP14tools`](https://github.com/Aragamiz/MP14tools), inspired by [`YingQiu0871/MP14tools`](https://github.com/YingQiu0871/MP14tools) and [`leehyukshuai/Meow-Box`](https://github.com/leehyukshuai/Meow-Box).
