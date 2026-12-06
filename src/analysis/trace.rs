use std::collections::VecDeque;

use rustc_hash::FxHashMap;
use serde::Serialize;

use crate::graph::{DepKind, ProjectIndex};

#[derive(Debug, Clone, Serialize)]
pub struct TraceEdge {
    pub file: String,
    pub line: usize,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TraceDefinition {
    pub file: String,
    pub line: usize,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TraceReport {
    pub query: String,
    pub resolved_file: Option<String>,
    pub reachable: bool,
    pub entry_path: Vec<String>,
    pub definitions: Vec<TraceDefinition>,
    pub incoming_deps: Vec<TraceEdge>,
    pub outgoing_deps: Vec<TraceEdge>,
    pub symbol_references: Vec<TraceEdge>,
    pub safe_to_remove: bool,
}

pub fn trace_target(index: &ProjectIndex, query: &str) -> TraceReport {
    let normalized = query.trim().trim_start_matches("res://").replace('\\', "/");

    let resolved_file = if index.files.all_files.contains(&normalized) {
        Some(normalized.clone())
    } else if let Some(f) = index.class_to_file.get(&normalized) {
        Some(f.clone())
    } else if let Some(f) = index.autoload_to_file.get(&normalized) {
        Some(f.clone())
    } else {
        index
            .files
            .all_files
            .iter()
            .find(|f| f.ends_with(&format!("/{normalized}")))
            .cloned()
    };

    let mut definitions = Vec::new();
    let mut incoming_deps = Vec::new();
    let mut outgoing_deps = Vec::new();
    let mut symbol_references = Vec::new();

    if let Some(ref file) = resolved_file {
        if let Some(reasons) = index.entry_points.get(file) {
            for r in reasons {
                definitions.push(TraceDefinition {
                    file: file.clone(),
                    line: 1,
                    kind: format!("entry_point ({r})"),
                });
            }
        }
        if let Some(script) = index.scripts.get(file)
            && let Some((ref cn, line)) = script.class_name
        {
            definitions.push(TraceDefinition {
                file: file.clone(),
                line,
                kind: format!("class_name {cn}"),
            });
        }
        if let Some(rev) = index.reverse_edges.get(file) {
            for (from, kind, line) in rev {
                incoming_deps.push(TraceEdge {
                    file: from.clone(),
                    line: *line,
                    kind: format!("{kind:?}"),
                });
            }
        }
        if let Some(out) = index.edges.get(file) {
            for e in out {
                outgoing_deps.push(TraceEdge {
                    file: e.to.clone(),
                    line: e.line,
                    kind: format!("{:?}", e.kind),
                });
            }
        }
    }

    let symbol_name = if resolved_file.is_some()
        && index.class_to_file.contains_key(&normalized)
    {
        Some(normalized.as_str())
    } else if resolved_file.is_some() && index.autoload_to_file.contains_key(&normalized) {
        Some(normalized.as_str())
    } else if resolved_file.is_none() {
        Some(normalized.as_str())
    } else {
        None
    };

    if let Some(sym) = symbol_name {
        for (file, script) in &index.scripts {
            if let Some((ref cn, line)) = script.class_name
                && cn == sym
            {
                definitions.push(TraceDefinition {
                    file: file.clone(),
                    line,
                    kind: "class_name".into(),
                });
            }
            for d in &script.decls {
                if d.name == sym {
                    definitions.push(TraceDefinition {
                        file: file.clone(),
                        line: d.line,
                        kind: format!("{:?}", d.kind),
                    });
                }
            }
            for hit in &script.ref_hits {
                if hit.name == sym {
                    symbol_references.push(TraceEdge {
                        file: file.clone(),
                        line: hit.line,
                        kind: "script_ref".into(),
                    });
                }
            }
        }
        for (file, res) in &index.resources {
            for conn in &res.connections {
                if conn.method == sym || conn.signal == sym {
                    symbol_references.push(TraceEdge {
                        file: file.clone(),
                        line: conn.line,
                        kind: format!("scene_connection({} -> {})", conn.signal, conn.method),
                    });
                }
            }
        }
        for al in &index.files.meta.autoloads {
            if al.name == sym {
                definitions.push(TraceDefinition {
                    file: "project.godot".into(),
                    line: al.line,
                    kind: format!("autoload -> {}", al.path),
                });
            }
        }
    }

    incoming_deps.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
    outgoing_deps.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
    symbol_references.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
    symbol_references.dedup_by(|a, b| a.file == b.file && a.line == b.line && a.kind == b.kind);

    let (reachable, entry_path) = match resolved_file {
        Some(ref f) => (
            index.reachable_files.contains(f),
            shortest_entry_path(index, f),
        ),
        None => (!symbol_references.is_empty(), Vec::new()),
    };

    let safe_to_remove = if resolved_file.is_some() {
        !reachable && incoming_deps.is_empty() && symbol_references.is_empty()
    } else {
        !definitions.is_empty() && symbol_references.is_empty()
    };

    TraceReport {
        query: query.to_string(),
        resolved_file,
        reachable,
        entry_path,
        definitions,
        incoming_deps,
        outgoing_deps,
        symbol_references,
        safe_to_remove,
    }
}

fn shortest_entry_path(index: &ProjectIndex, target: &str) -> Vec<String> {
    if !index.reachable_files.contains(target) {
        return Vec::new();
    }
    if index.entry_points.contains_key(target) {
        return vec![target.to_string()];
    }

    let mut parent: FxHashMap<String, String> = FxHashMap::default();
    let mut q = VecDeque::new();
    for ep in index.entry_points.keys() {
        parent.insert(ep.clone(), String::new());
        q.push_back(ep.clone());
    }

    while let Some(curr) = q.pop_front() {
        if let Some(out) = index.edges.get(&curr) {
            for e in out {
                if matches!(e.kind, DepKind::DynamicPattern) && e.to != target {
                    continue;
                }
                if !parent.contains_key(&e.to) {
                    parent.insert(e.to.clone(), curr.clone());
                    if e.to == target {
                        let mut path = vec![target.to_string()];
                        let mut cur = curr.clone();
                        while !cur.is_empty() {
                            path.push(cur.clone());
                            cur = parent.get(&cur).cloned().unwrap_or_default();
                        }
                        path.reverse();
                        return path;
                    }
                    q.push_back(e.to.clone());
                }
            }
        }
    }
    Vec::new()
}
