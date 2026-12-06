use std::collections::VecDeque;
use std::path::Path;

use anyhow::Result;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;

use crate::config::Config;
use crate::parser::{ExtendsTarget, ParsedScript, ResRefKind, parse_gdscript};
use crate::project::{ProjectFiles, discover_project};
use crate::resource::{
    ResourceFileData, parse_import_refs, parse_scene_or_resource, parse_shader_includes,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DepKind {
    Preload,
    Load,
    Extends,
    ClassRef,
    AutoloadRef,
    SceneExtResource,
    ImportRef,
    ShaderInclude,
    StringRef,
    DynamicPattern,
}

#[derive(Debug, Clone, Serialize)]
pub struct DepEdge {
    pub to: String,
    pub kind: DepKind,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnresolvedRef {
    pub file: String,
    pub line: usize,
    pub target: String,
    pub kind: DepKind,
}

pub struct ProjectIndex {
    pub files: ProjectFiles,
    pub scripts: FxHashMap<String, ParsedScript>,
    pub resources: FxHashMap<String, ResourceFileData>,
    pub class_to_file: FxHashMap<String, String>,
    pub autoload_to_file: FxHashMap<String, String>,
    pub parent_script: FxHashMap<String, String>,
    pub child_scripts: FxHashMap<String, Vec<String>>,
    pub edges: FxHashMap<String, Vec<DepEdge>>,
    pub reverse_edges: FxHashMap<String, Vec<(String, DepKind, usize)>>,
    pub entry_points: FxHashMap<String, Vec<String>>,
    pub reachable_files: FxHashSet<String>,
    pub unresolved: Vec<UnresolvedRef>,
}

impl ProjectIndex {
    pub fn build(root: &Path, config: &Config, production: bool) -> Result<Self> {
        let mut files = discover_project(root, config, production)?;

        let parsed_scripts: Vec<(String, ParsedScript)> = files
            .gd_files
            .par_iter()
            .filter_map(|rel| {
                let raw = std::fs::read_to_string(files.root.join(rel)).ok()?;
                Some((rel.clone(), parse_gdscript(rel, &raw)))
            })
            .collect();

        let res_paths: Vec<String> = files
            .tscn_files
            .iter()
            .chain(files.tres_files.iter())
            .cloned()
            .collect();

        let parsed_resources: Vec<(String, ResourceFileData)> = res_paths
            .par_iter()
            .filter_map(|rel| {
                let raw = std::fs::read_to_string(files.root.join(rel)).ok()?;
                Some((rel.clone(), parse_scene_or_resource(rel, &raw)))
            })
            .collect();

        let parsed_imports: Vec<(String, Vec<(String, usize)>)> = files
            .import_files
            .par_iter()
            .filter_map(|rel| {
                let raw = std::fs::read_to_string(files.root.join(rel)).ok()?;
                Some(parse_import_refs(rel, &raw))
            })
            .collect();

        let parsed_shaders: Vec<(String, Vec<(String, usize)>)> = files
            .shader_files
            .par_iter()
            .filter_map(|rel| {
                let raw = std::fs::read_to_string(files.root.join(rel)).ok()?;
                Some((rel.clone(), parse_shader_includes(&raw)))
            })
            .collect();

        let mut scripts = FxHashMap::default();
        let mut class_to_file = FxHashMap::default();
        for (rel, script) in parsed_scripts {
            if let Some((ref cn, _)) = script.class_name {
                class_to_file.insert(cn.clone(), rel.clone());
            }
            scripts.insert(rel, script);
        }

        let mut resources = FxHashMap::default();
        for (rel, res) in parsed_resources {
            if let Some(ref uid) = res.file_uid {
                files.uid_map.insert(uid.clone(), rel.clone());
            }
            resources.insert(rel, res);
        }

        let mut autoload_to_file = FxHashMap::default();
        for al in &files.meta.autoloads {
            autoload_to_file.insert(al.name.clone(), al.path.clone());
        }

        let mut edges: FxHashMap<String, Vec<DepEdge>> = FxHashMap::default();
        let mut reverse_edges: FxHashMap<String, Vec<(String, DepKind, usize)>> =
            FxHashMap::default();
        let mut unresolved = Vec::new();
        let mut parent_script = FxHashMap::default();
        let mut child_scripts: FxHashMap<String, Vec<String>> = FxHashMap::default();

        let mut add_edge = |from: &str, to: String, kind: DepKind, line: usize| {
            if from == to {
                return;
            }
            edges.entry(from.to_string()).or_default().push(DepEdge {
                to: to.clone(),
                kind,
                line,
            });
            reverse_edges
                .entry(to)
                .or_default()
                .push((from.to_string(), kind, line));
        };

        let all_files_vec: Vec<String> = files.all_files.iter().cloned().collect();

        for (rel, script) in &scripts {
            if let Some((ref ext, line)) = script.extends {
                match ext {
                    ExtendsTarget::ClassName(cn) => {
                        let base = cn.split('.').next().unwrap_or(cn);
                        if let Some(target_file) = class_to_file.get(base) {
                            parent_script.insert(rel.clone(), target_file.clone());
                            child_scripts
                                .entry(target_file.clone())
                                .or_default()
                                .push(rel.clone());
                            add_edge(rel, target_file.clone(), DepKind::Extends, line);
                        }
                    }
                    ExtendsTarget::ScriptPath(raw) => {
                        if let Some(target) = resolve_target(raw, &files) {
                            parent_script.insert(rel.clone(), target.clone());
                            child_scripts
                                .entry(target.clone())
                                .or_default()
                                .push(rel.clone());
                            add_edge(rel, target, DepKind::Extends, line);
                        }
                    }
                }
            }

            for rref in &script.res_refs {
                let dep_kind = match rref.kind {
                    ResRefKind::Preload => DepKind::Preload,
                    ResRefKind::Load => DepKind::Load,
                    ResRefKind::Extends => DepKind::Extends,
                    ResRefKind::StringLiteral | ResRefKind::UidLiteral => DepKind::StringRef,
                };
                if let Some(target) = resolve_target(&rref.raw, &files) {
                    if files.all_files.contains(&target) {
                        add_edge(rel, target, dep_kind, rref.line);
                    } else if !is_ignored_missing(&target, &files)
                        && matches!(
                            rref.kind,
                            ResRefKind::Preload | ResRefKind::Load | ResRefKind::Extends
                        )
                    {
                        unresolved.push(UnresolvedRef {
                            file: rel.clone(),
                            line: rref.line,
                            target: rref.raw.clone(),
                            kind: dep_kind,
                        });
                    }
                } else if matches!(
                    rref.kind,
                    ResRefKind::Preload | ResRefKind::Load | ResRefKind::Extends
                ) {
                    unresolved.push(UnresolvedRef {
                        file: rel.clone(),
                        line: rref.line,
                        target: rref.raw.clone(),
                        kind: dep_kind,
                    });
                }
            }

            for pat in &script.dynamic_patterns {
                for candidate in &all_files_vec {
                    if candidate.starts_with(&pat.prefix)
                        && pat
                            .suffix
                            .as_ref()
                            .map(|suf| candidate.ends_with(suf))
                            .unwrap_or(true)
                    {
                        add_edge(rel, candidate.clone(), DepKind::DynamicPattern, pat.line);
                    }
                }
            }

            let mut seen_class_edges = FxHashSet::default();
            for hit in &script.ref_hits {
                if let Some(target) = class_to_file.get(&hit.name) {
                    if target != rel && seen_class_edges.insert(target.clone()) {
                        add_edge(rel, target.clone(), DepKind::ClassRef, hit.line);
                    }
                }
                if let Some(target) = autoload_to_file.get(&hit.name) {
                    if target != rel && seen_class_edges.insert(target.clone()) {
                        add_edge(rel, target.clone(), DepKind::AutoloadRef, hit.line);
                    }
                }
            }
        }

        for (rel, res) in &resources {
            for ext in &res.ext_resources {
                let resolved = ext
                    .path
                    .as_ref()
                    .filter(|p| files.all_files.contains(*p))
                    .cloned()
                    .or_else(|| {
                        ext.uid
                            .as_ref()
                            .and_then(|u| files.uid_map.get(u))
                            .cloned()
                    })
                    .or_else(|| ext.path.clone());

                if let Some(target) = resolved {
                    if files.all_files.contains(&target) {
                        add_edge(rel, target, DepKind::SceneExtResource, ext.line);
                    } else if !is_ignored_missing(&target, &files) {
                        unresolved.push(UnresolvedRef {
                            file: rel.clone(),
                            line: ext.line,
                            target: format!("res://{target}"),
                            kind: DepKind::SceneExtResource,
                        });
                    }
                }
            }

            for (extra, line) in &res.extra_res_refs {
                if files.all_files.contains(extra) {
                    add_edge(rel, extra.clone(), DepKind::StringRef, *line);
                }
            }
        }

        for (owner, refs) in parsed_imports {
            if files.all_files.contains(&owner) {
                for (target, line) in refs {
                    if files.all_files.contains(&target) {
                        add_edge(&owner, target, DepKind::ImportRef, line);
                    }
                }
            }
        }

        for (shader, refs) in parsed_shaders {
            for (target, line) in refs {
                if files.all_files.contains(&target) {
                    add_edge(&shader, target, DepKind::ShaderInclude, line);
                } else if !is_ignored_missing(&target, &files) {
                    unresolved.push(UnresolvedRef {
                        file: shader.clone(),
                        line,
                        target: format!("res://{target}"),
                        kind: DepKind::ShaderInclude,
                    });
                }
            }
        }

        let mut entry_points: FxHashMap<String, Vec<String>> = FxHashMap::default();
        for (rel, reason) in &files.meta.entry_resources {
            if files.all_files.contains(rel) {
                entry_points
                    .entry(rel.clone())
                    .or_default()
                    .push(reason.clone());
            } else if !is_ignored_missing(rel, &files) {
                unresolved.push(UnresolvedRef {
                    file: "project.godot".into(),
                    line: 1,
                    target: format!("res://{rel}"),
                    kind: DepKind::StringRef,
                });
            }
        }

        let mut runtime_entry_scripts = FxHashSet::default();
        for (rel, script) in &scripts {
            if let Some((ExtendsTarget::ClassName(ref base), _)) = script.extends {
                if matches!(
                    base.as_str(),
                    "SceneTree"
                        | "MainLoop"
                        | "EditorScript"
                        | "EditorPlugin"
                        | "EditorScenePostImport"
                        | "EditorImportPlugin"
                        | "EditorInspectorPlugin"
                        | "EditorExportPlugin"
                ) {
                    runtime_entry_scripts.insert(rel.clone());
                    entry_points
                        .entry(rel.clone())
                        .or_default()
                        .push(format!("extends {base}"));
                }
            }
        }
        for rel in scripts.keys() {
            if runtime_entry_scripts.contains(rel) {
                continue;
            }
            let mut curr = rel.as_str();
            let mut seen = FxHashSet::default();
            while let Some(parent) = parent_script.get(curr) {
                if !seen.insert(parent.as_str()) {
                    break;
                }
                if runtime_entry_scripts.contains(parent) {
                    entry_points
                        .entry(rel.clone())
                        .or_default()
                        .push(format!("extends {parent}"));
                    break;
                }
                curr = parent.as_str();
            }
        }

        let user_entries = Config::compile_globs(&config.entry_points)?;
        for f in &files.all_files {
            if user_entries.is_match(f) {
                entry_points
                    .entry(f.clone())
                    .or_default()
                    .push("gallow.toml entry_points".into());
            }
        }

        let mut reachable_files = FxHashSet::default();
        let mut queue = VecDeque::new();
        for ep in entry_points.keys() {
            if reachable_files.insert(ep.clone()) {
                queue.push_back(ep.clone());
            }
        }
        while let Some(curr) = queue.pop_front() {
            if let Some(out) = edges.get(&curr) {
                for e in out {
                    if reachable_files.insert(e.to.clone()) {
                        queue.push_back(e.to.clone());
                    }
                }
            }
        }

        unresolved.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
        unresolved.dedup_by(|a, b| a.file == b.file && a.line == b.line && a.target == b.target);

        Ok(Self {
            files,
            scripts,
            resources,
            class_to_file,
            autoload_to_file,
            parent_script,
            child_scripts,
            edges,
            reverse_edges,
            entry_points,
            reachable_files,
            unresolved,
        })
    }

    pub fn ancestors(&self, script: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        let mut curr = script.to_string();
        while let Some(p) = self.parent_script.get(&curr) {
            if !seen.insert(p.clone()) {
                break;
            }
            out.push(p.clone());
            curr = p.clone();
        }
        out
    }

    pub fn descendants(&self, script: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = FxHashSet::default();
        let mut q = VecDeque::new();
        q.push_back(script.to_string());
        while let Some(curr) = q.pop_front() {
            if let Some(kids) = self.child_scripts.get(&curr) {
                for k in kids {
                    if seen.insert(k.clone()) {
                        out.push(k.clone());
                        q.push_back(k.clone());
                    }
                }
            }
        }
        out
    }

    pub fn find_cycles(&self, scripts_only: bool) -> Vec<Vec<String>> {
        let mut nodes: Vec<String> = if scripts_only {
            self.files.gd_files.clone()
        } else {
            self.files
                .gd_files
                .iter()
                .chain(self.files.tscn_files.iter())
                .chain(self.files.tres_files.iter())
                .cloned()
                .collect()
        };
        nodes.sort();
        let node_set: FxHashSet<&str> = nodes.iter().map(|s| s.as_str()).collect();

        let mut index_counter = 0usize;
        let mut indices: FxHashMap<&str, usize> = FxHashMap::default();
        let mut lowlink: FxHashMap<&str, usize> = FxHashMap::default();
        let mut on_stack: FxHashSet<&str> = FxHashSet::default();
        let mut stack: Vec<&str> = Vec::new();
        let mut sccs: Vec<Vec<String>> = Vec::new();

        #[allow(clippy::too_many_arguments)]
        fn strongconnect<'a>(
            v: &'a str,
            index_counter: &mut usize,
            indices: &mut FxHashMap<&'a str, usize>,
            lowlink: &mut FxHashMap<&'a str, usize>,
            on_stack: &mut FxHashSet<&'a str>,
            stack: &mut Vec<&'a str>,
            sccs: &mut Vec<Vec<String>>,
            edges: &'a FxHashMap<String, Vec<DepEdge>>,
            node_set: &FxHashSet<&'a str>,
        ) {
            indices.insert(v, *index_counter);
            lowlink.insert(v, *index_counter);
            *index_counter += 1;
            stack.push(v);
            on_stack.insert(v);

            if let Some(outgoing) = edges.get(v) {
                let mut seen_neighbors = FxHashSet::default();
                for edge in outgoing {
                    if matches!(
                        edge.kind,
                        DepKind::DynamicPattern | DepKind::StringRef | DepKind::Load
                    ) {
                        continue;
                    }
                    let w = edge.to.as_str();
                    if !node_set.contains(w) || !seen_neighbors.insert(w) {
                        continue;
                    }
                    if !indices.contains_key(w) {
                        strongconnect(
                            w,
                            index_counter,
                            indices,
                            lowlink,
                            on_stack,
                            stack,
                            sccs,
                            edges,
                            node_set,
                        );
                        let lw = lowlink[w];
                        let lv = lowlink[v];
                        lowlink.insert(v, lv.min(lw));
                    } else if on_stack.contains(w) {
                        let iw = indices[w];
                        let lv = lowlink[v];
                        lowlink.insert(v, lv.min(iw));
                    }
                }
            }

            if lowlink[v] == indices[v] {
                let mut comp = Vec::new();
                while let Some(w) = stack.pop() {
                    on_stack.remove(w);
                    comp.push(w.to_string());
                    if w == v {
                        break;
                    }
                }
                if comp.len() > 1 {
                    comp.sort();
                    sccs.push(comp);
                }
            }
        }

        for n in &nodes {
            if !indices.contains_key(n.as_str()) {
                strongconnect(
                    n.as_str(),
                    &mut index_counter,
                    &mut indices,
                    &mut lowlink,
                    &mut on_stack,
                    &mut stack,
                    &mut sccs,
                    &self.edges,
                    &node_set,
                );
            }
        }

        let mut cycles = Vec::new();
        for scc in sccs {
            let scc_set: FxHashSet<&str> = scc.iter().map(|s| s.as_str()).collect();
            if let Some(cycle) = extract_cycle_in_scc(&scc[0], &scc_set, &self.edges) {
                cycles.push(cycle);
            } else {
                cycles.push(scc);
            }
        }
        cycles.sort();
        cycles
    }
}

fn extract_cycle_in_scc(
    start: &str,
    scc: &FxHashSet<&str>,
    edges: &FxHashMap<String, Vec<DepEdge>>,
) -> Option<Vec<String>> {
    let mut prev: FxHashMap<String, String> = FxHashMap::default();
    let mut q = VecDeque::new();
    q.push_back(start.to_string());

    while let Some(curr) = q.pop_front() {
        if let Some(outgoing) = edges.get(&curr) {
            for e in outgoing {
                if matches!(
                    e.kind,
                    DepKind::DynamicPattern | DepKind::StringRef | DepKind::Load
                ) {
                    continue;
                }
                if !scc.contains(e.to.as_str()) {
                    continue;
                }
                if e.to == start {
                    let mut path = vec![start.to_string()];
                    let mut cur = curr.clone();
                    while cur != start {
                        path.push(cur.clone());
                        cur = prev.get(&cur)?.clone();
                    }
                    path.push(start.to_string());
                    path.reverse();
                    return Some(path);
                }
                if !prev.contains_key(&e.to) && e.to != start {
                    prev.insert(e.to.clone(), curr.clone());
                    q.push_back(e.to.clone());
                }
            }
        }
    }
    None
}

fn resolve_target(raw: &str, files: &ProjectFiles) -> Option<String> {
    if raw.starts_with("uid://") {
        return files.uid_map.get(raw).cloned();
    }
    crate::project::res_to_rel(raw)
}

fn is_ignored_missing(rel: &str, files: &ProjectFiles) -> bool {
    files.root.join(rel).exists()
}
