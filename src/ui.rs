//! Settings window for EcoQoS WinMod (`eframe` / `egui`, Windows 11 adaptive theme).

use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::UI::Shell::{
    SHBrowseForFolderW, SHGetPathFromIDListW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS,
    BROWSEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

use crate::config::{self, Config, CoreBindMode, CoreGroup, ProfileMode, ProfileSwitchAction};
use crate::mods::{ModRegistry, PowerModeMod, RegistryEntry};
use crate::state::Shared;
use crate::topology::CoreTier;

const WINDOW_TITLE: &str = "EcoQoS WinMod";
const DWMWA_DARK_MODE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
const DWMWA_CORNER_PREFERENCE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
const DWMWCP_ROUND: i32 = 2;
const SAVE_DEBOUNCE: Duration = Duration::from_millis(450);
const CARD_GAP: f32 = 12.0;

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Power,
    Display,
    Topology,
    Mods,
    General,
    About,
}

pub struct SettingsApp {
    shared: Arc<Shared>,
    working: Config,
    tab: Tab,
    dirty_since: Option<Instant>,
    seen_generation: u64,
    status: String,
    autostart_enabled: bool,
    dark: bool,
    window_decorated: bool,
    // Running app picker modal
    running_apps: Vec<crate::efficiency::RunningApp>,
    app_search: String,
    apps_windowed_only: bool,
    app_picker_open: bool,
    apps_rx: Option<Receiver<Vec<crate::efficiency::RunningApp>>>,
    // Brand Mods
    installed_mods: Vec<PowerModeMod>,
    registry_rx: Option<Receiver<Result<ModRegistry, String>>>,
    registry_result: Option<Result<ModRegistry, String>>,
    mod_install_rx: Option<Receiver<Result<PowerModeMod, String>>>,
    // GitHub update checker
    update_rx: Option<Receiver<Result<crate::updater::ReleaseInfo, String>>>,
    update_result: Option<Result<crate::updater::ReleaseInfo, String>>,
}

impl SettingsApp {
    pub fn new(context: &eframe::CreationContext<'_>, shared: Arc<Shared>) -> Self {
        install_fonts(&context.egui_ctx);
        let dark = !system_uses_light_theme();
        apply_visuals(&context.egui_ctx, dark);

        let wake_ctx = context.egui_ctx.clone();
        shared.set_wake_ui(Box::new(move || wake_ctx.request_repaint()));

        let working = shared
            .config
            .read()
            .map(|c| c.clone())
            .unwrap_or_default();

        Self {
            shared,
            working,
            tab: Tab::Power,
            dirty_since: None,
            seen_generation: 0,
            status: String::new(),
            autostart_enabled: crate::autostart::is_enabled(),
            dark,
            window_decorated: false,
            running_apps: Vec::new(),
            app_search: String::new(),
            apps_windowed_only: true,
            app_picker_open: false,
            apps_rx: None,
            installed_mods: crate::mods::list_installed_mods(),
            registry_rx: None,
            registry_result: None,
            mod_install_rx: None,
            update_rx: None,
            update_result: None,
        }
    }

    fn mark_dirty(&mut self) {
        self.dirty_since = Some(Instant::now());
    }

    fn save(&mut self) {
        self.dirty_since = None;
        let text = match serde_json::to_string_pretty(&self.working) {
            Ok(t) => t,
            Err(e) => {
                self.status = format!("配置序列化失败：{e}");
                return;
            }
        };
        if let Err(e) = config::write_text(&config::config_path(), &text) {
            self.status = format!("配置写入失败：{e}");
            return;
        }
        if let Ok(mut applied) = self.shared.config_text.lock() {
            *applied = text;
        }
        if let Ok(mut slot) = self.shared.config.write() {
            *slot = self.working.clone();
        }
        crate::tray::apply_visibility(&self.shared);
        crate::apply_log_settings(&self.shared);
        self.shared.bump_mods_generation();
        self.status = "已保存".to_string();
    }

    fn sync_from_disk(&mut self) {
        if let Ok(slot) = self.shared.config.read() {
            self.working = slot.clone();
        }
        self.autostart_enabled = crate::autostart::is_enabled();
        self.installed_mods = crate::mods::list_installed_mods();
        self.status = "已重新加载配置".to_string();
    }

    fn handle_shared_signals(&mut self, ctx: &egui::Context) {
        if self.shared.autostart_toggle_requested.swap(false, Ordering::SeqCst) {
            let target = !self.autostart_enabled;
            self.working.start_with_windows = target;
            self.autostart_enabled = target;
            self.apply_autostart(target);
            self.mark_dirty();
        }
        if self.shared.console_toggle_requested.swap(false, Ordering::SeqCst) {
            let target = !self.working.log.console;
            self.working.log.console = target;
            crate::console::sync(target);
            self.mark_dirty();
        }
        if self.shared.show_requested.swap(false, Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if self.shared.exit_requested.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let gen = self.shared.config_generation.load(Ordering::SeqCst);
        if gen != self.seen_generation {
            self.seen_generation = gen;
            if self.dirty_since.is_none() {
                self.sync_from_disk();
            }
        }
    }

    fn apply_autostart(&mut self, enabled: bool) {
        match crate::autostart::set_enabled(enabled) {
            Ok(()) => {
                self.status = if enabled {
                    "已开启开机自启".to_string()
                } else {
                    "已关闭开机自启".to_string()
                };
            }
            Err(e) => self.status = format!("开机自启失败：{e}"),
        }
    }

    fn decorate_window(&mut self, ctx: &egui::Context) {
        if self.window_decorated {
            return;
        }
        ctx.request_repaint();
        let title = crate::win::wide(WINDOW_TITLE);
        unsafe {
            let Ok(window) = FindWindowW(None, PCWSTR(title.as_ptr())) else {
                return;
            };
            self.window_decorated = true;
            apply_dwm(window, DWMWA_CORNER_PREFERENCE, &DWMWCP_ROUND);
            let dark = BOOL::from(self.dark);
            apply_dwm(window, DWMWA_DARK_MODE, &dark);
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        ui.label(egui::RichText::new("EcoQoS WinMod").size(18.0).strong());
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                .size(12.0)
                .weak(),
        );
        ui.add_space(12.0);
        ui.separator();
        ui.add_space(10.0);

        for (tab, label) in [
            (Tab::Power, "省电调度"),
            (Tab::Display, "显示切换"),
            (Tab::Topology, "核心拓扑"),
            (Tab::Mods, "品牌插件"),
            (Tab::General, "通用与日志"),
            (Tab::About, "关于"),
        ] {
            if nav_item(ui, self.tab == tab, label).clicked() {
                self.tab = tab;
                self.status.clear();
            }
            ui.add_space(2.0);
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.add_space(12.0);
            let mode_label = self.shared.vendor_power_label();
            let live_text = if mode_label.is_empty() {
                "运行中（免权限）".to_string()
            } else {
                mode_label
            };
            ui.horizontal_wrapped(|ui| {
                status_row(ui, &live_text, true);
            });
            if !self.status.is_empty() {
                ui.add_space(4.0);
                ui.label(egui::RichText::new(&self.status).size(12.0).weak());
            }
        });
    }

    fn power_tab(&mut self, ui: &mut egui::Ui) {
        page_header(
            ui,
            "省电调度",
            "合并管理 Windows 11 后台进程效率模式（EcoQoS）与 Intel/AMD 混合核调度。",
        );

        let mut changed = false;
        let mut eff = self.working.efficiency.clone();
        let topo = crate::topology::resolve_current(&self.working.topology);
        let low_power_label = match topo.low_power_group() {
            Some(CoreGroup::Lpe) => "LPE 核",
            Some(CoreGroup::E) => "E 核（本机无 LPE，自动回退）",
            _ => "低功耗核（当前核心拓扑未分出 E/LPE，可在「核心拓扑」手动指定）",
        };

        card(ui, Some("进程效率模式与核心调度"), |ui| {
            hint(
                ui,
                "纯用户态免管理员权限运行：自动将非前景有窗口程序压入 EcoQoS 效率模式，\
                 并支持针对个别耗电后台或游戏进行单独核心调度。",
            );
            ui.add_space(6.0);

            changed |= ui
                .checkbox(&mut eff.enabled, "启用进程效率模式与核心调度")
                .changed();

            if eff.enabled {
                ui.add_space(4.0);
                changed |= ui
                    .checkbox(&mut eff.only_on_battery, "只在电池供电时启用")
                    .changed();
                ui.add_space(4.0);
                hint(
                    ui,
                    &format!(
                        "当前生效：EcoQoS 后台 {} 个进程   ·   单独核心调度 {} 个进程（含子进程）",
                        self.shared.efficiency_count(),
                        self.shared.core_rule_count(),
                    ),
                );

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                ui.label(egui::RichText::new("后台进程效率模式（EcoQoS）").strong());
                changed |= ui
                    .checkbox(
                        &mut eff.eco_qos_enabled,
                        "自动将不在前台的有窗口程序设为 Windows 11「效率模式」（切回前台立即恢复）",
                    )
                    .changed();

                if eff.eco_qos_enabled {
                    ui.indent("eco-options", |ui| {
                        changed |= ui
                            .checkbox(
                                &mut eff.prefer_lpe_for_background,
                                format!("强制后台进程优先使用 {low_power_label}（切回前台自动恢复）"),
                            )
                            .changed();

                        if eff.prefer_lpe_for_background {
                            ui.indent("lpe-cond", |ui| {
                                hint(ui, "触发条件（可多选共存；全不勾选 = 始终开启）：");
                                ui.horizontal_wrapped(|ui| {
                                    changed |= ui.checkbox(&mut eff.lpe_on_battery, "电池供电时").changed();
                                    ui.add_space(8.0);
                                    changed |= ui
                                        .checkbox(&mut eff.lpe_on_battery_saver, "节电模式开启时")
                                        .changed();
                                    ui.add_space(8.0);
                                    changed |= ui
                                        .checkbox(&mut eff.lpe_on_dc_power_saving, "拔电+省电双模式")
                                        .on_hover_text("拔掉电源且处于 Windows 节电模式或品牌插件探测为「省电/静谧」档时触发")
                                        .changed();
                                    ui.add_space(8.0);
                                    changed |= ui
                                        .checkbox(&mut eff.lpe_on_battery_below, "电量低于阈值时")
                                        .changed();
                                });

                                if eff.lpe_on_battery_below {
                                    ui.horizontal(|ui| {
                                        ui.label("电量阈值");
                                        let mut pct = eff.lpe_battery_threshold as i32;
                                        if ui
                                            .add(egui::Slider::new(&mut pct, 5..=100).suffix(" %"))
                                            .changed()
                                        {
                                            eff.lpe_battery_threshold = pct.clamp(5, 100) as u8;
                                            changed = true;
                                        }
                                    });
                                }

                                let count = eff.lpe_on_battery as u8
                                    + eff.lpe_on_battery_saver as u8
                                    + eff.lpe_on_dc_power_saving as u8
                                    + eff.lpe_on_battery_below as u8;
                                if count >= 2 {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(egui::RichText::new("多条件关系").size(12.0).weak());
                                        changed |= ui
                                            .radio_value(&mut eff.lpe_match_all, false, "满足任一条件即触发")
                                            .changed();
                                        changed |= ui
                                            .radio_value(&mut eff.lpe_match_all, true, "需同时满足所有已选条件")
                                            .changed();
                                    });
                                }
                            });
                        }

                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("忽略列表（每行一个进程名，可省略 .exe）").size(12.0));
                        let mut text = eff.ignore.join("\n");
                        if ui
                            .add(
                                egui::TextEdit::multiline(&mut text)
                                    .desired_rows(3)
                                    .desired_width(360.0)
                                    .hint_text("例如：\nchrome\nwechat"),
                            )
                            .changed()
                        {
                            eff.ignore = text
                                .lines()
                                .map(|l| l.trim().to_string())
                                .filter(|l| !l.is_empty())
                                .collect();
                            changed = true;
                        }
                    });
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("单独核心调度（针对个别耗电后台或游戏进行单独调度）")
                        .strong(),
                );
                hint(
                    ui,
                    &format!(
                        "针对个别耗电后台或游戏进行单独调度：可将高耗电后台限制在 E / LPE 核省电，\
                         或将游戏与高负载程序指定到 P / P+E 核（配到 P 核自动豁免后台降频）。\n\
                         当前拓扑：{}（可在「核心拓扑」页手动调整）。",
                        topo.summary(),
                    ),
                );
                ui.add_space(6.0);

                let mut remove_idx: Option<usize> = None;
                for (idx, rule) in eff.core_rules.iter_mut().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        changed |= ui.checkbox(&mut rule.enabled, "").changed();
                        changed |= ui
                            .add(
                                egui::TextEdit::singleline(&mut rule.process)
                                    .desired_width(135.0)
                                    .hint_text("进程名如 wechat"),
                            )
                            .changed();

                        let core_label = match rule.cores {
                            CoreGroup::P => "P 核",
                            CoreGroup::E => "E 核",
                            CoreGroup::Lpe => "LPE 核",
                            CoreGroup::PE => "P+E 核",
                            CoreGroup::ELpe => "E+LPE 核",
                        };
                        egui::ComboBox::from_id_salt(format!("core-group-{idx}"))
                            .selected_text(core_label)
                            .width(84.0)
                            .show_ui(ui, |ui| {
                                for (val, label) in [
                                    (CoreGroup::P, "P 核"),
                                    (CoreGroup::E, "E 核"),
                                    (CoreGroup::Lpe, "LPE 核"),
                                    (CoreGroup::PE, "P+E 核"),
                                    (CoreGroup::ELpe, "E+LPE 核"),
                                ] {
                                    if ui.selectable_value(&mut rule.cores, val, label).changed() {
                                        changed = true;
                                    }
                                }
                            });

                        let mode_label = match rule.mode {
                            CoreBindMode::Prefer => "优先",
                            CoreBindMode::Pin => "硬绑定",
                        };
                        egui::ComboBox::from_id_salt(format!("core-mode-{idx}"))
                            .selected_text(mode_label)
                            .width(72.0)
                            .show_ui(ui, |ui| {
                                if ui.selectable_value(&mut rule.mode, CoreBindMode::Prefer, "优先").changed() {
                                    changed = true;
                                }
                                if ui.selectable_value(&mut rule.mode, CoreBindMode::Pin, "硬绑定").changed() {
                                    changed = true;
                                }
                            });

                        changed |= ui.checkbox(&mut rule.include_children, "含子进程").changed();
                        if ui.button("删除").clicked() {
                            remove_idx = Some(idx);
                        }
                    });
                    ui.add_space(4.0);
                }
                if let Some(idx) = remove_idx {
                    eff.core_rules.remove(idx);
                    changed = true;
                }

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("+ 添加空白规则").clicked() {
                        eff.core_rules.push(config::CoreRule::default());
                        changed = true;
                    }
                    if ui.button("按应用添加（按 CPU 使用率排序）...").clicked() {
                        self.app_picker_open = true;
                        self.start_app_sampling();
                    }
                });
            }
        });

        if changed {
            self.working.efficiency = eff;
            self.mark_dirty();
        }
    }

    fn display_tab(&mut self, ui: &mut egui::Ui) {
        page_header(
            ui,
            "显示切换",
            "按电源状态动态调节内屏刷新率与 HDR（自动适配本机面板档位），外屏仅提示状态。",
        );

        let displays = crate::display::list_cached();
        let internal_rates: Vec<u32> = displays
            .iter()
            .find(|d| d.internal)
            .map(|d| crate::display::frequencies(&d.adapter, d.width, d.height))
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| vec![60, 120]);

        let mut changed = false;
        let mut profiles = self.working.profiles.clone();
        let mut mode = profiles.mode;
        let mut action = profiles.action;
        let mode_text = match mode {
            ProfileMode::BatterySaver => "节电模式开关（默认）",
            ProfileMode::AcDc => "插拔电源",
        };
        let action_text = match action {
            ProfileSwitchAction::Direct => "直接切换（自动应用并弹 OSD）",
            ProfileSwitchAction::Notify => "弹出通知（显示内屏刷新率与 HDR 按钮）",
        };

        card(ui, Some("自动显示调节"), |ui| {
            hint(
                ui,
                "根据当前笔记本内屏实际支持的刷新率动态生成选项；外接显示器保持原生设置，仅在下方与通知中只读提示状态。",
            );
            ui.add_space(8.0);

            changed |= ui
                .checkbox(&mut profiles.enabled, "启用自动显示调节")
                .changed();
            ui.add_space(6.0);

            egui::Grid::new("display-settings-grid")
                .num_columns(2)
                .spacing(egui::vec2(14.0, 8.0))
                .show(ui, |ui| {
                    ui.add_sized(egui::vec2(84.0, 22.0), egui::Label::new("自动切换模式"));
                    egui::ComboBox::from_id_salt("profile-switch-action")
                        .selected_text(action_text)
                        .width(268.0)
                        .show_ui(ui, |ui| {
                            for (val, label) in [
                                (ProfileSwitchAction::Direct, "直接切换（自动应用并弹 OSD）"),
                                (ProfileSwitchAction::Notify, "弹出通知（显示内屏刷新率与 HDR 按钮）"),
                            ] {
                                if ui.selectable_label(action == val, label).clicked() && action != val {
                                    action = val;
                                    changed = true;
                                }
                            }
                        });
                    ui.end_row();

                    ui.add_sized(egui::vec2(84.0, 22.0), egui::Label::new("切换依据"));
                    egui::ComboBox::from_id_salt("profile-mode")
                        .selected_text(mode_text)
                        .width(268.0)
                        .show_ui(ui, |ui| {
                            for (val, label) in [
                                (ProfileMode::BatterySaver, "节电模式开关（默认）"),
                                (ProfileMode::AcDc, "插拔电源"),
                            ] {
                                if ui.selectable_label(mode == val, label).clicked() && mode != val {
                                    mode = val;
                                    changed = true;
                                }
                            }
                        });
                    ui.end_row();
                });
            ui.add_space(10.0);

            egui::Grid::new("profiles-grid")
                .num_columns(3)
                .min_col_width(78.0)
                .spacing(egui::vec2(18.0, 10.0))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("状态").size(12.0).weak());
                    ui.label(egui::RichText::new("内屏刷新率").size(12.0).weak());
                    ui.label(egui::RichText::new("内屏 HDR").size(12.0).weak());
                    ui.end_row();

                    profile_row(ui, "插电", &internal_rates, &mut profiles.high, &mut changed);
                    profile_row(ui, "电池", &internal_rates, &mut profiles.medium, &mut changed);
                    profile_row(ui, "节电模式", &internal_rates, &mut profiles.eco, &mut changed);
                });

            ui.add_space(10.0);
            changed |= ui
                .checkbox(
                    &mut profiles.high_only_on_ac,
                    "「插电」档只在插电时使用（避免电池上跑高刷 + HDR）",
                )
                .changed();
        });

        if changed {
            profiles.mode = mode;
            profiles.action = action;
            self.working.profiles = profiles;
            self.mark_dirty();
        }

        ui.add_space(CARD_GAP);
        card(ui, Some("当前显示器"), |ui| {
            if displays.is_empty() {
                hint(ui, "没有读到活动显示器。");
            }
            for state in &displays {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(if state.internal { "内屏" } else { "外屏" })
                            .size(12.0)
                            .color(if state.internal {
                                egui::Color32::from_rgb(0x1F, 0x6F, 0xEB)
                            } else {
                                egui::Color32::from_rgb(0x2E, 0x9E, 0x5B)
                            }),
                    );
                    ui.label(egui::RichText::new(state.describe()).size(12.0));
                    if state.hdr_supported {
                        ui.label(
                            egui::RichText::new(if state.hdr_enabled { "HDR 已开启" } else { "HDR 已关闭" })
                                .size(12.0)
                                .color(if state.hdr_enabled {
                                    egui::Color32::from_rgb(0xD1, 0x74, 0x2B)
                                } else {
                                    egui::Color32::from_gray(150)
                                }),
                        );
                    } else {
                        ui.label(egui::RichText::new("不支持 HDR").size(12.0).weak());
                    }
                    if !state.internal {
                        ui.label(egui::RichText::new("（仅提示状态）").size(11.5).weak());
                    }
                });
            }

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("刷新列表").clicked() {
                    crate::display::invalidate();
                }
                let btn = match self.working.profiles.action {
                    ProfileSwitchAction::Direct => "按当前电源状态执行一次",
                    ProfileSwitchAction::Notify => "按当前电源状态弹出通知",
                };
                if ui.button(btn).clicked() {
                    crate::profiles::request(crate::profiles::WakeReason::Manual);
                    self.status = "已请求执行一次显示状态检查".to_string();
                }
            });

            let last = self.shared.display_status();
            if !last.is_empty() {
                ui.add_space(6.0);
                hint(ui, &format!("最近一次：{last}"));
            }
        });
    }

    fn topology_tab(&mut self, ui: &mut egui::Ui) {
        page_header(
            ui,
            "核心拓扑（Intel / AMD 通用）",
            "自动识别处理器 P / E / LPE 混合核心，或按物理核心手动指定分类。",
        );

        let mut changed = false;
        let topo = crate::topology::resolve_current(&self.working.topology);

        card(ui, Some("处理器与当前分类"), |ui| {
            egui::Grid::new("topo-info-grid")
                .num_columns(2)
                .spacing(egui::vec2(14.0, 6.0))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("处理器").strong());
                    ui.label(format!("{}  ({})", topo.cpu_brand, topo.cpu_vendor));
                    ui.end_row();

                    ui.label(egui::RichText::new("当前生效拓扑").strong());
                    ui.label(topo.summary());
                    ui.end_row();
                });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .checkbox(
                        &mut self.working.topology.manual_override,
                        "启用手动指定 P / E / LPE 核心（覆盖自动探测）",
                    )
                    .changed();
                if ui.button("恢复自动探测").clicked() {
                    self.working.topology.manual_override = false;
                    self.working.topology.core_tiers.clear();
                    changed = true;
                }
            });
            hint(
                ui,
                "说明：按物理核心编号（Core）指定，超线程（SMT）同核双线程会保持同一分类；AMD 混合核或纯同构 CPU 也可自由划分。",
            );
        });
        ui.add_space(CARD_GAP);

        card(ui, Some("物理核心明细表"), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("topo-core-grid")
                .max_height(340.0)
                .show(ui, |ui| {
                    egui::Grid::new("cpu-cores-table")
                        .num_columns(6)
                        .min_col_width(64.0)
                        .striped(true)
                        .spacing(egui::vec2(14.0, 6.0))
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new("物理核").strong().size(12.0));
                            ui.label(egui::RichText::new("逻辑线程").strong().size(12.0));
                            ui.label(egui::RichText::new("EffClass").strong().size(12.0));
                            ui.label(egui::RichText::new("LLC 域").strong().size(12.0));
                            ui.label(egui::RichText::new("自动识别").strong().size(12.0));
                            ui.label(egui::RichText::new("生效分类").strong().size(12.0));
                            ui.end_row();

                            for core in &topo.cores {
                                ui.label(format!("Core {}", core.core_index));
                                let lps: Vec<String> = core
                                    .logical_indices
                                    .iter()
                                    .map(|n| n.to_string())
                                    .collect();
                                ui.label(lps.join(", "));
                                ui.label(format!("{}", core.efficiency_class));
                                ui.label(format!("{}", core.llc_index));
                                ui.label(egui::RichText::new(core.auto_tier.label()).weak());

                                if self.working.topology.manual_override {
                                    let mut cur = self
                                        .working
                                        .topology
                                        .core_tiers
                                        .get(&core.core_index)
                                        .copied()
                                        .unwrap_or(core.auto_tier);
                                    ui.horizontal(|ui| {
                                        for tier in [CoreTier::P, CoreTier::E, CoreTier::Lpe] {
                                            if ui.selectable_label(cur == tier, tier.label()).clicked()
                                                && cur != tier
                                            {
                                                cur = tier;
                                                self.working
                                                    .topology
                                                    .core_tiers
                                                    .insert(core.core_index, tier);
                                                changed = true;
                                            }
                                        }
                                    });
                                } else {
                                    ui.label(core.effective_tier.label());
                                }
                                ui.end_row();
                            }
                        });
                });
        });

        if changed {
            self.mark_dirty();
        }
    }

    fn mods_tab(&mut self, ui: &mut egui::Ui) {
        if let Some(rx) = &self.registry_rx {
            if let Ok(res) = rx.try_recv() {
                self.registry_result = Some(res);
                self.registry_rx = None;
            }
        }
        if let Some(rx) = &self.mod_install_rx {
            if let Ok(res) = rx.try_recv() {
                self.mod_install_rx = None;
                match res {
                    Ok(installed) => {
                        if !self.working.mods.enabled_ids.contains(&installed.id) {
                            self.working.mods.enabled_ids.push(installed.id.clone());
                            self.mark_dirty();
                        }
                        self.installed_mods = crate::mods::list_installed_mods();
                        self.shared.bump_mods_generation();
                        self.status = format!("已安装并启用插件：{}", installed.name);
                    }
                    Err(e) => self.status = format!("安装插件失败：{e}"),
                }
            }
        }

        let (mfr, model) = crate::mods::machine_identity();
        page_header(
            ui,
            "品牌电源模式插件（Mod）",
            "安全声明式只读探测插件：探测各品牌笔记本手动切换的性能/省电模式，联动后台调度。",
        );

        card(ui, Some("本机识别与当前模式"), |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("本机品牌 / 型号").strong());
                ui.label(format!("{mfr}  ·  {model}"));
            });
            let cur_tier = self.shared.vendor_power_tier();
            let cur_label = self.shared.vendor_power_label();
            status_row(
                ui,
                &format!(
                    "当前探测模式：{}（归一化档位：{}）",
                    if cur_label.is_empty() { "等待探测" } else { &cur_label },
                    cur_tier.label()
                ),
                cur_tier != crate::state::VendorPowerTier::Unknown,
            );
        });
        ui.add_space(CARD_GAP);

        let mut changed = false;
        let mut remove_id: Option<String> = None;
        card(ui, Some("已安装插件"), |ui| {
            for m in &self.installed_mods {
                let mut enabled = self.working.mods.enabled_ids.iter().any(|id| id == &m.id);
                let matched = m.matches_machine(mfr, model);
                ui.horizontal_wrapped(|ui| {
                    if ui.checkbox(&mut enabled, egui::RichText::new(&m.name).strong()).changed() {
                        if enabled {
                            if !self.working.mods.enabled_ids.contains(&m.id) {
                                self.working.mods.enabled_ids.push(m.id.clone());
                            }
                        } else {
                            self.working.mods.enabled_ids.retain(|id| id != &m.id);
                        }
                        changed = true;
                    }
                    ui.label(egui::RichText::new(format!("[{} v{}]", m.brand, m.version)).size(11.5).weak());
                    if matched && !m.builtin {
                        ui.label(
                            egui::RichText::new("推荐本机")
                                .size(11.5)
                                .color(egui::Color32::from_rgb(0x2E, 0x9E, 0x5B)),
                        );
                    }
                    if !m.builtin && ui.small_button("卸载").clicked() {
                        remove_id = Some(m.id.clone());
                    }
                });
                if !m.description.is_empty() {
                    ui.indent(format!("mod-desc-{}", m.id), |ui| {
                        hint(ui, &m.description);
                    });
                }
                ui.add_space(4.0);
            }
            ui.add_space(4.0);
            if ui.button("打开本地插件目录").clicked() {
                let dir = crate::config::mods_dir();
                let _ = std::fs::create_dir_all(&dir);
                open_in_explorer(&dir.to_string_lossy());
            }
        });

        if let Some(id) = remove_id {
            if let Err(e) = crate::mods::remove_installed_mod(&id) {
                self.status = e;
            } else {
                self.working.mods.enabled_ids.retain(|x| x != &id);
                self.installed_mods = crate::mods::list_installed_mods();
                changed = true;
                self.status = format!("已卸载插件：{id}");
            }
        }
        ui.add_space(CARD_GAP);

        card(ui, Some("从 GitHub 自选拉取品牌插件"), |ui| {
            ui.horizontal(|ui| {
                ui.add_sized(egui::vec2(48.0, 22.0), egui::Label::new("插件源"));
                let input_w = (ui.available_width() - 118.0).max(180.0);
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.working.mods.registry_url)
                            .desired_width(input_w),
                    )
                    .changed()
                {
                    changed = true;
                }
                let fetching = self.registry_rx.is_some();
                if ui
                    .add_enabled(
                        !fetching,
                        egui::Button::new(if fetching { "拉取中..." } else { "拉取插件列表" }),
                    )
                    .clicked()
                {
                    let url = self.working.mods.registry_url.clone();
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.registry_rx = Some(rx);
                    let wake = self.shared.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::mods::fetch_registry(&url));
                        wake.wake_ui();
                    });
                }
            });

            let mut install_req: Option<RegistryEntry> = None;
            if let Some(res) = &self.registry_result {
                ui.add_space(8.0);
                match res {
                    Ok(reg) => {
                        let installing = self.mod_install_rx.is_some();
                        for entry in &reg.mods {
                            let is_installed = self.installed_mods.iter().any(|m| m.id == entry.id);
                            let mfr_l = mfr.to_ascii_lowercase();
                            let mdl_l = model.to_ascii_lowercase();
                            let recommended = entry.match_manufacturers.iter().any(|p| {
                                let p = p.to_ascii_lowercase();
                                p == "*" || (!p.is_empty() && (mfr_l.contains(&p) || mdl_l.contains(&p)))
                            });
                            ui.horizontal_wrapped(|ui| {
                                let btn_text = if is_installed { "重新拉取" } else { "拉取安装" };
                                if ui
                                    .add_enabled(!installing, egui::Button::new(btn_text).small())
                                    .clicked()
                                {
                                    install_req = Some(entry.clone());
                                }
                                ui.label(egui::RichText::new(&entry.name).strong());
                                ui.label(
                                    egui::RichText::new(format!("[{} v{}]", entry.brand, entry.version))
                                        .size(11.5)
                                        .weak(),
                                );
                                if recommended {
                                    ui.label(
                                        egui::RichText::new("推荐本机")
                                            .size(11.5)
                                            .color(egui::Color32::from_rgb(0x2E, 0x9E, 0x5B)),
                                    );
                                }
                            });
                            if !entry.description.is_empty() {
                                hint(ui, &entry.description);
                            }
                            ui.add_space(4.0);
                        }
                    }
                    Err(e) => {
                        hint_warn(ui, &format!("拉取插件目录失败：{e}"));
                    }
                }
            } else {
                ui.add_space(4.0);
                hint(ui, "点击「拉取插件列表」从 GitHub 获取最新品牌电源模式 Mod；也可直接将自定义 .json 放入本地插件目录。");
            }
            if let Some(entry) = install_req {
                self.start_install_mod(entry);
            }
        });

        if changed {
            self.mark_dirty();
        }
    }

    fn start_install_mod(&mut self, entry: RegistryEntry) {
        if self.mod_install_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.mod_install_rx = Some(rx);
        let wake = self.shared.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::mods::install_remote_mod(&entry));
            wake.wake_ui();
        });
    }

    fn general_tab(&mut self, ui: &mut egui::Ui) {
        page_header(ui, "通用与日志", "自启、托盘图标、OSD 提示以及日志输出设置。");

        let mut changed = false;
        let mut autostart_after = None;

        card(ui, Some("基础行为"), |ui| {
            let mut auto = self.autostart_enabled;
            if ui.checkbox(&mut auto, "随 Windows 登录自动启动").changed() {
                autostart_after = Some(auto);
                changed = true;
            }
            changed |= ui
                .checkbox(&mut self.working.show_tray_icon, "在系统托盘显示图标")
                .changed();
            changed |= ui
                .checkbox(&mut self.working.osd.enabled, "切换档位时显示底部 OSD 提示")
                .changed();
            if self.working.osd.enabled {
                ui.horizontal(|ui| {
                    ui.label("OSD 停留时长");
                    let mut secs = (self.working.osd.duration_ms as f32 / 1000.0).clamp(1.0, 20.0);
                    if ui.add(egui::Slider::new(&mut secs, 1.0..=20.0).suffix(" 秒")).changed() {
                        self.working.osd.duration_ms = (secs * 1000.0).round() as u32;
                        changed = true;
                    }
                });
            }
        });
        ui.add_space(CARD_GAP);

        card(ui, Some("日志与配置"), |ui| {
            changed |= ui
                .checkbox(&mut self.working.log.console, "显示实时日志命令提示符窗口")
                .changed();
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_sized(egui::vec2(64.0, 22.0), egui::Label::new("日志目录"));
                let dir_w = (ui.available_width() - 104.0).max(180.0);
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut self.working.log.directory)
                            .desired_width(dir_w)
                            .hint_text("留空 = %LOCALAPPDATA%\\EcoQoS_WinMod"),
                    )
                    .changed();
                if ui.button("选择目录...").clicked() {
                    if let Some(dir) = pick_folder() {
                        self.working.log.directory = dir;
                        changed = true;
                    }
                }
            });
            ui.add_space(6.0);
            if ui.button("打开配置目录").clicked() {
                open_in_explorer(&config::data_dir().to_string_lossy());
            }
        });

        if changed {
            self.mark_dirty();
        }
        if let Some(enabled) = autostart_after {
            self.working.start_with_windows = enabled;
            self.autostart_enabled = enabled;
            self.apply_autostart(enabled);
        }
    }

    fn about_tab(&mut self, ui: &mut egui::Ui) {
        if let Some(rx) = &self.update_rx {
            if let Ok(res) = rx.try_recv() {
                self.update_result = Some(res);
                self.update_rx = None;
            }
        }

        let (mfr, model) = crate::mods::machine_identity();
        let topo = crate::topology::resolve_current(&self.working.topology);

        page_header(
            ui,
            "关于 EcoQoS WinMod",
            "任意 Windows 笔记本通用的免管理员权限混合核调度与智能显示切换工具。",
        );

        card(ui, Some("软件与设备信息"), |ui| {
            egui::Grid::new("about-info-grid")
                .num_columns(2)
                .spacing(egui::vec2(14.0, 6.0))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("当前版本").strong());
                    ui.label(concat!("v", env!("CARGO_PKG_VERSION")));
                    ui.end_row();

                    ui.label(egui::RichText::new("设备型号").strong());
                    ui.label(format!("{mfr} · {model}"));
                    ui.end_row();

                    ui.label(egui::RichText::new("处理器拓扑").strong());
                    ui.label(format!("{}  —  {}", topo.cpu_brand, topo.summary()));
                    ui.end_row();

                    ui.label(egui::RichText::new("GitHub 仓库").strong());
                    if ui.link(crate::updater::REPO_URL).clicked() {
                        crate::updater::open_url(crate::updater::REPO_URL);
                    }
                    ui.end_row();
                });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("打开 GitHub 主页").clicked() {
                    crate::updater::open_url(crate::updater::REPO_URL);
                }
                if ui.button("打开 Releases 发布页").clicked() {
                    crate::updater::open_url(crate::updater::RELEASES_URL);
                }
            });
        });
        ui.add_space(CARD_GAP);

        card(ui, Some("检查更新（GitHub Releases）"), |ui| {
            let checking = self.update_rx.is_some();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !checking,
                        egui::Button::new(if checking { "正在检查更新..." } else { "立即检查更新" }),
                    )
                    .clicked()
                {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.update_rx = Some(rx);
                    self.update_result = None;
                    let wake = self.shared.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::updater::check_latest(env!("CARGO_PKG_VERSION")));
                        wake.wake_ui();
                    });
                }
                hint(ui, "通过系统 WinHTTP 联网检查（自动遵循系统代理，不上传本地数据）。");
            });

            if let Some(result) = &self.update_result {
                ui.add_space(8.0);
                match result {
                    Ok(info) => {
                        if info.is_newer {
                            status_row(
                                ui,
                                &format!("发现新版本 {}（发布日期：{}）", info.tag_name, info.published_at),
                                false,
                            );
                            ui.add_space(6.0);
                            if ui.button("前往 GitHub 下载新版本").clicked() {
                                crate::updater::open_url(&info.html_url);
                            }
                        } else {
                            status_row(
                                ui,
                                &format!("当前已是最新版本（线上最新：{}）", info.tag_name),
                                true,
                            );
                        }
                        if !info.body.trim().is_empty() {
                            ui.add_space(6.0);
                            egui::ScrollArea::vertical()
                                .id_salt("ecoqos-update-notes")
                                .max_height(150.0)
                                .show(ui, |ui| {
                                    ui.label(egui::RichText::new(info.body.trim()).size(12.0));
                                });
                        }
                    }
                    Err(e) => hint_warn(ui, &format!("检查更新失败：{e}")),
                }
            }
        });
        ui.add_space(CARD_GAP);

        card(ui, Some("开源许可与上游致谢"), |ui| {
            ui.label("基于 GNU GPL-3.0 协议开源发布。");
            hint(
                ui,
                "脱胎于 Aragamiz/MP14tools（受 YingQiu0871/MP14tools 与 leehyukshuai/Meow-Box 启发），独立重构为跨品牌 Intel / AMD 通用省电与显示调度工具。",
            );
        });
    }

    fn start_app_sampling(&mut self) {
        if self.apps_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.apps_rx = Some(rx);
        let wake = self.shared.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::efficiency::sample_running_apps());
            wake.wake_ui();
        });
    }

    fn show_app_picker_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.apps_rx {
            if let Ok(apps) = rx.try_recv() {
                self.running_apps = apps;
                self.apps_rx = None;
            }
        }
        if !self.app_picker_open {
            return;
        }
        let mut open = self.app_picker_open;
        let mut added = false;
        let loading = self.apps_rx.is_some();

        egui::Window::new("选择运行中的应用（按 CPU 使用率排序）")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(egui::vec2(580.0, 440.0))
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("搜索");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.app_search)
                            .desired_width(210.0)
                            .hint_text("输入窗口名或 .exe..."),
                    );
                    ui.checkbox(&mut self.apps_windowed_only, "仅显示有窗口的应用");
                    if ui
                        .add_enabled(!loading, egui::Button::new(if loading { "采样中..." } else { "重新采样 CPU" }))
                        .clicked()
                    {
                        self.start_app_sampling();
                    }
                });
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);

                if loading && self.running_apps.is_empty() {
                    hint(ui, "正在采样实时 CPU 使用率...");
                } else {
                    let filter = self.app_search.trim().to_lowercase();
                    egui::ScrollArea::vertical()
                        .id_salt("ecoqos-app-picker")
                        .max_height((ui.available_height() - 32.0).max(200.0))
                        .show(ui, |ui| {
                            for app in &self.running_apps {
                                if self.apps_windowed_only && !app.has_window {
                                    continue;
                                }
                                if !filter.is_empty() {
                                    let hit = app.exe_name.to_lowercase().contains(&filter)
                                        || app
                                            .window_title
                                            .as_deref()
                                            .map(|t| t.to_lowercase().contains(&filter))
                                            .unwrap_or(false);
                                    if !hit {
                                        continue;
                                    }
                                }
                                let already = self.working.efficiency.core_rules.iter().any(|r| {
                                    r.process.eq_ignore_ascii_case(&app.exe_name)
                                        || r.process.eq_ignore_ascii_case(
                                            app.exe_name.strip_suffix(".exe").unwrap_or(&app.exe_name),
                                        )
                                });
                                ui.horizontal(|ui| {
                                    if already {
                                        ui.add_enabled(false, egui::Button::new("已添加").small());
                                    } else if ui.small_button("+ 添加").clicked() {
                                        self.working.efficiency.core_rules.push(config::CoreRule {
                                            process: app.exe_name.clone(),
                                            ..config::CoreRule::default()
                                        });
                                        added = true;
                                    }
                                    ui.label(
                                        egui::RichText::new(format!("CPU {:4.1}%", app.cpu_percent))
                                            .monospace()
                                            .size(12.0)
                                            .strong(),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!("{} 进程", app.proc_count))
                                            .size(11.5)
                                            .weak(),
                                    );
                                    let label = match &app.window_title {
                                        Some(t) => format!("{t}  ({})", app.exe_name),
                                        None => app.exe_name.clone(),
                                    };
                                    ui.label(egui::RichText::new(label).size(12.5));
                                });
                                ui.add_space(3.0);
                            }
                        });
                }
            });

        self.app_picker_open = open;
        if added {
            self.mark_dirty();
        }
    }
}

impl eframe::App for SettingsApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.decorate_window(ctx);
        self.handle_shared_signals(ctx);

        if ctx.input(|i| i.viewport().close_requested())
            && !self.shared.exit_requested.load(Ordering::SeqCst)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        if let Some(since) = self.dirty_since {
            if since.elapsed() >= SAVE_DEBOUNCE {
                self.save();
            } else {
                ctx.request_repaint_after(SAVE_DEBOUNCE);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::left("navigation")
            .exact_size(196.0)
            .resizable(false)
            .show(ui, |ui| self.sidebar(ui));

        egui::CentralPanel::default_margins().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                Tab::Power => self.power_tab(ui),
                Tab::Display => self.display_tab(ui),
                Tab::Topology => self.topology_tab(ui),
                Tab::Mods => self.mods_tab(ui),
                Tab::General => self.general_tab(ui),
                Tab::About => self.about_tab(ui),
            });
        });

        self.show_app_picker_window(ui.ctx());

        if matches!(self.tab, Tab::Power | Tab::Display | Tab::Mods) {
            ui.ctx().request_repaint_after(Duration::from_secs(2));
        }
    }
}

fn page_header(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(egui::RichText::new(title).size(21.0).strong());
    ui.add_space(3.0);
    ui.label(egui::RichText::new(subtitle).size(12.5).weak());
    ui.add_space(14.0);
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(12.0).weak());
}

fn hint_warn(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(12.0)
            .color(egui::Color32::from_rgb(0xD1, 0x74, 0x2B)),
    );
}

fn card<R>(ui: &mut egui::Ui, title: Option<&str>, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let (fill, stroke) = if ui.visuals().dark_mode {
        (
            egui::Color32::from_rgb(0x2A, 0x2A, 0x2A),
            egui::Color32::from_rgb(0x3C, 0x3C, 0x3C),
        )
    } else {
        (egui::Color32::WHITE, egui::Color32::from_rgb(0xE4, 0xE4, 0xE4))
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, stroke))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if let Some(title) = title {
                ui.label(egui::RichText::new(title).strong().size(14.0));
                ui.add_space(5.0);
            }
            add(ui)
        })
        .inner
}

fn profile_row(
    ui: &mut egui::Ui,
    name: &str,
    rates: &[u32],
    profile: &mut config::Profile,
    changed: &mut bool,
) {
    ui.label(egui::RichText::new(name).strong().size(12.5));

    ui.horizontal(|ui| {
        if ui.selectable_label(profile.refresh == 0, "不动").clicked() && profile.refresh != 0 {
            profile.refresh = 0;
            *changed = true;
        }
        for &hz in rates {
            let selected = profile.refresh == hz;
            if ui.selectable_label(selected, format!("{hz} Hz")).clicked() && !selected {
                profile.refresh = hz;
                *changed = true;
            }
        }
    });

    ui.horizontal(|ui| {
        for (val, label) in [(None, "不动"), (Some(true), "开"), (Some(false), "关")] {
            if ui.selectable_label(profile.hdr == val, label).clicked() && profile.hdr != val {
                profile.hdr = val;
                *changed = true;
            }
        }
    });
    ui.end_row();
}

fn nav_item(ui: &mut egui::Ui, selected: bool, label: &str) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let radius = egui::CornerRadius::same(6);
        let visuals = ui.style().interact_selectable(&response, selected);
        if selected {
            ui.painter()
                .rect_filled(rect, radius, ui.visuals().selection.bg_fill);
            let bar = egui::Rect::from_center_size(
                rect.left_center() + egui::vec2(4.0, 0.0),
                egui::vec2(3.0, 16.0),
            );
            ui.painter()
                .rect_filled(bar, egui::CornerRadius::same(2), egui::Color32::WHITE);
        } else if response.hovered() {
            ui.painter().rect_filled(rect, radius, visuals.weak_bg_fill);
        }
        let color = if selected {
            egui::Color32::WHITE
        } else {
            ui.visuals().text_color()
        };
        ui.painter().text(
            rect.left_center() + egui::vec2(14.0, 0.0),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.0),
            color,
        );
    }
    response
}

fn status_row(ui: &mut egui::Ui, label: &str, ok: bool) {
    let color = if ok {
        egui::Color32::from_rgb(0x2E, 0x9E, 0x5B)
    } else {
        egui::Color32::from_rgb(0xD1, 0x74, 0x2B)
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 14.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.0, color);
        ui.label(egui::RichText::new(label).size(12.5));
    });
}

fn open_in_explorer(path: &str) {
    let op = w!("open");
    let file = crate::win::wide(path);
    unsafe {
        let _ = windows::Win32::UI::Shell::ShellExecuteW(
            None,
            op,
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

fn pick_folder() -> Option<String> {
    let title = crate::win::wide("选择日志目录");
    let mut info = BROWSEINFOW {
        lpszTitle: PCWSTR(title.as_ptr()),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
        ..Default::default()
    };
    unsafe {
        let pidl = SHBrowseForFolderW(&mut info);
        if pidl.is_null() {
            return None;
        }
        let mut buf = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl, &mut buf).as_bool();
        windows::Win32::System::Com::CoTaskMemFree(Some(pidl as *const _));
        if !ok {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

unsafe fn apply_dwm<T>(window: windows::Win32::Foundation::HWND, attr: DWMWINDOWATTRIBUTE, val: &T) {
    let _ = DwmSetWindowAttribute(
        window,
        attr,
        val as *const T as *const core::ffi::c_void,
        std::mem::size_of::<T>() as u32,
    );
}

fn system_uses_light_theme() -> bool {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
        REG_VALUE_TYPE,
    };
    unsafe {
        let subkey = crate::win::wide(
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        );
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), Some(0), KEY_READ, &mut key)
            .is_err()
        {
            return false;
        }
        let name = crate::win::wide("AppsUseLightTheme");
        let mut kind = REG_VALUE_TYPE(0);
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut kind),
            Some(&mut value as *mut u32 as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(key);
        ok && kind == REG_DWORD && value != 0
    }
}

fn install_fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    for (name, path) in [
        ("segoe_ui", r"C:\Windows\Fonts\segoeui.ttf"),
        ("yahei", r"C:\Windows\Fonts\msyh.ttc"),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            defs.font_data.insert(
                name.to_string(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            if let Some(fam) = defs.families.get_mut(&egui::FontFamily::Proportional) {
                fam.push(name.to_string());
            }
        }
    }
    // Put Segoe UI and YaHei ahead of egui's bundled Latin font so Chinese renders crisply.
    if let Some(fam) = defs.families.get_mut(&egui::FontFamily::Proportional) {
        fam.retain(|f| f != "segoe_ui" && f != "yahei");
        if defs.font_data.contains_key("yahei") {
            fam.insert(0, "yahei".to_string());
        }
        if defs.font_data.contains_key("segoe_ui") {
            fam.insert(0, "segoe_ui".to_string());
        }
    }
    ctx.set_fonts(defs);
}

fn apply_visuals(ctx: &egui::Context, dark: bool) {
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.selection.bg_fill = egui::Color32::from_rgb(0x1F, 0x6F, 0xEB);
    visuals.selection.stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);
    ctx.set_visuals(visuals);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 7.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 24.0;
    });
}

pub fn run(shared: Arc<Shared>) -> eframe::Result<()> {
    let icon = egui::IconData {
        rgba: crate::icon::rgba(64),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_icon(icon)
            .with_inner_size([920.0, 660.0])
            .with_min_inner_size([780.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native(
        WINDOW_TITLE,
        options,
        Box::new(move |ctx| Ok(Box::new(SettingsApp::new(ctx, shared)))),
    )
}
