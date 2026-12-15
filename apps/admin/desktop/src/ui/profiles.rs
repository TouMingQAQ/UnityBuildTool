use super::{
    card, hint, pill, primary_button, secondary_button, section_title, show_password, ACCENT,
    ACCENT_ALT, CARD, CARD_ALT, ERR, MUTED, OK, WARN,
};
use crate::app::{AdminApp, ConfirmAction};
use eframe::egui;
use egui::RichText;
use serde_json::Value;

pub fn draw(ui: &mut egui::Ui, app: &mut AdminApp) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            section_title(
                ui,
                "Profile 与节点",
                "查看 Build Profile，配置平台、归档、签名与构建前版本步骤",
            );
            hint(
                ui,
                "拖拽节点可归组和排序，修改自动保存。勾选仅在当前构建组内生效。",
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.scan_summary.is_empty() {
                pill(ui, "未扫描", MUTED);
            } else {
                pill(ui, &format!("{} 个 Profile", app.profiles.len()), ACCENT);
            }
        });
    });
    ui.add_space(10.0);
    super::sections(
        ui,
        "profiles",
        &["Profile 列表", "打包节点与分组"],
        |ui, tab| {
            if tab == 0 {
                return profile_list(ui, app);
            }
            ui.horizontal_wrapped(|ui| {
                if ui.add(primary_button("添加打包节点")).clicked() {
                    app.open_build_editor(None, None);
                }
                if ui.add(secondary_button("新建构建组")).clicked() {
                    app.add_build_group();
                }
            });
            ui.add_space(6.0);
            let ungrouped = app.ungrouped_build_nodes();
            build_drop_card(ui, app, None, "未分组节点", ungrouped);
            let groups = app.build_groups();
            for group in groups {
                let id = group["id"].as_str().unwrap_or("").to_owned();
                let name = group["name"].as_str().unwrap_or("构建组").to_owned();
                let nodes = group["nodeIds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|id| app.build_nodes().into_iter().find(|node| node["id"] == *id))
                    .collect::<Vec<_>>();
                build_drop_card(ui, app, Some(&id), &name, nodes);
            }
            if app.build_nodes().is_empty() {
                card(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(20.0);
                        ui.label(RichText::new("尚无打包节点").size(20.0).strong());
                        hint(ui, "在路径配置中扫描 Profile 后添加打包节点。");
                        ui.add_space(20.0);
                    });
                });
            }
        },
    );
}

fn profile_list(ui: &mut egui::Ui, app: &mut AdminApp) {
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("Profile 列表（{}）", app.profiles.len()))
                    .strong()
                    .size(16.0),
            );
            if app.scanning_profiles() {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("前往路径配置").clicked() {
                    app.page = crate::app::Page::Paths;
                    super::select_section(ui, "paths", 0);
                }
            });
        });
        if !app.scan_summary.is_empty() {
            ui.add_space(5.0);
            egui::Frame::new()
                .fill(CARD_ALT)
                .corner_radius(6.0)
                .inner_margin(egui::Margin::same(9))
                .show(ui, |ui| {
                    ui.label(RichText::new(&app.scan_summary).small().color(MUTED));
                    if !app.ignored_profiles.is_empty() {
                        ui.label(
                            RichText::new(format!(
                                "已忽略不支持目标的 Profile：{}",
                                app.ignored_profiles
                                    .iter()
                                    .map(|profile| format!(
                                        "{} ({})",
                                        profile["name"].as_str().unwrap_or("未命名"),
                                        profile["targetName"].as_str().unwrap_or("未知")
                                    ))
                                    .collect::<Vec<_>>()
                                    .join("、")
                            ))
                            .small()
                            .color(WARN),
                        );
                    }
                });
        }
        ui.add_space(8.0);
        if app.profiles.is_empty() {
            profile_table(ui, &[], app.scanning_profiles());
            return;
        }
        if !app
            .profiles
            .iter()
            .any(|p| p["assetPath"] == app.version_tab)
        {
            app.version_tab = app.profiles[0]["assetPath"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
        }
        ui.horizontal_wrapped(|ui| {
            for profile in &app.profiles {
                let path = profile["assetPath"].as_str().unwrap_or_default();
                let name = profile["name"].as_str().unwrap_or("未命名");
                let dirty = app.versions.get(path).is_some_and(version_changed);
                let label = if dirty {
                    format!("{name} *")
                } else {
                    name.to_owned()
                };
                if ui
                    .selectable_label(app.version_tab == path, label)
                    .on_hover_text(path)
                    .clicked()
                {
                    app.version_tab = path.to_owned();
                }
            }
        });
        ui.separator();
        let Some(profile) = app
            .profiles
            .iter()
            .find(|p| p["assetPath"] == app.version_tab)
        else {
            return;
        };
        profile_table(ui, std::slice::from_ref(profile), false);
        let android = profile["target"] == 13;
        let busy = app.busy() || app.scanning_profiles();
        let Some(draft) = app.versions.get_mut(&app.version_tab) else {
            app.request_profile_version(false);
            ui.spinner();
            return;
        };
        let action = ui
            .push_id(&app.version_tab, |ui| {
                version_form(ui, draft, android, busy)
            })
            .inner;
        if let Some(save) = action {
            app.request_profile_version(save);
        }
    });
}

fn version_changed(draft: &crate::app::ProfileVersion) -> bool {
    draft.source["revision"].is_string()
        && (draft.source["bundleVersion"] != draft.version.trim()
            || (draft.source["versionCodeEditable"] == true
                && draft.source["versionCode"] != draft.code.trim()))
}

fn version_form(
    ui: &mut egui::Ui,
    draft: &mut crate::app::ProfileVersion,
    android: bool,
    busy: bool,
) -> Option<bool> {
    let mut action = None;
    ui.add_space(8.0);
    let editable = draft.source["versionEditable"] == true;
    let code_editable = android && draft.source["versionCodeEditable"] == true;
    if draft.source["initializesOverride"] == true {
        hint(
            ui,
            "当前继承项目设置。保存时会复制项目 Player Settings，为此 Profile 创建独立覆盖。",
        );
    } else if draft.source["fallback"] == true {
        hint(ui, "项目默认配置会直接修改工程的全局版本号。");
    } else if draft.source.is_object() && (!editable || (android && !code_editable)) {
        hint(
            ui,
            "缺少可单独写入的字段，请在 Unity 中启用该 Profile 的 Player Settings 覆盖后重新读取。",
        );
    }
    ui.add_enabled_ui(!draft.pending && !busy && editable, |ui| {
        ui.horizontal(|ui| {
            ui.label("版本号");
            ui.add(egui::TextEdit::singleline(&mut draft.version).desired_width(220.0));
        });
        if android {
            ui.horizontal(|ui| {
                ui.label("Version Code");
                ui.add_enabled(
                    code_editable,
                    egui::TextEdit::singleline(&mut draft.code).desired_width(160.0),
                );
            });
        }
    });
    let valid_code = !code_editable
        || draft.source["versionCode"] == draft.code.trim()
        || matches!(draft.code.trim().parse::<i64>(), Ok(1..=2100000000));
    if !valid_code {
        ui.colored_label(WARN, "Version Code 请输入 1 至 2100000000 的整数");
    }
    if !draft.error.is_empty() {
        ui.colored_label(ERR, &draft.error);
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                !busy
                    && !draft.pending
                    && editable
                    && valid_code
                    && !draft.version.trim().is_empty()
                    && version_changed(draft),
                primary_button("保存版本"),
            )
            .clicked()
        {
            action = Some(true);
        }
        if ui
            .add_enabled(!draft.pending, secondary_button("重新读取"))
            .on_hover_text("放弃当前选项卡的未保存修改")
            .clicked()
        {
            action = Some(false);
        }
        if draft.pending {
            ui.spinner();
        }
    });
    action
}

fn profile_table(ui: &mut egui::Ui, profiles: &[Value], scanning: bool) {
    profile_row(ui, ["名称", "平台", "场景", "路径"], true);
    ui.separator();
    if profiles.is_empty() {
        let message = if scanning {
            "正在读取 Profile…"
        } else {
            "暂无 Profile，请在「路径配置 → 工程与 Profile」中扫描。"
        };
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 168.0),
            egui::Sense::hover(),
        );
        let text = ui.painter().layout(
            message.to_owned(),
            egui::TextStyle::Body.resolve(ui.style()),
            MUTED,
            rect.width(),
        );
        ui.painter()
            .galley(rect.center() - text.size() * 0.5, text, MUTED);
    }
    for profile in profiles {
        let scenes = profile["sceneCount"]
            .as_i64()
            .unwrap_or_default()
            .to_string();
        profile_row(
            ui,
            [
                profile["name"].as_str().unwrap_or("未命名"),
                profile["targetName"].as_str().unwrap_or(""),
                &scenes,
                profile["assetPath"].as_str().unwrap_or(""),
            ],
            false,
        );
    }
}

#[test]
fn profile_table_keeps_empty_body_and_fits_long_paths() {
    let ctx = egui::Context::default();
    let profile = serde_json::json!({"name":"Android", "targetName":"Android", "assetPath":"Assets/LongPath/".repeat(60)});
    for rows in [&[][..], std::slice::from_ref(&profile)] {
        ctx.run_ui(Default::default(), |ui| {
            ui.set_width(390.0);
            profile_table(ui, rows, false);
            assert!(ui.min_rect().width() <= 391.0);
            if rows.is_empty() {
                assert!(ui.min_rect().height() >= 192.0);
            }
        })
        .drop_without_applying_deltas();
    }
}

fn profile_row(ui: &mut egui::Ui, cells: [&str; 4], header: bool) {
    ui.horizontal(|ui| {
        let width = (ui.available_width() - ui.spacing().item_spacing.x * 3.0).max(0.0);
        for (text, share) in cells.into_iter().zip([0.27, 0.21, 0.1, 0.42]) {
            let label = if header {
                RichText::new(text).small().color(MUTED)
            } else {
                RichText::new(text)
            };
            ui.add_sized([width * share, 24.0], egui::Label::new(label).truncate())
                .on_hover_text(text);
        }
    });
}

fn build_drop_card(
    ui: &mut egui::Ui,
    app: &mut AdminApp,
    group_id: Option<&str>,
    group_name: &str,
    nodes: Vec<Value>,
) {
    let mut hovered_node: Option<String> = None;
    let frame = egui::Frame::new()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(31, 41, 55)))
        .corner_radius(9.0)
        .inner_margin(egui::Margin::same(13));
    let (response, payload) = ui.dnd_drop_zone::<String, _>(frame, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(group_name)
                    .strong()
                    .size(16.0)
                    .color(egui::Color32::WHITE),
            );
            pill(ui, &format!("{} 个节点", nodes.len()), ACCENT_ALT);
            if let Some(group_id) = group_id {
                let mut name = group_name.to_owned();
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut name)
                            .desired_width(ui.available_width().min(170.0))
                            .hint_text("分组名称"),
                    )
                    .changed()
                {
                    set_build_group_name(app, group_id, name.trim());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("删除分组").clicked() {
                        app.confirm = Some(crate::app::ConfirmDialog {
                            title: "删除构建组".into(),
                            text: format!("删除“{group_name}”？组内节点会保留并移到未分组。"),
                            action: ConfirmAction::DeleteBuildGroup(group_id.to_owned()),
                        });
                    }
                    if ui.small_button("添加节点").clicked() {
                        app.open_build_editor(None, Some(group_id));
                    }
                });
            }
        });
        ui.add_space(6.0);
        if nodes.is_empty() {
            let rect = ui
                .allocate_exact_size(egui::vec2(ui.available_width(), 48.0), egui::Sense::hover())
                .0;
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "空构建组 · 拖入节点或点击添加节点",
                egui::FontId::proportional(13.0),
                MUTED,
            );
        }
        for node in &nodes {
            let response = build_node_card(ui, app, node);
            if response.contains_pointer() {
                hovered_node = node["id"].as_str().map(str::to_owned);
            }
        }
    });
    if let Some(payload) = payload {
        app.move_build_node_before(&payload, group_id, hovered_node.as_deref());
    }
    response.response.on_hover_text("可将其他节点拖入此分组");
    ui.add_space(8.0);
}

fn build_node_card(ui: &mut egui::Ui, app: &mut AdminApp, node: &Value) -> egui::Response {
    let id = node["id"].as_str().unwrap_or("").to_owned();
    let target = node["target"].as_i64().unwrap_or(19);
    let android_capable = target == 13 || target == 0;
    let mut tags = Vec::new();
    if node["dev"].as_bool().unwrap_or(false) {
        tags.push(("DEV", WARN));
    }
    if node["buildAddressables"].as_bool().unwrap_or(false) {
        tags.push(("Addr", ACCENT_ALT));
    }
    if android_capable {
        match node["androidBuildKind"].as_str().unwrap_or("apk") {
            "aab" => tags.push(("AAB", OK)),
            "gradleProject" => tags.push(("AS 工程", ACCENT_ALT)),
            _ => {}
        }
    }
    if target != 13 && node["autoZip"].as_bool() == Some(false) {
        tags.push(("不压缩", WARN));
    }
    if !node["customBuildDir"].as_str().unwrap_or("").is_empty() {
        tags.push(("共享缓存", WARN));
    }
    if android_capable
        && (!node["keystoreName"].as_str().unwrap_or("").is_empty()
            || !node["keystorePass"].as_str().unwrap_or("").is_empty())
    {
        tags.push(("签名", OK));
    }
    if node["vcsGroupIds"]
        .as_array()
        .is_some_and(|groups| !groups.is_empty())
    {
        tags.push(("构建前 VCS", ACCENT));
    }
    let frame = egui::Frame::new()
        .fill(CARD_ALT)
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(30, 41, 59)))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(8, 6));
    frame
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.dnd_drag_source(
                    egui::Id::unique(("build-drag", id.as_str())),
                    id.clone(),
                    |ui| {
                        ui.label(RichText::new("⠿").color(MUTED))
                            .on_hover_text("拖动排序或归组");
                    },
                );
                pill(
                    ui,
                    node["targetName"].as_str().unwrap_or("未指定"),
                    if android_capable { OK } else { ACCENT_ALT },
                );
                let mut selected = app.build_selection.contains(&id);
                if ui.checkbox(&mut selected, "").changed() {
                    if selected {
                        app.build_selection.insert(id.clone());
                    } else {
                        app.build_selection.remove(&id);
                    }
                }
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(node["name"].as_str().unwrap_or("未命名节点"))
                            .strong()
                            .color(egui::Color32::WHITE),
                    );
                    ui.label(
                        RichText::new(
                            node["profileAssetPath"]
                                .as_str()
                                .unwrap_or("项目默认（跟随 Build Settings）"),
                        )
                        .small()
                        .color(MUTED),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (label, color) in &tags {
                            pill(ui, label, *color);
                        }
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("删除").clicked() {
                        app.confirm = Some(crate::app::ConfirmDialog {
                            title: "删除打包节点".into(),
                            text: format!(
                                "删除“{}”？工程文件和既有产物不会删除。",
                                node["name"].as_str().unwrap_or("未命名节点")
                            ),
                            action: ConfirmAction::DeleteBuildNode(id.clone()),
                        });
                    }
                    if ui.small_button("复制").clicked() {
                        app.clone_build_node(&id);
                    }
                    if ui.small_button("配置").clicked() {
                        app.open_build_editor(Some(&id), None);
                    }
                });
            });
        })
        .response
}

fn set_build_group_name(app: &mut AdminApp, id: &str, name: &str) {
    let mut groups = app.build_groups();
    if let Some(group) = groups
        .iter_mut()
        .find(|group| group["id"].as_str() == Some(id))
    {
        group["name"] = serde_json::json!(if name.is_empty() { "构建组" } else { name });
    }
    app.set_cfg(&["buildGroups"], Value::Array(groups));
}

fn section(ui: &mut egui::Ui, open: &mut bool, title: &str, summary: String) -> bool {
    let arrow = if *open { "▼" } else { "▶" };
    let label = format!("{arrow}  {title}    ·    {summary}");
    let button = egui::Button::new(RichText::new(label).color(if *open {
        ACCENT
    } else {
        egui::Color32::WHITE
    }))
    .truncate();
    if ui
        .add_sized([ui.available_width(), 34.0], button)
        .on_hover_text(summary)
        .clicked()
    {
        *open = !*open;
    }
    *open
}

pub fn draw_build_editor(app: &mut AdminApp, ctx: &egui::Context) {
    let vcs_groups = app.vcs_groups();
    let Some(editor) = app.build_editor.as_mut() else {
        return;
    };
    let (save, close, profile_changed) = editor_window(ctx, editor, &app.profiles, &vcs_groups);
    if profile_changed {
        app.read_player_settings();
    }
    if save {
        app.save_build_editor();
    }
    if close {
        app.build_editor = None;
    }
}

fn editor_window(
    ctx: &egui::Context,
    editor: &mut crate::app::BuildNodeEditor,
    profiles: &[Value],
    vcs_groups: &[Value],
) -> (bool, bool, bool) {
    let mut close = false;
    let mut save = false;
    let mut profile_changed = false;
    let title = editor
        .editing_id
        .as_ref()
        .map(|_| "编辑打包节点".to_owned())
        .unwrap_or_else(|| "添加打包节点".into());
    let viewport = ctx.content_rect();
    let width = (viewport.width() - 48.0).clamp(180.0, 720.0);
    let body_height = (viewport.height() - 144.0).clamp(48.0, 620.0);
    egui::Window::new(title)
            .id(egui::Id::unique("build-editor"))
            .collapsible(false)
            .resizable(false)
            .fixed_size(egui::vec2(width, body_height + 48.0))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(width);
                egui::ScrollArea::vertical()
                    .max_height(body_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let profile = profiles.iter().find(|p| p["assetPath"].as_str() == Some(&editor.profile_asset_path));
                        let summary = format!("{} · {} · {}", editor.name, profile.and_then(|p| p["name"].as_str()).unwrap_or("未选择 Profile"), profile.and_then(|p| p["targetName"].as_str()).unwrap_or("待选择平台"));
                        if section(ui, &mut editor.expanded[0], "节点与 Profile", summary) {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("节点名称").small().color(MUTED));
                                ui.add(
                                    egui::TextEdit::singleline(&mut editor.name)
                                        .hint_text("例如 Wallpaper Windows x64")
                                        .desired_width(ui.available_width().min(360.0)),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("关联 Profile").small().color(MUTED));
                                let selected = editor.profile_asset_path.clone();
                                let selected_text = editor
                                    .profile_asset_path
                                    .is_empty()
                                    .then_some("（请选择 Profile）".to_owned())
                                    .unwrap_or_else(|| {
                                        profiles
                                            .iter()
                                            .cloned()
                                            .find(|profile| {
                                                profile["assetPath"].as_str()
                                                    == Some(selected.as_str())
                                            })
                                            .map(|profile| {
                                                format!(
                                                    "{} ({}) · {}",
                                                    profile["name"].as_str().unwrap_or(""),
                                                    profile["targetName"].as_str().unwrap_or(""),
                                                    selected
                                                )
                                            })
                                            .unwrap_or_else(|| selected.clone())
                                    });
                                egui::ComboBox::from_id_salt("editor-profile-select")
                                    .selected_text(selected_text)
                                    .width(ui.available_width().min(470.0)).truncate()
                                    .show_ui(ui, |ui| {
                                        for profile in profiles {
                                            let asset_path =
                                                profile["assetPath"].as_str().unwrap_or("");
                                            let label = format!(
                                                "{} ({}) · {}",
                                                profile["name"].as_str().unwrap_or(""),
                                                profile["targetName"].as_str().unwrap_or(""),
                                                asset_path
                                            );
                                            if ui
                                                .selectable_label(
                                                    editor.profile_asset_path == asset_path,
                                                    label,
                                                )
                                                .clicked()
                                            {
                                                editor.profile_asset_path =
                                                    asset_path.to_owned();
                                                editor.target = profile["target"]
                                                    .as_i64()
                                                    .unwrap_or(editor.target);
                                                if editor.name.trim().is_empty()
                                                    || editor.name == "新建打包节点"
                                                {
                                                    editor.name = profile["name"]
                                                        .as_str()
                                                        .unwrap_or("")
                                                        .to_owned();
                                                }
                                                if android_capable(editor.target) {
                                                    if let Some(keystore) =
                                                        profile["keystoreName"].as_str()
                                                    {
                                                        if editor.keystore_name.is_empty() {
                                                            editor.keystore_name =
                                                                keystore.to_owned();
                                                        }
                                                    }
                                                    if let Some(alias) =
                                                        profile["keyaliasName"].as_str()
                                                    {
                                                        if editor.keyalias_name.is_empty()
                                                            || editor.keyalias_name == "key"
                                                        {
                                                            editor.keyalias_name =
                                                                alias.to_owned();
                                                        }
                                                    }
                                                }
                                                profile_changed = true;
                                            }
                                        }
                                        if profiles.is_empty() {
                                            ui.label(
                                                RichText::new("未扫描到 Profile，请先扫描")
                                                    .color(WARN),
                                            );
                                        }
                                    });
                            });
                            if let Some(profile) = profiles.iter().find(|profile| {
                                profile["assetPath"].as_str()
                                    == Some(editor.profile_asset_path.as_str())
                            }) {
                                ui.label(
                                    RichText::new(format!(
                                        "平台 {} · {} 个场景 · 版本 {}{}",
                                        profile["targetName"].as_str().unwrap_or(""),
                                        profile["sceneCount"].as_i64().unwrap_or(0),
                                        profile["bundleVersion"].as_str().unwrap_or("未设置"),
                                        profile["productName"]
                                            .as_str()
                                            .map(|name| format!(" · {name}"))
                                            .unwrap_or_default()
                                    ))
                                    .small()
                                    .color(MUTED),
                                );
                            }
                        }
                        let summary = format!("{} · {} · {} · {} · {}",
                            if editor.dev { "DEV" } else { "Release" },
                            if editor.target != 13 && editor.auto_zip { "ZIP" } else { "不压缩" },
                            if editor.build_addressables { "构建 Addressables" } else { "跳过 Addressables" },
                            if editor.custom_build_dir.is_empty() { "默认目录" } else { &editor.custom_build_dir },
                            if editor.name_template.is_empty() { "全局命名" } else { &editor.name_template });
                        if section(ui, &mut editor.expanded[1], "缓存与命名", summary) {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("自定义构建目录").small().color(MUTED));
                                ui.add(egui::TextEdit::singleline(&mut editor.custom_build_dir)
                                    .hint_text("留空使用默认构建目录")
                                    .desired_width(ui.available_width().min(400.0)));
                            });
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("产物命名模板").small().color(MUTED));
                                ui.add(
                                    egui::TextEdit::singleline(&mut editor.name_template)
                                        .hint_text("留空继承全局命名模板")
                                        .desired_width(ui.available_width().min(400.0)),
                                );
                            });
                            ui.horizontal_wrapped(|ui| {
                                for token in [
                                    "{Platform}",
                                    "{Product}",
                                    "{Profile}",
                                    "{Version}",
                                    "{VersionCode}",
                                    "{Time}",
                                    "{Date}",
                                    "{Dev}",
                                ] {
                                    if ui.small_button(token).clicked() {
                                        editor.name_template.push_str(token);
                                    }
                                }
                            });
                            ui.horizontal_wrapped(|ui| {
                                if editor.target == 13 {
                                    ui.label("Android 不压缩，APK/AAB 按模板命名");
                                } else {
                                    ui.checkbox(&mut editor.auto_zip, "自动压缩");
                                }
                                ui.checkbox(&mut editor.dev, "DEV 包");
                                ui.checkbox(&mut editor.build_addressables, "构建 Addressables");
                            });
                            if editor.build_addressables {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Addressables 方法")
                                            .small()
                                            .color(MUTED),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut editor.addressables_method,
                                        )
                                        .hint_text("例如 MyTools.AddressableBuilder.BuildContent")
                                        .desired_width(ui.available_width().min(420.0)),
                                    );
                                });
                            }
                        }
                        if android_capable(editor.target) {
                            let kind = match editor.android_build_kind.as_str() { "apk" => "APK", "aab" => "AAB", _ => "Gradle 工程" };
                            let summary = format!("{kind} · {} · Alias {}", if editor.keystore_name.is_empty() { "未指定 Keystore" } else { &editor.keystore_name }, if editor.keyalias_name.is_empty() { "未填写" } else { &editor.keyalias_name });
                            if section(ui, &mut editor.expanded[2], "Android 构建与签名", summary) {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("产物类型").small().color(MUTED));
                                    for (value, label) in [
                                        ("apk", "APK"),
                                        ("aab", "AAB"),
                                        ("gradleProject", "导出 Gradle 工程"),
                                    ] {
                                        if ui
                                            .selectable_label(
                                                editor.android_build_kind == value,
                                                label,
                                            )
                                            .clicked()
                                        {
                                            editor.android_build_kind = value.into();
                                        }
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Keystore").small().color(MUTED));
                                    ui.add(egui::TextEdit::singleline(&mut editor.keystore_name)
                                        .hint_text("相对工程根目录，例如 KeyStore/user.keystore")
                                        .desired_width(ui.available_width().min(400.0)));
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new("Alias").small().color(MUTED));
                                    ui.add(
                                        egui::TextEdit::singleline(&mut editor.keyalias_name)
                                            .hint_text("key")
                                            .desired_width(ui.available_width().min(200.0)),
                                    );
                                    ui.checkbox(&mut editor.remember, "记住密码");
                                });
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Keystore 密码").small().color(MUTED));
                                    let visible = show_password(ui, "build-keystore");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut editor.keystore_pass)
                                            .password(!visible)
                                            .hint_text("仅 Android 构建使用")
                                            .desired_width(ui.available_width().min(300.0)),
                                    );
                                });
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Alias 密码").small().color(MUTED));
                                    let visible = show_password(ui, "build-keyalias");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut editor.keyalias_pass)
                                            .password(!visible)
                                            .hint_text("留空则同 Keystore 密码")
                                            .desired_width(ui.available_width().min(300.0)),
                                    );
                                });
                                hint(
                                    ui,
                                    if editor.target == 0 {
                                        "旧版 Unity 项目默认节点：跟随当前激活平台；若为 Android 仍会注入签名。"
                                    } else {
                                        "签名密码会随项目 config.json 保存；请限制配置目录权限。"
                                    },
                                );
                            }
                        }
                        if editor.target == 9 {
                            let summary = format!("{} · Team ID {}", if editor.ios_signing_style == "manual" { "手动签名" } else { "自动签名" }, if editor.ios_team_id.is_empty() { "未填写" } else { &editor.ios_team_id });
                            if section(ui, &mut editor.expanded[3], "iOS Xcode 签名", summary) {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("签名方式").small().color(MUTED));
                                    for (value, label) in [("automatic", "自动签名"), ("manual", "手动签名")] {
                                        if ui.selectable_label(editor.ios_signing_style == value, label).clicked() {
                                            editor.ios_signing_style = value.into();
                                        }
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("Team ID").small().color(MUTED));
                                    ui.add(egui::TextEdit::singleline(&mut editor.ios_team_id)
                                        .hint_text("Apple Developer Team ID")
                                        .desired_width(ui.available_width().min(240.0)));
                                });
                                if editor.ios_signing_style == "manual" {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("签名证书").small().color(MUTED));
                                        ui.add(egui::TextEdit::singleline(&mut editor.ios_signing_identity)
                                            .hint_text("Apple Distribution 或证书 SHA-1")
                                            .desired_width(ui.available_width().min(360.0)));
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("描述文件").small().color(MUTED));
                                        ui.add(egui::TextEdit::singleline(&mut editor.ios_provisioning_profile)
                                            .hint_text("Provisioning Profile 名称或 UUID")
                                            .desired_width(ui.available_width().min(360.0)));
                                    });
                                }
                                hint(ui, "构建产物为 Xcode 工程；请在 macOS 上使用 Xcode 完成归档与签名。证书需安装在构建机钥匙串中。");
                            }
                        }
                        let selected = vcs_groups.iter().filter(|g| editor.vcs_group_ids.iter().any(|id| g["id"] == *id)).filter_map(|g| g["name"].as_str()).collect::<Vec<_>>();
                        let summary = if selected.is_empty() { "未选择版本分组".to_owned() } else { selected.join("、") };
                        if section(ui, &mut editor.expanded[4], "构建前版本更新", summary) {
                            if vcs_groups.is_empty() {
                                hint(ui, "暂无版本分组；可在“版本管理”页创建。");
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    for group in vcs_groups {
                                        let id = group["id"].as_str().unwrap_or("").to_owned();
                                        let mut selected =
                                            editor.vcs_group_ids.contains(&id);
                                        let label = group["name"].as_str().unwrap_or("版本分组");
                                        if ui.checkbox(&mut selected, label).changed() {
                                            if selected {
                                                editor.vcs_group_ids.push(id);
                                            } else {
                                                editor.vcs_group_ids.retain(|value| value != group["id"].as_str().unwrap_or(""));
                                            }
                                        }
                                    }
                                });
                            }
                        }
                        if !editor.error.is_empty() {
                            ui.label(RichText::new(&editor.error).small().color(ERR));
                        }
                    });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(primary_button("保存节点")).clicked() {
                        save = true;
                    }
                    if ui.button("取消").clicked() {
                        close = true;
                    }
                });
            });
    (save, close, profile_changed)
}

#[test]
fn node_dialog_fits_small_viewports() {
    let ctx = egui::Context::default();
    let mut editor = crate::app::BuildNodeEditor::new(None, &Value::Null);
    assert_eq!(editor.expanded, [false; 5]);
    editor.target = 13;
    editor.build_addressables = true;
    editor.name = "Long node name".repeat(30);
    for (w, h, open) in [(802., 600., false), (802., 600., true), (480., 360., true)] {
        editor.expanded.fill(open);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                editor_window(ui.ctx(), &mut editor, &[], &[]);
            })
            .drop_without_applying_deltas();
        }
        let bounds = ctx
            .memory(|m| m.area_rect(egui::Id::unique("build-editor")))
            .unwrap();
        assert!(
            screen.contains_rect(bounds),
            "{bounds:?} outside {screen:?}"
        );
    }
}

fn android_capable(target: i64) -> bool {
    target == 0 || target == 13
}
