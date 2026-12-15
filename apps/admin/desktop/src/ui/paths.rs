use super::{
    card, cfg_checkbox, cfg_text, cfg_textarea, hint, pill, primary_button, secondary_button,
    section_title, ACCENT, ACCENT_ALT, CARD_ALT, ERR, MUTED, OK, WARN,
};
use crate::app::{AdminApp, PathScope};
use eframe::egui;
use egui::RichText;

pub fn draw(ui: &mut egui::Ui, app: &mut AdminApp) {
    section_title(
        ui,
        "路径配置",
        "管理当前项目的工程、构建工具、输出和检测路径",
    );
    let busy = app.busy();
    if busy {
        hint(ui, "任务运行中，路径配置已锁定");
    } else if app.save_error.is_some() {
        pill(ui, "配置保存失败", ERR);
    } else if app.config != app.saved_config {
        hint(ui, "正在自动保存…");
    } else {
        hint(ui, "修改按项目自动保存");
    }
    ui.add_space(10.0);
    super::sections(
        ui,
        "paths",
        &[
            "工程与 Profile",
            "Unity 引擎",
            "构建输出",
            "Android 工具",
            "环境检测",
            "应用路径",
            "项目快捷目录",
        ],
        |ui, tab| {
            ui.add_enabled_ui(!busy || tab >= 5, |ui| match tab {
                0 => project(ui, app),
                1 => engine_settings(ui, app),
                2 => output(ui, app),
                3 => android_tools(ui, app),
                4 => check_paths(ui, app),
                5 => application_paths(ui, app),
                _ => project_paths(ui, app),
            });
        },
    );
}

fn project(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.label(RichText::new("工程与 Profile").strong().size(16.0));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Unity 工程").small().color(MUTED));
            cfg_text(
                ui,
                app,
                &["projectPath"],
                "例如 D:\\UnityProject\\Game 或 ..\\..",
                500.0,
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Profile 目录").small().color(MUTED));
            cfg_text(
                ui,
                app,
                &["profileDir"],
                "留空使用 Assets/Settings/Build Profiles",
                420.0,
            );
            hint(ui, "附加目录会与默认目录一同递归扫描 .asset");
        });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !app.scanning_profiles() && !app.cfg_str(&["projectPath"]).trim().is_empty(),
                    primary_button("扫描 Profile"),
                )
                .clicked()
            {
                app.start_scan();
            }
            if ui.button("查看 Profile 列表").clicked() {
                app.page = crate::app::Page::Profiles;
                super::select_section(ui, "profiles", 0);
            }
            if app.scanning_profiles() {
                ui.spinner();
            }
        });
        if !app.scan_summary.is_empty() {
            hint(ui, &app.scan_summary);
        }
    });
}
fn output(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.label(RichText::new("构建输出与归档").strong().size(16.0));
        egui::Grid::new("output-paths")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label(RichText::new("构建输出根目录").small().color(MUTED));
                ui.horizontal_wrapped(|ui| {
                    cfg_text(ui, app, &["outputBase"], "留空使用 Builds", 360.0);
                    hint(ui, "相对 Unity 工程根目录");
                });
                ui.end_row();

                ui.label(RichText::new("成功归档目录").small().color(MUTED));
                cfg_text(ui, app, &["successDir"], "构建成功", 360.0);
                ui.end_row();
            });
    });
}
fn check_paths(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.label(RichText::new("环境检测路径").strong().size(16.0));
        hint(ui, "可独立于打包工程使用另一个工程副本");
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Unity 工程").small().color(MUTED));
            cfg_text(
                ui,
                app,
                &["check", "projectPath"],
                "例如 D:\\UnityProject\\Game 或 ..\\..",
                480.0,
            );
            if ui.small_button("使用构建工程").clicked() {
                let value = app.cfg_str(&["projectPath"]);
                app.set_cfg(&["check", "projectPath"], serde_json::json!(value));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Unity.exe").small().color(MUTED));
            cfg_text(
                ui,
                app,
                &["check", "unityExe"],
                "留空则使用构建引擎配置",
                480.0,
            );
            if ui.small_button("自动探测").clicked() {
                app.request_unity_detect();
            }
            if ui.small_button("使用构建 Unity 路径").clicked() {
                let value = app.cfg_str(&["engine", "unityExe"]);
                app.set_cfg(&["check", "unityExe"], serde_json::json!(value));
            }
        });
        unity_versions(ui, app, "check");
    });
}
fn unity_versions(ui: &mut egui::Ui, app: &mut AdminApp, scope: &str) {
    if !app.unity_options.is_empty() {
        let options = app.unity_options.clone();
        let current = app.cfg_str(&[scope, "unityExe"]);
        let selected_label = options
            .iter()
            .find(|entry| entry["path"].as_str() == Some(current.as_str()))
            .and_then(|entry| entry["version"].as_str())
            .unwrap_or("选择已探测版本");
        let mut chosen = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("已探测版本").small().color(MUTED));
            egui::ComboBox::from_id_salt("settings-unity-version")
                .selected_text(selected_label)
                .width(350.0)
                .show_ui(ui, |ui| {
                    for entry in &options {
                        let label = format!(
                            "{}  ·  {}",
                            entry["version"].as_str().unwrap_or("未知版本"),
                            entry["path"].as_str().unwrap_or("")
                        );
                        let path = entry["path"].as_str().unwrap_or("");
                        if ui.selectable_label(current == path, label).clicked() {
                            chosen = Some(path.to_owned());
                        }
                    }
                });
        });
        if let Some(path) = chosen {
            app.set_cfg(&[scope, "unityExe"], serde_json::json!(path));
        }
    }
}
fn engine_settings(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Unity 引擎").strong().size(16.0));
            hint(ui, "批处理模式用于常规打包，也可完全接管命令行模板");
        });
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("调用模式").small().color(MUTED));
            let mut mode = app.cfg_str(&["engine", "mode"]);
            if mode.is_empty() {
                mode = "batchmode".into();
            }
            if ui
                .selectable_label(mode == "batchmode", "Unity 批处理模式")
                .clicked()
            {
                app.set_cfg(&["engine", "mode"], serde_json::json!("batchmode"));
            }
            if ui
                .selectable_label(mode == "template", "自定义命令模板")
                .clicked()
            {
                app.set_cfg(&["engine", "mode"], serde_json::json!("template"));
            }
            pill(
                ui,
                if mode == "template" {
                    "模板模式"
                } else {
                    "batchmode"
                },
                if mode == "template" {
                    ACCENT_ALT
                } else {
                    ACCENT
                },
            );
        });

        if app.cfg_str(&["engine", "mode"]) == "template" {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("CLI 可执行文件").small().color(MUTED));
                let mut cli_path = app.cfg_str(&["engine", "cliPath"]);
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut cli_path)
                            .desired_width(500.0)
                            .hint_text("例如 G:\\Tools\\build.cmd"),
                    )
                    .changed()
                {
                    app.set_cfg(&["engine", "cliPath"], serde_json::json!(cli_path));
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new("命令模板").small().color(MUTED));
            cfg_textarea(
                ui,
                app,
                &["engine", "template"],
                "例如 {cli} --project {project} --profile {profilePath}",
                5,
            );
            hint(
                ui,
                "可用占位符：{cli} {project} {profilePath} {profileName} {target} {output} {product} {version} {versionCode} {log}",
            );
        } else {
            ui.label(RichText::new("Unity.exe").small().color(MUTED));
            cfg_text(
                ui,
                app,
                &["engine", "unityExe"],
                "Unity Editor 可执行文件",
                500.0,
            );
            unity_versions(ui, app, "engine");
            ui.add_space(4.0);
            cfg_checkbox(
                ui,
                app,
                &["engine", "nographics"],
                "无图形模式（-nographics）",
                true,
            );
            hint(
                ui,
                "批量构建建议启用 -nographics；首次导入或需要图形设备时可关闭。",
            );
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add(secondary_button("自动探测")).clicked() {
                app.request_unity_detect();
            }
            if ui.button("CLI 探测").clicked() {
                app.request_cli_probe();
            }
            if ui.button("CLI 打开工程").clicked() {
                app.request_cli_open();
            }
        });
        if !app.unity_version.is_empty() {
            ui.add_space(4.0);
            hint(
                ui,
                format!("当前扫描工程 Unity 版本：{}", app.unity_version),
            );
        }
    });
}

fn android_tools(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Android 工具目录").strong().size(16.0));
            hint(ui, "SDK / NDK / JDK 会作为环境变量注入 Unity 构建进程");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(primary_button("自动扫描")).clicked() {
                    app.request_android_scan();
                }
            });
        });
        ui.add_space(5.0);
        let project_id = app.selected_project_id.clone();
        for (label, key, placeholder) in [
            (
                "Android SDK",
                "sdk",
                "例如 C:\\Android\\Sdk，或 Unity PlaybackEngines/AndroidPlayer/SDK",
            ),
            (
                "Android NDK",
                "ndk",
                "例如 C:\\Android\\Sdk\\ndk\\27.2.12479018",
            ),
            (
                "Android JDK",
                "jdk",
                "例如 C:\\Program Files\\Unity\\Hub\\Editor\\...\\OpenJDK",
            ),
        ] {
            let current = app.cfg_str(&["androidTools", key]);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(label).small().color(MUTED));
                cfg_text(ui, app, &["androidTools", key], placeholder, 500.0);
                if ui
                    .add_enabled(!current.trim().is_empty(), egui::Button::new("打开目录"))
                    .clicked()
                {
                    app.open_folder(Some(project_id.clone()), &current);
                }
            });
        }
        hint(
            ui,
            "自动扫描顺序：系统环境变量 → Unity Editor 偏好 → Unity.exe 安装目录下的 PlaybackEngines。",
        );
    });
}

fn application_paths(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Application 路径").strong().size(16.0));
            hint(ui, "由 Unity Editor 采样，未采集项会显示可验证的本机估算");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("刷新路径").clicked() {
                    app.load_settings_paths();
                }
            });
        });
        if app.settings_paths_loading {
            ui.horizontal(|ui| {
                ui.spinner();
                hint(ui, "正在读取 Profile 与 Application 路径…");
            });
            return;
        }
        let Some(snapshot) = app.settings_paths.clone() else {
            hint(ui, "尚未读取路径。请先配置 Unity 工程并扫描 Profile。");
            return;
        };
        let profiles = snapshot["profiles"].as_array().cloned().unwrap_or_default();
        if profiles.is_empty() {
            hint(
                ui,
                "当前工程没有可用 Profile；请先在“Profile 与节点”中扫描。",
            );
            return;
        }
        let current_asset = app.settings_path_asset.clone();
        let selected_name = profiles
            .iter()
            .find(|profile| profile["assetPath"].as_str() == Some(current_asset.as_str()))
            .and_then(|profile| profile["name"].as_str())
            .or_else(|| snapshot["assetPath"].as_str())
            .unwrap_or("选择 Profile");
        let mut chosen_asset = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Profile").small().color(MUTED));
            egui::ComboBox::from_id_salt("settings-path-profile")
                .selected_text(selected_name)
                .width(360.0)
                .show_ui(ui, |ui| {
                    for profile in &profiles {
                        let path = profile["assetPath"].as_str().unwrap_or("");
                        if ui
                            .selectable_label(
                                current_asset == path,
                                profile["name"].as_str().unwrap_or(path),
                            )
                            .clicked()
                        {
                            chosen_asset = Some(path.to_owned());
                        }
                    }
                });
            hint(
                ui,
                snapshot["capturedAt"]
                    .as_str()
                    .map(|time| format!("采集时间：{time}"))
                    .unwrap_or_else(|| "尚未由 Unity 采集本次 Profile".into()),
            );
        });
        if let Some(asset) = chosen_asset {
            if asset != current_asset {
                app.settings_path_asset = asset;
                app.load_settings_paths();
            }
        }
        hint(
            ui,
            snapshot["context"]
                .as_str()
                .unwrap_or("本机 Unity Editor；Player 和移动设备的路径可能不同"),
        );
        ui.add_space(4.0);
        let asset_path = app.settings_path_asset.clone();
        let paths = snapshot["paths"].as_array().cloned().unwrap_or_default();
        egui::Frame::new()
            .fill(CARD_ALT)
            .corner_radius(6.0)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                if paths.is_empty() {
                    hint(ui, "没有可显示的路径。");
                }
                for entry in &paths {
                    let id = entry["id"].as_str().unwrap_or("");
                    let name = entry["name"].as_str().unwrap_or(id);
                    let path = entry["path"].as_str().unwrap_or("");
                    let exists = entry["exists"].as_bool().unwrap_or(false);
                    let source = entry["source"].as_str().unwrap_or("");
                    let note = entry["note"].as_str().unwrap_or("");
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).strong());
                        pill(
                            ui,
                            if exists { "可用" } else { "未生成" },
                            if exists { OK } else { WARN },
                        );
                        if ui
                            .add_enabled(
                                exists,
                                egui::Button::new(if entry["file"] == true {
                                    "打开所在目录"
                                } else {
                                    "打开"
                                }),
                            )
                            .clicked()
                        {
                            app.open_application_path(
                                PathScope::Active,
                                asset_path.clone(),
                                id.to_owned(),
                            );
                        }
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(if path.is_empty() {
                                "等待 Unity 采集"
                            } else {
                                path
                            })
                            .monospace()
                            .small()
                            .color(if exists { MUTED } else { WARN }),
                        )
                        .selectable(true),
                    );
                    if !source.is_empty() || !note.is_empty() {
                        hint(
                            ui,
                            if note.is_empty() {
                                source.to_owned()
                            } else {
                                format!("{source} · {note}")
                            },
                        );
                    }
                    ui.separator();
                }
            });
    });
}

fn project_paths(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("项目快捷目录").strong().size(16.0));
            hint(ui, "工程、Assets、Profile、输出、归档与仓库目录");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("刷新").clicked() {
                    app.load_settings_paths();
                }
            });
        });
        ui.add_space(4.0);
        let paths = app.settings_project_paths.clone();
        if paths.is_empty() {
            hint(ui, "请先配置并保存 Unity 工程路径。");
        } else {
            egui::Grid::new("settings-project-paths-grid")
                .num_columns(3)
                .spacing([12.0, 6.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.label(RichText::new("目录").small().color(MUTED));
                    ui.label(RichText::new("路径").small().color(MUTED));
                    ui.label(RichText::new("操作").small().color(MUTED));
                    ui.end_row();
                    for entry in &paths {
                        let id = entry["id"].as_str().unwrap_or("");
                        let name = entry["name"].as_str().unwrap_or(id);
                        let path = entry["path"].as_str().unwrap_or("");
                        let exists = entry["exists"].as_bool().unwrap_or(false);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(name).strong());
                            if !exists {
                                pill(ui, "未生成", WARN);
                            }
                        });
                        ui.add(
                            egui::Label::new(RichText::new(path).monospace().small().color(MUTED))
                                .truncate(),
                        )
                        .on_hover_text(path);
                        ui.add_enabled_ui(exists, |ui| {
                            if ui.small_button("打开").clicked() {
                                app.open_project_path(id);
                            }
                        });
                        ui.end_row();
                    }
                });
        }
        ui.add_space(6.0);
        hint(
            ui,
            "安装版配置目录：%APPDATA%\\com.unitybuildtool.admin\\config.json；升级与卸载默认保留此配置。",
        );
    });
}
