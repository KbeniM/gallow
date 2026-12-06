use anyhow::Result;
use globset::GlobSet;
use rustc_hash::FxHashSet;
use serde::Serialize;

use crate::config::Config;
use crate::graph::{DepKind, ProjectIndex};

#[derive(Debug, Clone, Serialize)]
pub struct BoundaryViolation {
    pub rule: String,
    pub from: String,
    pub to: String,
    pub line: usize,
    pub kind: DepKind,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CouplingMetric {
    pub file: String,
    pub fan_in: usize,
    pub fan_out: usize,
    pub instability: f64,
    pub high_fan_out: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArchitectureReport {
    pub cycles: Vec<Vec<String>>,
    pub boundary_violations: Vec<BoundaryViolation>,
    pub coupling: Vec<CouplingMetric>,
    pub total_edges: usize,
    pub total_issues: usize,
}

struct CompiledLayer {
    name: String,
    paths: GlobSet,
    allow: FxHashSet<String>,
    deny: FxHashSet<String>,
}

struct CompiledRule {
    name: String,
    from: GlobSet,
    deny: GlobSet,
    reason: String,
}

pub fn analyze_architecture(
    index: &ProjectIndex,
    config: &Config,
    scripts_only_cycles: bool,
    changed_files: Option<&FxHashSet<String>>,
) -> Result<ArchitectureReport> {
    let mut cycles = if config.architecture.check_cycles {
        index.find_cycles(scripts_only_cycles)
    } else {
        Vec::new()
    };

    if let Some(changed) = changed_files {
        cycles.retain(|c| c.iter().any(|f| changed.contains(f)));
    }

    let mut layers = Vec::new();
    for lr in &config.architecture.layers {
        layers.push(CompiledLayer {
            name: lr.name.clone(),
            paths: Config::compile_globs(&lr.paths)?,
            allow: lr.allow.iter().cloned().collect(),
            deny: lr.deny.iter().cloned().collect(),
        });
    }

    let mut rules = Vec::new();
    for br in &config.architecture.rules {
        rules.push(CompiledRule {
            name: br.name.clone(),
            from: Config::compile_globs(&br.from)?,
            deny: Config::compile_globs(&br.deny)?,
            reason: br
                .reason
                .clone()
                .unwrap_or_else(|| format!("dependency forbidden by rule '{}'", br.name)),
        });
    }

    let mut boundary_violations = Vec::new();
    let mut total_edges = 0usize;

    for (from, outgoing) in &index.edges {
        total_edges += outgoing.len();
        if let Some(changed) = changed_files
            && !changed.contains(from)
        {
            continue;
        }

        let from_layer = layers.iter().find(|l| l.paths.is_match(from));

        for edge in outgoing {
            if matches!(edge.kind, DepKind::DynamicPattern) {
                continue;
            }
            let to = &edge.to;

            if let Some(fl) = from_layer
                && let Some(tl) = layers.iter().find(|l| l.paths.is_match(to))
                && fl.name != tl.name
            {
                let denied = fl.deny.contains(&tl.name)
                    || (!fl.allow.is_empty() && !fl.allow.contains(&tl.name));
                if denied {
                    boundary_violations.push(BoundaryViolation {
                        rule: format!("layer:{}", fl.name),
                        from: from.clone(),
                        to: to.clone(),
                        line: edge.line,
                        kind: edge.kind,
                        reason: format!(
                            "layer '{}' may not depend on layer '{}'",
                            fl.name, tl.name
                        ),
                    });
                }
            }

            for rule in &rules {
                if rule.from.is_match(from) && rule.deny.is_match(to) {
                    boundary_violations.push(BoundaryViolation {
                        rule: rule.name.clone(),
                        from: from.clone(),
                        to: to.clone(),
                        line: edge.line,
                        kind: edge.kind,
                        reason: rule.reason.clone(),
                    });
                }
            }
        }
    }

    boundary_violations.sort_by(|a, b| {
        a.from
            .cmp(&b.from)
            .then(a.line.cmp(&b.line))
            .then(a.to.cmp(&b.to))
    });
    boundary_violations
        .dedup_by(|a, b| a.rule == b.rule && a.from == b.from && a.to == b.to);

    let max_fan_out = config.architecture.max_fan_out;
    let mut coupling = Vec::new();
    for gd in &index.files.gd_files {
        if let Some(changed) = changed_files
            && !changed.contains(gd)
        {
            continue;
        }
        let fan_out = index
            .edges
            .get(gd)
            .map(|es| {
                es.iter()
                    .filter(|e| !matches!(e.kind, DepKind::DynamicPattern))
                    .map(|e| e.to.as_str())
                    .collect::<FxHashSet<_>>()
                    .len()
            })
            .unwrap_or(0);
        let fan_in = index
            .reverse_edges
            .get(gd)
            .map(|es| {
                es.iter()
                    .filter(|(_, k, _)| !matches!(k, DepKind::DynamicPattern))
                    .map(|(f, _, _)| f.as_str())
                    .collect::<FxHashSet<_>>()
                    .len()
            })
            .unwrap_or(0);
        let denom = fan_in + fan_out;
        let instability = if denom > 0 {
            ((fan_out as f64 / denom as f64) * 100.0).round() / 100.0
        } else {
            0.0
        };
        coupling.push(CouplingMetric {
            file: gd.clone(),
            fan_in,
            fan_out,
            instability,
            high_fan_out: fan_out > max_fan_out,
        });
    }
    coupling.sort_by(|a, b| b.fan_out.cmp(&a.fan_out).then(b.fan_in.cmp(&a.fan_in)));

    let total_issues = cycles.len() + boundary_violations.len();

    Ok(ArchitectureReport {
        cycles,
        boundary_violations,
        coupling,
        total_edges,
        total_issues,
    })
}

pub fn to_dot(index: &ProjectIndex, scripts_only: bool) -> String {
    let mut out = String::from("digraph gallow {\n  rankdir=LR;\n  node [shape=box, fontname=\"monospace\"];\n");
    let mut keys: Vec<&String> = index.edges.keys().collect();
    keys.sort();
    for from in keys {
        if scripts_only && !from.ends_with(".gd") {
            continue;
        }
        let mut seen = FxHashSet::default();
        for edge in &index.edges[from] {
            if matches!(edge.kind, DepKind::DynamicPattern) {
                continue;
            }
            if scripts_only && !edge.to.ends_with(".gd") {
                continue;
            }
            if seen.insert(edge.to.as_str()) {
                out.push_str(&format!("  \"{}\" -> \"{}\";\n", from, edge.to));
            }
        }
    }
    out.push_str("}\n");
    out
}
