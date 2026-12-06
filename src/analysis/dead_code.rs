use anyhow::Result;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;

use crate::config::Config;
use crate::graph::{ProjectIndex, UnresolvedRef};
use crate::parser::SymbolKind;

#[derive(Debug, Clone, Serialize)]
pub struct UnusedFile {
    pub file: String,
    pub category: FileCategory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileCategory {
    Script,
    Scene,
    Resource,
    Asset,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnusedSymbol {
    pub file: String,
    pub line: usize,
    pub name: String,
    pub kind: SymbolKind,
    pub is_private: bool,
    pub owner_class: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnusedClassName {
    pub file: String,
    pub line: usize,
    pub class_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnusedAutoload {
    pub name: String,
    pub path: String,
    pub line: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DeadCodeReport {
    pub unused_files: Vec<UnusedFile>,
    pub unused_assets: Vec<UnusedFile>,
    pub unused_symbols: Vec<UnusedSymbol>,
    pub unused_class_names: Vec<UnusedClassName>,
    pub unused_autoloads: Vec<UnusedAutoload>,
    pub unresolved_refs: Vec<UnresolvedRef>,
    pub total_issues: usize,
}

#[derive(Debug, Clone, Default)]
pub struct DeadCodeOptions {
    pub check_exports: Option<bool>,
    pub check_assets: Option<bool>,
    pub changed_files: Option<FxHashSet<String>>,
}

pub fn analyze_dead_code(
    index: &ProjectIndex,
    config: &Config,
    opts: &DeadCodeOptions,
) -> Result<DeadCodeReport> {
    let check_exports = opts.check_exports.unwrap_or(config.dead_code.check_exports);
    let check_assets = opts.check_assets.unwrap_or(config.dead_code.check_assets);
    let ignore_files = Config::compile_globs(&config.dead_code.ignore_files)?;
    let ignore_assets = Config::compile_globs(&config.dead_code.ignore_assets)?;
    let ignore_symbols: FxHashSet<&str> = config
        .dead_code
        .ignore_symbols
        .iter()
        .map(|s| s.as_str())
        .collect();

    let mut report = DeadCodeReport::default();

    let file_allowed = |f: &str| -> bool {
        if let Some(ref changed) = opts.changed_files {
            changed.contains(f)
        } else {
            true
        }
    };

    let has_entry_points = !index.entry_points.is_empty();

    if has_entry_points {
        for gd in &index.files.gd_files {
            if !index.reachable_files.contains(gd)
                && !ignore_files.is_match(gd)
                && file_allowed(gd)
            {
                report.unused_files.push(UnusedFile {
                    file: gd.clone(),
                    category: FileCategory::Script,
                });
            }
        }
        for tscn in &index.files.tscn_files {
            if !index.reachable_files.contains(tscn)
                && !ignore_files.is_match(tscn)
                && file_allowed(tscn)
            {
                report.unused_files.push(UnusedFile {
                    file: tscn.clone(),
                    category: FileCategory::Scene,
                });
            }
        }
        for tres in &index.files.tres_files {
            if !index.reachable_files.contains(tres)
                && !ignore_files.is_match(tres)
                && file_allowed(tres)
            {
                report.unused_files.push(UnusedFile {
                    file: tres.clone(),
                    category: FileCategory::Resource,
                });
            }
        }
        if check_assets {
            for asset in &index.files.asset_files {
                if !index.reachable_files.contains(asset)
                    && !ignore_files.is_match(asset)
                    && !ignore_assets.is_match(asset)
                    && file_allowed(asset)
                {
                    report.unused_assets.push(UnusedFile {
                        file: asset.clone(),
                        category: FileCategory::Asset,
                    });
                }
            }
        }
    }

    let mut global_ident_refs: FxHashMap<&str, usize> = FxHashMap::default();
    let mut global_member_refs: FxHashMap<&str, usize> = FxHashMap::default();
    let mut global_call_refs: FxHashMap<&str, usize> = FxHashMap::default();
    let mut global_string_refs: FxHashSet<&str> = FxHashSet::default();
    let mut global_root_refs: FxHashSet<&str> = FxHashSet::default();

    for script in index.scripts.values() {
        for r in &script.ident_refs {
            *global_ident_refs.entry(r.as_str()).or_insert(0) += 1;
        }
        for r in &script.member_refs {
            *global_member_refs.entry(r.as_str()).or_insert(0) += 1;
        }
        for r in &script.call_refs {
            *global_call_refs.entry(r.as_str()).or_insert(0) += 1;
        }
        for r in &script.string_symbol_refs {
            global_string_refs.insert(r.as_str());
        }
        for r in &script.root_node_refs {
            global_root_refs.insert(r.as_str());
        }
    }

    let mut scene_methods: FxHashSet<&str> = FxHashSet::default();
    let mut scene_signals: FxHashSet<&str> = FxHashSet::default();
    let mut scene_props_any: FxHashSet<&str> = FxHashSet::default();
    for res in index.resources.values() {
        for conn in &res.connections {
            if !conn.method.is_empty() {
                scene_methods.insert(conn.method.as_str());
            }
            if !conn.signal.is_empty() {
                scene_signals.insert(conn.signal.as_str());
            }
        }
        for prop in &res.assigned_properties_any {
            scene_props_any.insert(prop.as_str());
        }
    }

    for al in &index.files.meta.autoloads {
        let used = global_ident_refs.contains_key(al.name.as_str())
            || global_root_refs.contains(al.name.as_str())
            || global_string_refs.contains(al.name.as_str());
        if !used && file_allowed("project.godot") {
            report.unused_autoloads.push(UnusedAutoload {
                name: al.name.clone(),
                path: al.path.clone(),
                line: al.line,
            });
        }
    }

    let unused_script_set: FxHashSet<&str> = report
        .unused_files
        .iter()
        .filter(|u| u.category == FileCategory::Script)
        .map(|u| u.file.as_str())
        .collect();

    for gd in &index.files.gd_files {
        if unused_script_set.contains(gd.as_str()) || !file_allowed(gd) || ignore_files.is_match(gd) {
            continue;
        }
        let Some(script) = index.scripts.get(gd) else {
            continue;
        };

        if let Some((ref cn, line)) = script.class_name {
            if !ignore_symbols.contains(cn.as_str()) {
                let referenced_elsewhere = index.scripts.iter().any(|(other_file, other)| {
                    other_file != gd
                        && (other.ident_refs.contains(cn)
                            || other.member_refs.contains(cn)
                            || other.string_symbol_refs.contains(cn))
                }) || script.self_refs.contains(cn);
                if !referenced_elsewhere {
                    report.unused_class_names.push(UnusedClassName {
                        file: gd.clone(),
                        line,
                        class_name: cn.clone(),
                    });
                }
            }
        }

        let family_files: Vec<String> = {
            let mut fam = vec![gd.clone()];
            fam.extend(index.ancestors(gd));
            fam.extend(index.descendants(gd));
            fam
        };

        for decl in &script.decls {
            if ignore_symbols.contains(decl.name.as_str()) {
                continue;
            }
            if decl.kind == SymbolKind::ExportVar && !check_exports {
                continue;
            }
            if decl.kind == SymbolKind::Function && is_godot_virtual(&decl.name) {
                continue;
            }
            if decl.name == "_" {
                continue;
            }
            if decl.name == "bbcode"
                && matches!(
                    script.extends,
                    Some((crate::parser::ExtendsTarget::ClassName(ref c), _)) if c == "RichTextEffect"
                )
            {
                continue;
            }

            let name = decl.name.as_str();

            let is_used = if decl.is_private {
                let used_in_family = family_files.iter().any(|f| {
                    index
                        .scripts
                        .get(f)
                        .map(|s| s.self_refs.contains(name) || s.string_symbol_refs.contains(name))
                        .unwrap_or(false)
                });
                let used_as_member_externally = index.scripts.iter().any(|(other_file, other)| {
                    other_file != gd
                        && (other.member_refs.contains(name)
                            || other.string_symbol_refs.contains(name))
                });
                let used_in_scene = match decl.kind {
                    SymbolKind::Function => scene_methods.contains(name),
                    SymbolKind::Signal => scene_signals.contains(name),
                    SymbolKind::ExportVar => scene_props_any.contains(name),
                    _ => false,
                };
                let overrides_used_base = decl.kind == SymbolKind::Function
                    && is_override_of_used_method(index, gd, name, &global_call_refs, &global_member_refs);
                used_in_family || used_as_member_externally || used_in_scene || overrides_used_base
            } else {
                match decl.kind {
                    SymbolKind::Function => {
                        global_call_refs.contains_key(name)
                            || global_ident_refs.contains_key(name)
                            || global_member_refs.contains_key(name)
                            || global_string_refs.contains(name)
                            || scene_methods.contains(name)
                    }
                    SymbolKind::Signal => {
                        global_ident_refs.contains_key(name)
                            || global_member_refs.contains_key(name)
                            || global_string_refs.contains(name)
                            || scene_signals.contains(name)
                    }
                    SymbolKind::ExportVar => {
                        global_ident_refs.contains_key(name)
                            || global_member_refs.contains_key(name)
                            || global_string_refs.contains(name)
                            || scene_props_any.contains(name)
                    }
                    SymbolKind::Var
                    | SymbolKind::Const
                    | SymbolKind::Enum
                    | SymbolKind::InnerClass => {
                        global_ident_refs.contains_key(name)
                            || global_member_refs.contains_key(name)
                            || global_string_refs.contains(name)
                    }
                }
            };

            if !is_used {
                report.unused_symbols.push(UnusedSymbol {
                    file: gd.clone(),
                    line: decl.line,
                    name: decl.name.clone(),
                    kind: decl.kind.clone(),
                    is_private: decl.is_private,
                    owner_class: decl.owner_class.clone(),
                });
            }
        }
    }

    for u in &index.unresolved {
        if file_allowed(&u.file) {
            report.unresolved_refs.push(u.clone());
        }
    }

    report.unused_files.sort_by(|a, b| a.file.cmp(&b.file));
    report.unused_assets.sort_by(|a, b| a.file.cmp(&b.file));
    report
        .unused_symbols
        .sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
    report
        .unused_class_names
        .sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
    report.unused_autoloads.sort_by(|a, b| a.name.cmp(&b.name));

    report.total_issues = report.unused_files.len()
        + report.unused_assets.len()
        + report.unused_symbols.len()
        + report.unused_class_names.len()
        + report.unused_autoloads.len()
        + report.unresolved_refs.len();

    Ok(report)
}

fn is_override_of_used_method(
    index: &ProjectIndex,
    script: &str,
    method: &str,
    global_call_refs: &FxHashMap<&str, usize>,
    global_member_refs: &FxHashMap<&str, usize>,
) -> bool {
    if !global_call_refs.contains_key(method) && !global_member_refs.contains_key(method) {
        return false;
    }
    for anc in index.ancestors(script) {
        if let Some(s) = index.scripts.get(&anc)
            && s.decls
                .iter()
                .any(|d| d.kind == SymbolKind::Function && d.name == method)
        {
            return true;
        }
    }
    false
}

pub fn is_godot_virtual(name: &str) -> bool {
    matches!(
        name,
        "_init"
            | "_static_init"
            | "_ready"
            | "_enter_tree"
            | "_exit_tree"
            | "_process"
            | "_physics_process"
            | "_input"
            | "_unhandled_input"
            | "_unhandled_key_input"
            | "_shortcut_input"
            | "_notification"
            | "_draw"
            | "_gui_input"
            | "_get_minimum_size"
            | "_has_point"
            | "_make_custom_tooltip"
            | "_get_tooltip"
            | "_get_drag_data"
            | "_can_drop_data"
            | "_drop_data"
            | "_structured_text_parser"
            | "_clips_input"
            | "_integrate_forces"
            | "_mouse_enter"
            | "_mouse_exit"
            | "_input_event"
            | "_get_property_list"
            | "_get"
            | "_set"
            | "_property_can_revert"
            | "_property_get_revert"
            | "_validate_property"
            | "_get_configuration_warnings"
            | "_to_string"
            | "_run"
            | "_initialize"
            | "_finalize"
            | "_iter_init"
            | "_iter_next"
            | "_iter_get"
            | "_post_import"
            | "_get_importer_name"
            | "_get_visible_name"
            | "_get_recognized_extensions"
            | "_get_save_extension"
            | "_get_resource_type"
            | "_get_preset_count"
            | "_get_preset_name"
            | "_get_import_options"
            | "_get_option_visibility"
            | "_import"
            | "_handles"
            | "_edit"
            | "_make_visible"
            | "_forward_canvas_gui_input"
            | "_forward_canvas_draw_over_viewport"
            | "_forward_canvas_force_draw_over_viewport"
            | "_forward_3d_gui_input"
            | "_forward_3d_draw_over_viewport"
            | "_forward_3d_force_draw_over_viewport"
            | "_get_plugin_name"
            | "_get_plugin_icon"
            | "_has_main_screen"
            | "_apply_changes"
            | "_save_external_data"
            | "_build"
            | "_enable_plugin"
            | "_disable_plugin"
            | "_parse_begin"
            | "_parse_category"
            | "_parse_group"
            | "_parse_property"
            | "_parse_end"
            | "_export_begin"
            | "_export_file"
            | "_export_end"
            | "_get_name"
            | "_step"
            | "_can_handle"
            | "_get_aabb"
            | "_get_handle_name"
            | "_get_handle_value"
            | "_set_handle"
            | "_commit_handle"
            | "_redraw"
            | "_subgizmos_intersect_ray"
            | "_subgizmos_intersect_frustum"
            | "_process_modification"
            | "_process_modification_with_delta"
            | "_process_custom_fx"
            | "_can_be_hidden"
            | "_is_handle_highlighted"
            | "_get_state"
            | "_set_state"
            | "_clear"
            | "_get_window_layout"
            | "_set_window_layout"
            | "_get_unsaved_status"
    )
}
