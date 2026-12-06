use owo_colors::OwoColorize;
use serde::Serialize;
use serde_json::json;

use crate::FullReport;
use crate::analysis::architecture::ArchitectureReport;
use crate::analysis::audit::{AuditReport, AuditVerdict};
use crate::analysis::dead_code::DeadCodeReport;
use crate::analysis::dupes::DupesReport;
use crate::analysis::health::HealthReport;
use crate::analysis::trace::TraceReport;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
    Compact,
    Sarif,
}

pub fn print_json<T: Serialize>(value: &T) {
    match serde_json::to_string_pretty(value) {
        Ok(s) => println!("{s}"),
        Err(e) => eprintln!("failed to serialize json: {e}"),
    }
}

pub fn render_full_text(report: &FullReport, color: bool) -> String {
    let mut out = String::new();
    let title = report
        .summary
        .project_name
        .as_deref()
        .unwrap_or("Godot Project");

    out.push_str(&format!(
        "\n{}  {} ({} scripts, {} scenes, {} resources, {} assets) in {}ms\n",
        paint_bold("gallow", color),
        paint_cyan(title, color),
        report.summary.scripts,
        report.summary.scenes,
        report.summary.resources,
        report.summary.assets,
        report.summary.elapsed_ms,
    ));
    out.push_str(&format!(
        "Health: {} ({}/100)  |  Dead code: {}  |  Dupes: {:.1}% ({} groups)  |  Cycles: {}  |  Boundaries: {}\n\n",
        paint_grade(&report.health.grade, color),
        report.health.score,
        report.dead_code.total_issues,
        report.dupes.duplication_percent,
        report.dupes.total_groups,
        report.architecture.cycles.len(),
        report.architecture.boundary_violations.len(),
    ));

    out.push_str(&render_dead_code_text(&report.dead_code, color, 20));
    out.push_str(&render_health_text(&report.health, color, 10));
    out.push_str(&render_dupes_text(&report.dupes, color, 10));
    out.push_str(&render_architecture_text(&report.architecture, color, 10));
    out
}

pub fn render_dead_code_text(report: &DeadCodeReport, color: bool, max_per_section: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{} ({} total)\n",
        paint_section("Dead Code", color),
        report.total_issues
    ));

    if report.total_issues == 0 {
        out.push_str(&format!("  {}\n\n", paint_green("No dead code issues found.", color)));
        return out;
    }

    if !report.unresolved_refs.is_empty() {
        out.push_str(&format!(
            "  {} ({})\n",
            paint_red("Unresolved references", color),
            report.unresolved_refs.len()
        ));
        for u in report.unresolved_refs.iter().take(max_per_section) {
            out.push_str(&format!("    {}:{} -> {} ({:?})\n", u.file, u.line, u.target, u.kind));
        }
        append_truncation(&mut out, report.unresolved_refs.len(), max_per_section);
    }

    if !report.unused_files.is_empty() {
        out.push_str(&format!(
            "  {} ({})\n",
            paint_yellow("Unused scripts/scenes/resources", color),
            report.unused_files.len()
        ));
        for f in report.unused_files.iter().take(max_per_section) {
            out.push_str(&format!("    [{:?}] {}\n", f.category, f.file));
        }
        append_truncation(&mut out, report.unused_files.len(), max_per_section);
    }

    if !report.unused_assets.is_empty() {
        out.push_str(&format!(
            "  {} ({})\n",
            paint_yellow("Unused assets", color),
            report.unused_assets.len()
        ));
        for f in report.unused_assets.iter().take(max_per_section) {
            out.push_str(&format!("    {}\n", f.file));
        }
        append_truncation(&mut out, report.unused_assets.len(), max_per_section);
    }

    if !report.unused_autoloads.is_empty() {
        out.push_str(&format!(
            "  {} ({})\n",
            paint_yellow("Unused autoloads", color),
            report.unused_autoloads.len()
        ));
        for a in report.unused_autoloads.iter().take(max_per_section) {
            out.push_str(&format!("    project.godot:{}  {} ({})\n", a.line, a.name, a.path));
        }
        append_truncation(&mut out, report.unused_autoloads.len(), max_per_section);
    }

    if !report.unused_class_names.is_empty() {
        out.push_str(&format!(
            "  {} ({})\n",
            paint_yellow("Unreferenced class_name declarations", color),
            report.unused_class_names.len()
        ));
        for c in report.unused_class_names.iter().take(max_per_section) {
            out.push_str(&format!("    {}:{}  class_name {}\n", c.file, c.line, c.class_name));
        }
        append_truncation(&mut out, report.unused_class_names.len(), max_per_section);
    }

    if !report.unused_symbols.is_empty() {
        out.push_str(&format!(
            "  {} ({})\n",
            paint_yellow("Unused symbols", color),
            report.unused_symbols.len()
        ));
        for s in report.unused_symbols.iter().take(max_per_section) {
            let scope = s
                .owner_class
                .as_deref()
                .map(|c| format!("{c}."))
                .unwrap_or_default();
            out.push_str(&format!(
                "    {}:{}  {:?} {}{}\n",
                s.file, s.line, s.kind, scope, s.name
            ));
        }
        append_truncation(&mut out, report.unused_symbols.len(), max_per_section);
    }

    out.push('\n');
    out
}

pub fn render_health_text(report: &HealthReport, color: bool, limit: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{} — Score {}/100 ({})  |  {} scripts, {} funcs, avg cyc {:.2}, avg cog {:.2}\n",
        paint_section("Health & Complexity", color),
        report.score,
        paint_grade(&report.grade, color),
        report.total_scripts,
        report.total_functions,
        report.avg_cyclomatic,
        report.avg_cognitive,
    ));

    if !report.complex_functions.is_empty() {
        out.push_str(&format!(
            "  {} ({})\n",
            paint_yellow("Complex functions", color),
            report.complex_functions.len()
        ));
        for f in report.complex_functions.iter().take(limit) {
            out.push_str(&format!(
                "    {}:{}  {}()  [{}]\n",
                f.file,
                f.line,
                f.name,
                f.reasons.join(", ")
            ));
        }
        append_truncation(&mut out, report.complex_functions.len(), limit);
    }

    if !report.oversized_files.is_empty() {
        out.push_str(&format!(
            "  {} ({})\n",
            paint_yellow("Oversized scripts", color),
            report.oversized_files.len()
        ));
        for f in report.oversized_files.iter().take(limit) {
            out.push_str(&format!(
                "    {}  ({} lines, {} funcs, max cog {})\n",
                f.file, f.lines, f.functions, f.max_cognitive
            ));
        }
        append_truncation(&mut out, report.oversized_files.len(), limit);
    }

    if !report.hotspots.is_empty() {
        out.push_str(&format!("  {}\n", paint_cyan("Top hotspots (complexity x churn)", color)));
        for h in report.hotspots.iter().take(limit) {
            out.push_str(&format!(
                "    {:6.1}  {}  ({}L, max_cog={}, fan={}/{}, commits={})\n",
                h.hotspot_score, h.file, h.lines, h.max_cognitive, h.fan_in, h.fan_out, h.churn_commits
            ));
        }
    }

    out.push('\n');
    out
}

pub fn render_dupes_text(report: &DupesReport, color: bool, limit: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{} ({:?} mode) — {:.2}% duplicated ({} / {} code lines, {} groups)\n",
        paint_section("Duplication", color),
        report.mode,
        report.duplication_percent,
        report.duplicated_lines,
        report.total_lines,
        report.total_groups,
    ));

    if report.groups.is_empty() {
        out.push_str(&format!("  {}\n\n", paint_green("No duplicated blocks found.", color)));
        return out;
    }

    for (idx, g) in report.groups.iter().take(limit).enumerate() {
        out.push_str(&format!(
            "  Clone #{} ({} tokens, ~{} lines, {} occurrences)\n",
            idx + 1,
            g.token_count,
            g.line_count,
            g.instances.len()
        ));
        for inst in &g.instances {
            out.push_str(&format!(
                "    {}:{}-{}\n",
                inst.file, inst.start_line, inst.end_line
            ));
        }
    }
    append_truncation(&mut out, report.groups.len(), limit);
    out.push('\n');
    out
}

pub fn render_architecture_text(report: &ArchitectureReport, color: bool, limit: usize) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{} ({} edges, {} cycles, {} boundary violations)\n",
        paint_section("Architecture", color),
        report.total_edges,
        report.cycles.len(),
        report.boundary_violations.len(),
    ));

    if report.cycles.is_empty() && report.boundary_violations.is_empty() {
        out.push_str(&format!(
            "  {}\n",
            paint_green("No circular dependencies or boundary violations.", color)
        ));
    }

    if !report.cycles.is_empty() {
        out.push_str(&format!("  {} ({})\n", paint_red("Circular dependencies", color), report.cycles.len()));
        for c in report.cycles.iter().take(limit) {
            out.push_str(&format!("    {}\n", c.join(" -> ")));
        }
        append_truncation(&mut out, report.cycles.len(), limit);
    }

    if !report.boundary_violations.is_empty() {
        out.push_str(&format!(
            "  {} ({})\n",
            paint_red("Boundary violations", color),
            report.boundary_violations.len()
        ));
        for v in report.boundary_violations.iter().take(limit) {
            out.push_str(&format!(
                "    {}:{} -> {} [{}] ({})\n",
                v.from, v.line, v.to, v.rule, v.reason
            ));
        }
        append_truncation(&mut out, report.boundary_violations.len(), limit);
    }

    let high_coupling: Vec<_> = report.coupling.iter().filter(|c| c.high_fan_out).collect();
    if !high_coupling.is_empty() {
        out.push_str(&format!(
            "  {} ({})\n",
            paint_yellow("High fan-out scripts", color),
            high_coupling.len()
        ));
        for c in high_coupling.iter().take(limit) {
            out.push_str(&format!(
                "    {}  (fan_out={}, fan_in={}, instability={:.2})\n",
                c.file, c.fan_out, c.fan_in, c.instability
            ));
        }
    }

    out.push('\n');
    out
}

pub fn render_audit_text(report: &AuditReport, color: bool) -> String {
    let mut out = String::new();
    let verdict_str = match report.verdict {
        AuditVerdict::Pass => paint_green("PASS", color),
        AuditVerdict::Warn => paint_yellow("WARN", color),
        AuditVerdict::Fail => paint_red("FAIL", color),
    };
    out.push_str(&format!(
        "\n{}  verdict: {}  (base: {}, {} changed files)\n",
        paint_bold("gallow audit", color),
        verdict_str,
        report.base_ref,
        report.changed_files.len()
    ));
    for r in &report.reasons {
        out.push_str(&format!("  - {r}\n"));
    }
    out.push('\n');

    if report.dead_code.total_issues > 0 {
        out.push_str(&render_dead_code_text(&report.dead_code, color, 25));
    }
    if !report.health.complex_functions.is_empty() || !report.health.oversized_files.is_empty() {
        out.push_str(&render_health_text(&report.health, color, 15));
    }
    if !report.dupes.groups.is_empty() {
        out.push_str(&render_dupes_text(&report.dupes, color, 15));
    }
    if report.architecture.total_issues > 0 {
        out.push_str(&render_architecture_text(&report.architecture, color, 15));
    }
    out
}

pub fn render_trace_text(report: &TraceReport, color: bool) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "\n{}  {}\n",
        paint_bold("gallow trace", color),
        paint_cyan(&report.query, color)
    ));
    if let Some(ref f) = report.resolved_file {
        out.push_str(&format!("  File:       {f}\n"));
    }
    out.push_str(&format!("  Reachable:  {}\n", report.reachable));
    out.push_str(&format!(
        "  Removable:  {}\n",
        if report.safe_to_remove {
            paint_green("yes (no references found)", color)
        } else {
            paint_yellow("no (in use)", color)
        }
    ));
    if !report.entry_path.is_empty() {
        out.push_str(&format!("  Entry path: {}\n", report.entry_path.join(" -> ")));
    }
    if !report.definitions.is_empty() {
        out.push_str("  Definitions:\n");
        for d in &report.definitions {
            out.push_str(&format!("    {}:{}  {}\n", d.file, d.line, d.kind));
        }
    }
    if !report.incoming_deps.is_empty() {
        out.push_str(&format!("  Incoming deps ({}):\n", report.incoming_deps.len()));
        for e in &report.incoming_deps {
            out.push_str(&format!("    {}:{}  ({})\n", e.file, e.line, e.kind));
        }
    }
    if !report.outgoing_deps.is_empty() {
        out.push_str(&format!("  Outgoing deps ({}):\n", report.outgoing_deps.len()));
        for e in &report.outgoing_deps {
            out.push_str(&format!("    -> {} (line {}, {})\n", e.file, e.line, e.kind));
        }
    }
    if !report.symbol_references.is_empty() {
        out.push_str(&format!(
            "  Symbol references ({}):\n",
            report.symbol_references.len()
        ));
        for r in &report.symbol_references {
            out.push_str(&format!("    {}:{}  ({})\n", r.file, r.line, r.kind));
        }
    }
    out.push('\n');
    out
}

pub fn render_full_compact(report: &FullReport) -> String {
    let mut out = String::new();
    for u in &report.dead_code.unresolved_refs {
        out.push_str(&format!("{}:{}: error[unresolved-ref]: {} not found\n", u.file, u.line, u.target));
    }
    for f in &report.dead_code.unused_files {
        out.push_str(&format!("{}:1: warning[unused-file]: unused {:?}\n", f.file, f.category));
    }
    for f in &report.dead_code.unused_assets {
        out.push_str(&format!("{}:1: warning[unused-asset]: unused asset\n", f.file));
    }
    for a in &report.dead_code.unused_autoloads {
        out.push_str(&format!("project.godot:{}: warning[unused-autoload]: autoload '{}' is never referenced\n", a.line, a.name));
    }
    for c in &report.dead_code.unused_class_names {
        out.push_str(&format!("{}:{}: warning[unused-class-name]: class_name '{}' is never referenced\n", c.file, c.line, c.class_name));
    }
    for s in &report.dead_code.unused_symbols {
        out.push_str(&format!("{}:{}: warning[unused-symbol]: unused {:?} '{}'\n", s.file, s.line, s.kind, s.name));
    }
    for f in &report.health.complex_functions {
        out.push_str(&format!("{}:{}: warning[complexity]: {}() ({})\n", f.file, f.line, f.name, f.reasons.join(", ")));
    }
    for v in &report.architecture.boundary_violations {
        out.push_str(&format!("{}:{}: error[boundary]: {} -> {} ({})\n", v.from, v.line, v.rule, v.to, v.reason));
    }
    for c in &report.architecture.cycles {
        if let Some(first) = c.first() {
            out.push_str(&format!("{}:1: error[circular-dep]: {}\n", first, c.join(" -> ")));
        }
    }
    out
}

pub fn render_full_sarif(report: &FullReport) -> serde_json::Value {
    let mut results = Vec::new();
    let push_res = |results: &mut Vec<serde_json::Value>,
                    rule_id: &str,
                    level: &str,
                    file: &str,
                    line: usize,
                    msg: String| {
        results.push(json!({
            "ruleId": rule_id,
            "level": level,
            "message": { "text": msg },
            "locations": [{
                "physicalLocation": {
                    "artifactLocation": { "uri": file },
                    "region": { "startLine": line.max(1) }
                }
            }]
        }));
    };

    for u in &report.dead_code.unresolved_refs {
        push_res(&mut results, "gallow/unresolved-ref", "error", &u.file, u.line, format!("Unresolved reference '{}'", u.target));
    }
    for f in &report.dead_code.unused_files {
        push_res(&mut results, "gallow/unused-file", "warning", &f.file, 1, format!("Unused {:?} file", f.category));
    }
    for f in &report.dead_code.unused_assets {
        push_res(&mut results, "gallow/unused-asset", "warning", &f.file, 1, "Unused asset file".into());
    }
    for s in &report.dead_code.unused_symbols {
        push_res(&mut results, "gallow/unused-symbol", "warning", &s.file, s.line, format!("Unused {:?} '{}'", s.kind, s.name));
    }
    for f in &report.health.complex_functions {
        push_res(&mut results, "gallow/complexity", "warning", &f.file, f.line, format!("Complex function {}(): {}", f.name, f.reasons.join(", ")));
    }
    for v in &report.architecture.boundary_violations {
        push_res(&mut results, "gallow/boundary", "error", &v.from, v.line, format!("Boundary violation [{}]: {} -> {} ({})", v.rule, v.from, v.to, v.reason));
    }
    for c in &report.architecture.cycles {
        if let Some(first) = c.first() {
            push_res(&mut results, "gallow/circular-dep", "error", first, 1, format!("Circular dependency: {}", c.join(" -> ")));
        }
    }

    json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "gallow",
                    "version": env!("CARGO_PKG_VERSION")
                }
            },
            "results": results
        }]
    })
}

fn append_truncation(out: &mut String, total: usize, shown: usize) {
    if total > shown {
        out.push_str(&format!("    ... and {} more\n", total - shown));
    }
}

fn paint_bold(s: &str, color: bool) -> String {
    if color { s.bold().to_string() } else { s.to_string() }
}

fn paint_section(s: &str, color: bool) -> String {
    if color { s.bold().underline().to_string() } else { format!("== {s} ==") }
}

fn paint_cyan(s: &str, color: bool) -> String {
    if color { s.cyan().to_string() } else { s.to_string() }
}

fn paint_green(s: &str, color: bool) -> String {
    if color { s.green().bold().to_string() } else { s.to_string() }
}

fn paint_yellow(s: &str, color: bool) -> String {
    if color { s.yellow().to_string() } else { s.to_string() }
}

fn paint_red(s: &str, color: bool) -> String {
    if color { s.red().bold().to_string() } else { s.to_string() }
}

fn paint_grade(grade: &str, color: bool) -> String {
    if !color {
        return grade.to_string();
    }
    match grade {
        "A" | "B" => grade.green().bold().to_string(),
        "C" => grade.yellow().bold().to_string(),
        _ => grade.red().bold().to_string(),
    }
}
