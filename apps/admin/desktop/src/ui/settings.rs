use super::{
    card, cfg_checkbox, cfg_combo, cfg_text, danger_button, hint, pill, primary_button,
    secondary_button, section_title, show_password, ACCENT, ACCENT_ALT, CARD_ALT, ERR, MUTED, OK,
    WARN,
};
use crate::app::{AdminApp, ConfirmAction};
use eframe::egui;
use egui::RichText;

const DEFAULT_ARTIFACT_TEMPLATE: &str =
    "{Product}_{Platform}_v{Version}_b{VersionCode}_{Time}{Dev}";

pub fn draw(ui: &mut egui::Ui, app: &mut AdminApp) {
    let busy = app.busy();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            section_title(ui, "设置", "项目管理、Web 服务、构建默认值与 AI 诊断");
            hint(ui, "项目设置按项目独立保存；AI 和 Web 服务为全局配置。");
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if busy {
                pill(ui, "任务运行中，写入已锁定", WARN);
            } else if app.save_error.is_some() {
                pill(ui, "配置保存失败", ERR);
            } else if app.config_loaded && app.config != app.saved_config {
                pill(ui, "正在自动保存", ACCENT);
            } else {
                pill(ui, "配置已同步", OK);
            }
        });
    });
    ui.add_space(10.0);

    super::sections(
        ui,
        "settings",
        &["项目管理", "Web 服务", "命名与归档", "网络与 AI"],
        |ui, tab| {
            ui.add_enabled_ui(!busy, |ui| match tab {
                0 => project_management(ui, app),
                1 => server_settings(ui, app),
                2 => naming_and_archive(ui, app),
                _ => network_and_ai(ui, app),
            });

            if busy {
                ui.add_space(8.0);
                hint(
                    ui,
                    "构建、环境检测或版本更新运行/排队期间，服务端拒绝修改项目配置。请停止任务后再编辑。",
                );
            }
        },
    );
}

fn project_management(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("项目").strong().size(16.0));
            pill(ui, &format!("{} 个项目", app.projects.len()), ACCENT);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(primary_button("新建项目")).clicked() {
                    app.add_project();
                }
            });
        });
        hint(
            ui,
            "切换项目会重新扫描该项目的 Profile、节点、仓库和运行状态。",
        );
        ui.add_space(6.0);

        let projects = app.projects.clone();
        let mut switch_to = None;
        let mut delete_project = None;
        egui::Frame::new()
            .fill(CARD_ALT)
            .corner_radius(7.0)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                for project in &projects {
                    let id = project["id"].as_str().unwrap_or("");
                    let name = project["name"].as_str().unwrap_or("未命名项目");
                    let slug = project["slug"].as_str().unwrap_or("");
                    let enabled = project["enabled"].as_bool().unwrap_or(true);
                    let selected = app.selected_project_id == id;
                    ui.horizontal(|ui| {
                        let label = format!("{name}  ·  /p/{slug}");
                        if ui
                            .selectable_label(
                                selected,
                                RichText::new(label).strong().color(if selected {
                                    ACCENT
                                } else {
                                    MUTED
                                }),
                            )
                            .clicked()
                            && !selected
                        {
                            switch_to = Some(id.to_owned());
                        }
                        pill(
                            ui,
                            if enabled { "已启用" } else { "已停用" },
                            if enabled { OK } else { WARN },
                        );
                        if selected {
                            pill(ui, "当前项目", ACCENT_ALT);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(danger_button("删除")).clicked() {
                                delete_project = Some((id.to_owned(), name.to_owned()));
                            }
                        });
                    });
                }
                if projects.is_empty() {
                    hint(ui, "尚未创建项目。");
                }
            });
        if let Some(id) = switch_to {
            app.select_project(&id);
        }
        if let Some((id, name)) = delete_project {
            app.confirm = Some(crate::app::ConfirmDialog {
                title: "删除项目".into(),
                text: format!(
                    "删除项目“{name}”的配置？Unity 工程和已生成文件不会被删除。此操作不可撤销。"
                ),
                action: ConfirmAction::DeleteProject(id),
            });
        }

        ui.add_space(10.0);
        ui.label(RichText::new("当前项目信息").strong());
        egui::Grid::new("project-metadata-grid")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label(RichText::new("项目名称").small().color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut app.project_meta_name)
                        .desired_width(320.0)
                        .char_limit(100),
                );
                ui.end_row();

                ui.label(RichText::new("链接标识").small().color(MUTED));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.project_meta_slug)
                            .desired_width(320.0)
                            .char_limit(64),
                    );
                    hint(ui, "仅字母、数字、_、-；修改后旧 URL 失效");
                });
                ui.end_row();

                ui.label(RichText::new("用户页面").small().color(MUTED));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut app.project_meta_enabled, "启用用户页面与构建入口");
                    let slug = app.project_meta_slug.trim();
                    if !slug.is_empty() {
                        hint(ui, format!("{}/p/{slug}", app.base_url));
                    }
                });
                ui.end_row();
            });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.add(primary_button("保存项目信息")).clicked() {
                app.save_project_metadata();
            }
            if ui.add(secondary_button("打开用户网页")).clicked() {
                app.open_user_website();
            }
            hint(ui, "项目名称、slug 与启停状态保存在根配置中。");
        });
    });
}

fn server_settings(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("全局 Web 服务").strong().size(16.0));
            hint(
                ui,
                "用户 Web、项目页面与构建 API 共用此监听地址，启动时自动分配空闲端口",
            );
        });
        ui.add_space(5.0);
        let current_port = app
            .base_url
            .rsplit(':')
            .next()
            .unwrap_or_default()
            .to_owned();
        egui::Grid::new("server-settings-grid")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label(RichText::new("本机访问").small().color(MUTED));
                hint(ui, "始终允许本机通过 127.0.0.1 访问");
                ui.end_row();

                ui.label(RichText::new("局域网访问").small().color(MUTED));
                ui.checkbox(&mut app.root_lan_enabled, "允许局域网设备访问用户网页");
                ui.end_row();

                if app.root_lan_enabled {
                    ui.label(RichText::new("允许的网卡地址").small().color(MUTED));
                    ui.vertical(|ui| {
                        for address in app.available_lan_addresses.clone() {
                            let mut selected = app.root_lan_addresses.contains(&address);
                            if ui.checkbox(&mut selected, &address).changed() {
                                if selected {
                                    app.root_lan_addresses.push(address);
                                } else {
                                    app.root_lan_addresses.retain(|entry| entry != &address);
                                }
                            }
                        }
                        if app.available_lan_addresses.is_empty() {
                            hint(ui, "未检测到已启用的本机私有 IPv4 地址。请检查网卡后重启管理端。");
                        } else {
                            hint(ui, "127.0.0.1 始终可用；选中地址同时使用当前动态端口监听，仅包含当前已启用的私有 IPv4 网卡。");
                        }
                    });
                    ui.end_row();
                }

                ui.label(RichText::new("监听端口").small().color(MUTED));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("动态分配").strong().color(OK));
                    hint(
                        ui,
                        format!(
                            "当前端口 {current_port}；每次启动由系统选择空闲端口，重启后地址可能变化"
                        ),
                    );
                });
                ui.end_row();
            });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.add(primary_button("保存服务设置")).clicked() {
                app.save_server_settings();
            }
            hint(
                ui,
                format!("当前管理端地址：{} · 用户端首页 /", app.base_url),
            );
        });
        if app.server_restart_note {
            ui.add_space(5.0);
            ui.label(
                RichText::new("局域网监听设置已更改，重启管理端后生效。")
                    .small()
                    .color(WARN),
            );
        }
    });
}

fn naming_and_archive(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("命名、归档与构建默认值").strong().size(16.0));
            hint(ui, "节点未单独覆盖时使用这里的默认值");
        });
        ui.add_space(5.0);
        egui::Grid::new("naming-defaults-grid")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label(RichText::new("成品命名模板").small().color(MUTED));
                ui.vertical(|ui| {
                    cfg_text(
                        ui,
                        app,
                        &["artifactNameTemplate"],
                        DEFAULT_ARTIFACT_TEMPLATE,
                        620.0,
                    );
                    hint(
                        ui,
                        "占位符：{Product} {Company} {Platform} {Profile} {Version} {VersionCode} {Time} {Dev}",
                    );
                });
                ui.end_row();

                ui.label(RichText::new("构建号").small().color(MUTED));
                ui.horizontal(|ui| {
                    cfg_text(ui, app, &["buildNumber"], "-1", 150.0);
                    hint(ui, "-1 为自动递增 AndroidBundleVersionCode；正数固定构建号");
                });
                ui.end_row();

                ui.label(RichText::new("Android 默认目标").small().color(MUTED));
                cfg_combo(
                    ui,
                    app,
                    &["defaultAndroidBuildKind"],
                    "settings-android-kind",
                    &[
                        ("apk", "APK 安装包"),
                        ("aab", "AAB（Google Play）"),
                        ("gradleProject", "导出 Android Studio 工程"),
                    ],
                    "apk",
                    280.0,
                );
                ui.end_row();
            });

        ui.add_space(5.0);
        ui.horizontal_wrapped(|ui| {
            cfg_checkbox(
                ui,
                app,
                &["defaultAutoZip"],
                "默认自动压缩（Android 除外）",
                true,
            );
            cfg_checkbox(ui, app, &["defaultDevBuild"], "默认 DEV 调试包", false);
            cfg_checkbox(
                ui,
                app,
                &["defaultBuildAddressables"],
                "默认构建 Addressables",
                false,
            );
            cfg_checkbox(ui, app, &["stopOnError"], "失败后停止后续节点", true);
        });
        hint(
            ui,
            "节点级 autoZip / dev / buildAddressables / androidBuildKind 可独立覆盖这些默认值。",
        );
    });
}

fn network_and_ai(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("网络代理").strong().size(16.0));
            cfg_checkbox(ui, app, &["proxy", "enabled"], "启用代理", false);
            hint(ui, "用于 Android Gradle / AGP 依赖下载");
        });
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("代理地址").small().color(MUTED));
            cfg_text(ui, app, &["proxy", "host"], "127.0.0.1", 220.0);
            ui.label(RichText::new("端口").small().color(MUTED));
            cfg_text(ui, app, &["proxy", "port"], "10808", 100.0);
        });
    });

    ui.add_space(10.0);
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("AI 失败分析").strong().size(16.0));
            cfg_checkbox(ui, app, &["ai", "enabled"], "启用", false);
            hint(
                ui,
                "仅发送最近构建日志与必要上下文；API Key 保存在配置文件中",
            );
        });
        ui.add_space(5.0);
        egui::Grid::new("ai-settings-grid")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label(RichText::new("接口地址").small().color(MUTED));
                cfg_text(
                    ui,
                    app,
                    &["ai", "baseUrl"],
                    "https://api.deepseek.com",
                    400.0,
                );
                ui.end_row();

                ui.label(RichText::new("模型").small().color(MUTED));
                cfg_text(ui, app, &["ai", "model"], "deepseek-chat", 260.0);
                ui.end_row();

                ui.label(RichText::new("API Key").small().color(MUTED));
                ui.horizontal(|ui| {
                    let mut value = app.cfg_str(&["ai", "apiKey"]);
                    let visible = show_password(ui, "settings-ai-api-key");
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut value)
                            .desired_width(400.0)
                            .hint_text("sk-...")
                            .password(!visible),
                    );
                    if response.changed() {
                        app.set_cfg(&["ai", "apiKey"], serde_json::json!(value));
                    }
                    hint(ui, "建议使用独立、限额的 API Key");
                });
                ui.end_row();
            });
    });
}
