use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use globset::GlobSet;
use ignore::WalkBuilder;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::config::Config;

#[derive(Debug, Clone)]
pub struct AutoloadEntry {
    pub name: String,
    pub path: String,
    pub singleton: bool,
    pub line: usize,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectMeta {
    pub name: Option<String>,
    pub main_scene: Option<String>,
    pub autoloads: Vec<AutoloadEntry>,
    pub entry_resources: Vec<(String, String)>,
    pub enabled_plugins: Vec<String>,
    pub input_actions: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ProjectFiles {
    pub root: PathBuf,
    pub meta: ProjectMeta,
    pub all_files: FxHashSet<String>,
    pub gd_files: Vec<String>,
    pub tscn_files: Vec<String>,
    pub tres_files: Vec<String>,
    pub import_files: Vec<String>,
    pub shader_files: Vec<String>,
    pub asset_files: Vec<String>,
    pub uid_map: FxHashMap<String, String>,
}

pub fn discover_project(root: &Path, config: &Config, production: bool) -> Result<ProjectFiles> {
    let root = std::fs::canonicalize(root)
        .with_context(|| format!("failed to access path {}", root.display()))?;

    let ignore_set = Config::compile_globs(&config.ignore)?;
    let dev_set = if production {
        Some(Config::compile_globs(&config.dev_paths)?)
    } else {
        None
    };
    let asset_exts: FxHashSet<String> = config
        .dead_code
        .asset_extensions
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();

    let project_godot_path = root.join("project.godot");
    let meta = if project_godot_path.is_file() {
        let raw = std::fs::read_to_string(&project_godot_path)
            .with_context(|| format!("failed to read {}", project_godot_path.display()))?;
        parse_project_godot(&raw, &root)
    } else {
        ProjectMeta::default()
    };

    let mut all_files = FxHashSet::default();
    let mut gd_files = Vec::new();
    let mut tscn_files = Vec::new();
    let mut tres_files = Vec::new();
    let mut import_files = Vec::new();
    let mut shader_files = Vec::new();
    let mut asset_files = Vec::new();
    let mut uid_map = FxHashMap::default();

    let walker = WalkBuilder::new(&root)
        .hidden(true)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(true)
        .filter_entry(|entry| {
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false)
                && entry.path().join(".gdignore").is_file()
            {
                return false;
            }
            true
        })
        .build();

    for entry in walker.flatten() {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let abs = entry.path();
        let Ok(rel_path) = abs.strip_prefix(&root) else {
            continue;
        };
        let rel = normalize_rel(rel_path);
        if rel.is_empty() {
            continue;
        }

        if is_ignored(&rel, &ignore_set) {
            continue;
        }
        if let Some(ref dev) = dev_set
            && dev.is_match(&rel)
        {
            continue;
        }

        if rel.ends_with(".uid") {
            if let Ok(content) = std::fs::read_to_string(abs) {
                let uid = content.trim();
                if uid.starts_with("uid://") {
                    let target = rel.trim_end_matches(".uid").to_string();
                    uid_map.insert(uid.to_string(), target);
                }
            }
            continue;
        }

        if rel.ends_with(".import") {
            import_files.push(rel.clone());
            if let Ok(content) = std::fs::read_to_string(abs) {
                if let Some(uid) = extract_kv_quoted(&content, "uid=")
                    && uid.starts_with("uid://")
                {
                    let target = rel.trim_end_matches(".import").to_string();
                    uid_map.insert(uid, target);
                }
            }
            continue;
        }

        all_files.insert(rel.clone());

        let ext = abs
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();

        match ext.as_str() {
            "gd" => gd_files.push(rel),
            "tscn" => tscn_files.push(rel),
            "tres" => tres_files.push(rel),
            "gdshader" | "gdshaderinc" => {
                shader_files.push(rel.clone());
                if asset_exts.contains(&ext) {
                    asset_files.push(rel);
                }
            }
            _ => {
                if asset_exts.contains(&ext) {
                    asset_files.push(rel);
                }
            }
        }
    }

    gd_files.sort();
    tscn_files.sort();
    tres_files.sort();
    import_files.sort();
    shader_files.sort();
    asset_files.sort();

    Ok(ProjectFiles {
        root,
        meta,
        all_files,
        gd_files,
        tscn_files,
        tres_files,
        import_files,
        shader_files,
        asset_files,
        uid_map,
    })
}

fn is_ignored(rel: &str, ignore_set: &GlobSet) -> bool {
    if rel.starts_with(".git/") || rel.starts_with(".godot/") {
        return true;
    }
    ignore_set.is_match(rel)
}

pub fn normalize_rel(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub fn res_to_rel(res_path: &str) -> Option<String> {
    let trimmed = res_path.trim().trim_start_matches('*');
    let stripped = trimmed.strip_prefix("res://")?;
    let clean = stripped.trim_start_matches('/').replace('\\', "/");
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

pub fn rel_to_res(rel: &str) -> String {
    format!("res://{}", rel.trim_start_matches('/'))
}

pub fn parse_project_godot(raw: &str, root: &Path) -> ProjectMeta {
    let mut meta = ProjectMeta::default();
    let mut section = String::new();

    for (idx, line) in raw.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim().to_string();
            continue;
        }

        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();

        match section.as_str() {
            "application" => {
                if key == "config/name" {
                    meta.name = Some(unquote(val));
                } else if key == "run/main_scene" {
                    if let Some(rel) = res_to_rel(&unquote(val)) {
                        meta.main_scene = Some(rel.clone());
                        meta.entry_resources
                            .push((rel, "project.godot main_scene".into()));
                    }
                } else if val.contains("res://") {
                    for res in extract_all_res_paths(val) {
                        meta.entry_resources
                            .push((res, format!("project.godot [application] {key}")));
                    }
                }
            }
            "autoload" => {
                let raw_val = unquote(val);
                let singleton = raw_val.starts_with('*');
                if let Some(rel) = res_to_rel(&raw_val) {
                    meta.autoloads.push(AutoloadEntry {
                        name: key.to_string(),
                        path: rel.clone(),
                        singleton,
                        line: line_no,
                    });
                    meta.entry_resources
                        .push((rel, format!("project.godot autoload {key}")));
                }
            }
            "input" => {
                if !key.contains('/') && !key.starts_with('"') && !key.is_empty() {
                    meta.input_actions.push(key.to_string());
                }
            }
            "editor_plugins" => {
                if key == "enabled" {
                    for res in extract_all_res_paths(val) {
                        meta.enabled_plugins.push(res.clone());
                        meta.entry_resources
                            .push((res.clone(), "project.godot enabled plugin".into()));
                        if let Some(plugin_script) = resolve_plugin_script(root, &res) {
                            meta.entry_resources
                                .push((plugin_script, format!("plugin.cfg ({res})")));
                        }
                    }
                }
            }
            _ => {
                if val.contains("res://") {
                    for res in extract_all_res_paths(val) {
                        meta.entry_resources
                            .push((res, format!("project.godot [{section}] {key}")));
                    }
                }
            }
        }
    }

    if root.join("default_bus_layout.tres").is_file() {
        meta.entry_resources.push((
            "default_bus_layout.tres".into(),
            "Godot default audio bus layout".into(),
        ));
    }

    meta
}

fn resolve_plugin_script(root: &Path, plugin_cfg_rel: &str) -> Option<String> {
    let cfg_path = root.join(plugin_cfg_rel);
    let raw = std::fs::read_to_string(&cfg_path).ok()?;
    let script_val = extract_kv_quoted(&raw, "script=")?;
    let dir = Path::new(plugin_cfg_rel).parent()?;
    let combined = dir.join(script_val);
    Some(normalize_rel(&combined))
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

pub fn extract_all_res_paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 6 < bytes.len() {
        if &bytes[i..i + 6] == b"res://" {
            let start = i;
            i += 6;
            while i < bytes.len()
                && !matches!(bytes[i], b'"' | b'\'' | b' ' | b'\t' | b'\r' | b'\n' | b')' | b',' | b']' | b'}')
            {
                i += 1;
            }
            let raw = &text[start..i];
            if let Some(rel) = res_to_rel(raw) {
                out.push(rel);
            }
        } else {
            i += 1;
        }
    }
    out
}

pub fn extract_all_uid_paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 6 < bytes.len() {
        if &bytes[i..i + 6] == b"uid://" {
            let start = i;
            i += 6;
            while i < bytes.len()
                && !matches!(bytes[i], b'"' | b'\'' | b' ' | b'\t' | b'\r' | b'\n' | b')' | b',' | b']' | b'}')
            {
                i += 1;
            }
            let raw = &text[start..i];
            if raw.len() > 6 {
                out.push(raw.to_string());
            }
        } else {
            i += 1;
        }
    }
    out
}

fn extract_kv_quoted(content: &str, key_eq: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(key_eq) {
            return Some(unquote(rest));
        }
    }
    None
}
