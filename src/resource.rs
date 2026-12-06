use rustc_hash::{FxHashMap, FxHashSet};

use crate::project::{extract_all_res_paths, res_to_rel};

#[derive(Debug, Clone)]
pub struct ExtResourceRef {
    pub id: String,
    pub res_type: String,
    pub path: Option<String>,
    pub uid: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct SceneConnection {
    pub signal: String,
    pub from: String,
    pub to: String,
    pub method: String,
    pub line: usize,
}

#[derive(Debug, Clone, Default)]
pub struct ResourceFileData {
    pub file: String,
    pub file_uid: Option<String>,
    pub ext_resources: Vec<ExtResourceRef>,
    pub connections: Vec<SceneConnection>,
    pub attached_scripts: FxHashSet<String>,
    pub assigned_properties_by_script: FxHashMap<String, FxHashSet<String>>,
    pub assigned_properties_any: FxHashSet<String>,
    pub extra_res_refs: Vec<(String, usize)>,
}

pub fn parse_scene_or_resource(file: &str, raw: &str) -> ResourceFileData {
    let mut data = ResourceFileData {
        file: file.to_string(),
        ..Default::default()
    };

    let mut ext_id_to_path: FxHashMap<String, String> = FxHashMap::default();
    let mut current_section = String::new();
    let mut current_node_script: Option<String> = None;
    let mut current_node_props: Vec<String> = Vec::new();

    let flush_node = |script: &Option<String>,
                      props: &mut Vec<String>,
                      by_script: &mut FxHashMap<String, FxHashSet<String>>,
                      any: &mut FxHashSet<String>| {
        for prop in props.drain(..) {
            any.insert(prop.clone());
            if let Some(s) = script {
                by_script.entry(s.clone()).or_default().insert(prop);
            }
        }
    };

    for (idx, line) in raw.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            flush_node(
                &current_node_script,
                &mut current_node_props,
                &mut data.assigned_properties_by_script,
                &mut data.assigned_properties_any,
            );
            current_node_script = None;

            let inner = &trimmed[1..trimmed.len() - 1];
            let tag = inner.split_whitespace().next().unwrap_or("");
            current_section = tag.to_string();

            match tag {
                "gd_scene" | "gd_resource" => {
                    if let Some(uid) = parse_attr(inner, "uid") {
                        data.file_uid = Some(uid);
                    }
                }
                "ext_resource" => {
                    let res_type = parse_attr(inner, "type").unwrap_or_default();
                    let path = parse_attr(inner, "path").and_then(|p| res_to_rel(&p));
                    let uid = parse_attr(inner, "uid");
                    let id = parse_attr(inner, "id").unwrap_or_default();
                    if let Some(ref p) = path {
                        ext_id_to_path.insert(id.clone(), p.clone());
                        if res_type == "Script" || p.ends_with(".gd") {
                            data.attached_scripts.insert(p.clone());
                        }
                    }
                    data.ext_resources.push(ExtResourceRef {
                        id,
                        res_type,
                        path,
                        uid,
                        line: line_no,
                    });
                }
                "connection" => {
                    let signal = parse_attr(inner, "signal").unwrap_or_default();
                    let from = parse_attr(inner, "from").unwrap_or_default();
                    let to = parse_attr(inner, "to").unwrap_or_default();
                    let method = parse_attr(inner, "method").unwrap_or_default();
                    if !method.is_empty() || !signal.is_empty() {
                        data.connections.push(SceneConnection {
                            signal,
                            from,
                            to,
                            method,
                            line: line_no,
                        });
                    }
                }
                _ => {}
            }
            continue;
        }

        if let Some((lhs, rhs)) = trimmed.split_once('=') {
            let prop = lhs.trim();
            let val = rhs.trim();

            if prop == "script"
                && let Some(ext_id) = parse_ext_resource_call(val)
                && let Some(path) = ext_id_to_path.get(&ext_id)
            {
                current_node_script = Some(path.clone());
                data.attached_scripts.insert(path.clone());
            } else if matches!(current_section.as_str(), "node" | "resource")
                && is_ident(prop)
                && !matches!(
                    prop,
                    "transform"
                        | "position"
                        | "rotation"
                        | "scale"
                        | "visible"
                        | "modulate"
                        | "self_modulate"
                        | "layout_mode"
                        | "anchors_preset"
                        | "offset_left"
                        | "offset_top"
                        | "offset_right"
                        | "offset_bottom"
                        | "grow_horizontal"
                        | "grow_vertical"
                        | "size_flags_horizontal"
                        | "size_flags_vertical"
                        | "custom_minimum_size"
                        | "theme_override_font_sizes"
                        | "collision_layer"
                        | "collision_mask"
                )
            {
                current_node_props.push(prop.to_string());
            }

            if val.contains("res://") {
                for rel in extract_all_res_paths(val) {
                    data.extra_res_refs.push((rel, line_no));
                }
            }
        } else if trimmed.contains("res://") {
            for rel in extract_all_res_paths(trimmed) {
                data.extra_res_refs.push((rel, line_no));
            }
        }
    }

    flush_node(
        &current_node_script,
        &mut current_node_props,
        &mut data.assigned_properties_by_script,
        &mut data.assigned_properties_any,
    );

    data
}

pub fn parse_import_refs(import_file: &str, raw: &str) -> (String, Vec<(String, usize)>) {
    let owner = import_file.trim_end_matches(".import").to_string();
    let mut refs = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim();
        if trimmed.starts_with("source_file=") || trimmed.starts_with("dest_files=") {
            continue;
        }
        if trimmed.contains("res://") {
            for rel in extract_all_res_paths(trimmed) {
                if rel != owner {
                    refs.push((rel, line_no));
                }
            }
        }
    }
    (owner, refs)
}

pub fn parse_shader_includes(raw: &str) -> Vec<(String, usize)> {
    let mut refs = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("#include") && trimmed.contains("res://") {
            for rel in extract_all_res_paths(trimmed) {
                refs.push((rel, idx + 1));
            }
        }
    }
    refs
}

fn parse_attr(header: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let pos = header.find(&needle)?;
    if pos > 0 {
        let prev = header.as_bytes()[pos - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' {
            return None;
        }
    }
    let start = pos + needle.len();
    let rest = &header[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn parse_ext_resource_call(val: &str) -> Option<String> {
    let rest = val.strip_prefix("ExtResource(")?;
    let inner = rest.strip_suffix(')')?;
    let trimmed = inner.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        Some(trimmed[1..trimmed.len() - 1].to_string())
    } else {
        Some(trimmed.to_string())
    }
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}
