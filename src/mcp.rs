use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde_json::{Value, json};

use crate::analysis::architecture::analyze_architecture;
use crate::analysis::audit::run_audit;
use crate::analysis::dead_code::{DeadCodeOptions, analyze_dead_code};
use crate::analysis::dupes::{DupesOptions, analyze_dupes};
use crate::analysis::health::{HealthOptions, analyze_health};
use crate::analysis::trace::trace_target;
use crate::config::{Config, DupeMode};
use crate::git::collect_churn;
use crate::graph::ProjectIndex;
use crate::run_full_analysis;

pub fn serve_mcp(default_root: &Path) -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                writeln!(out, "{err}")?;
                out.flush()?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(Value::Null);

        if id.is_none() {
            continue;
        }
        let id = id.unwrap();

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "gallow",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                match dispatch_tool(default_root, name, &args) {
                    Ok(payload) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": serde_json::to_string_pretty(&payload).unwrap_or_default()
                            }]
                        }
                    }),
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isError": true,
                            "content": [{
                                "type": "text",
                                "text": format!("gallow error: {e:#}")
                            }]
                        }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        writeln!(out, "{response}")?;
        out.flush()?;
    }

    Ok(())
}

fn resolve_root(default_root: &Path, args: &Value) -> PathBuf {
    args.get("path")
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
        .unwrap_or_else(|| default_root.to_path_buf())
}

fn dispatch_tool(default_root: &Path, name: &str, args: &Value) -> Result<Value> {
    let root = resolve_root(default_root, args);
    let config = Config::load(&root, None)?;
    let production = args
        .get("production")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    match name {
        "gallow_overview" => {
            let report = run_full_analysis(&root, &config, production)?;
            Ok(json!({
                "summary": report.summary,
                "health_score": report.health.score,
                "health_grade": report.health.grade,
                "dead_code_issues": report.dead_code.total_issues,
                "duplication_percent": report.dupes.duplication_percent,
                "clone_groups": report.dupes.total_groups,
                "cycles": report.architecture.cycles.len(),
                "boundary_violations": report.architecture.boundary_violations.len(),
            }))
        }
        "gallow_dead_code" => {
            let index = ProjectIndex::build(&root, &config, production)?;
            let check_assets = args.get("check_assets").and_then(|v| v.as_bool());
            let check_exports = args.get("check_exports").and_then(|v| v.as_bool());
            let report = analyze_dead_code(
                &index,
                &config,
                &DeadCodeOptions {
                    check_assets,
                    check_exports,
                    changed_files: None,
                },
            )?;
            Ok(serde_json::to_value(report)?)
        }
        "gallow_health" => {
            let index = ProjectIndex::build(&root, &config, production)?;
            let git = collect_churn(&index.files.root, config.health.churn_days);
            let top = args.get("top").and_then(|v| v.as_u64()).unwrap_or(15) as usize;
            let report = analyze_health(
                &index,
                &config,
                &git,
                &HealthOptions {
                    top,
                    ..Default::default()
                },
            );
            Ok(serde_json::to_value(report)?)
        }
        "gallow_dupes" => {
            let index = ProjectIndex::build(&root, &config, production)?;
            let mode = args.get("mode").and_then(|v| v.as_str()).and_then(|m| match m {
                "strict" => Some(DupeMode::Strict),
                "mild" => Some(DupeMode::Mild),
                "weak" => Some(DupeMode::Weak),
                "semantic" => Some(DupeMode::Semantic),
                _ => None,
            });
            let min_tokens = args
                .get("min_tokens")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            let trace_file = args
                .get("trace_file")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let report = analyze_dupes(
                &index,
                &config,
                &DupesOptions {
                    mode,
                    min_tokens,
                    trace_file,
                    ..Default::default()
                },
            )?;
            Ok(serde_json::to_value(report)?)
        }
        "gallow_architecture" => {
            let index = ProjectIndex::build(&root, &config, production)?;
            let scripts_only = args
                .get("scripts_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let report = analyze_architecture(&index, &config, scripts_only, None)?;
            Ok(serde_json::to_value(report)?)
        }
        "gallow_trace" => {
            let query = args
                .get("target")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("missing required argument 'target'"))?;
            let index = ProjectIndex::build(&root, &config, production)?;
            let report = trace_target(&index, query);
            Ok(serde_json::to_value(report)?)
        }
        "gallow_audit" => {
            let index = ProjectIndex::build(&root, &config, production)?;
            let git = collect_churn(&index.files.root, config.health.churn_days);
            let base = args.get("base").and_then(|v| v.as_str());
            let report = run_audit(&index, &config, &git, base)?;
            Ok(serde_json::to_value(report)?)
        }
        other => anyhow::bail!("unknown tool '{other}'"),
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "gallow_overview",
            "description": "Summarize a Godot/GDScript codebase: health score, dead code count, duplication %, cycles, and boundary violations.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to Godot project root (optional)." },
                    "production": { "type": "boolean", "description": "Exclude dev/test/tool directories." }
                }
            }
        },
        {
            "name": "gallow_dead_code",
            "description": "Find unused scripts, scenes, resources, assets, functions, vars, consts, signals, autoloads, class_names, and unresolved res:// or uid:// refs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "production": { "type": "boolean" },
                    "check_assets": { "type": "boolean" },
                    "check_exports": { "type": "boolean" }
                }
            }
        },
        {
            "name": "gallow_health",
            "description": "Compute cyclomatic/cognitive complexity, oversized scripts, git churn hotspots, and a 0-100 health score.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "top": { "type": "integer", "description": "Number of top hotspots to return." }
                }
            }
        },
        {
            "name": "gallow_dupes",
            "description": "Detect copy-pasted GDScript code blocks across the project using suffix-array clone detection.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "mode": { "type": "string", "enum": ["strict", "mild", "weak", "semantic"] },
                    "min_tokens": { "type": "integer" },
                    "trace_file": { "type": "string" }
                }
            }
        },
        {
            "name": "gallow_architecture",
            "description": "Detect circular dependencies, layer/boundary violations, and high fan-out coupling across scripts and scenes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "scripts_only": { "type": "boolean" }
                }
            }
        },
        {
            "name": "gallow_trace",
            "description": "Trace where a file, class_name, autoload, function, or signal is defined and referenced across .gd, .tscn, .tres, and project.godot, plus whether it is safe to remove.",
            "inputSchema": {
                "type": "object",
                "required": ["target"],
                "properties": {
                    "target": { "type": "string", "description": "File path (e.g. src/player/player.gd), class_name, autoload, or symbol name." },
                    "path": { "type": "string" }
                }
            }
        },
        {
            "name": "gallow_audit",
            "description": "Run a git-diff scoped PR audit against a base branch/ref, returning pass/warn/fail verdict for changed files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "base": { "type": "string", "description": "Git base ref (defaults to main/master/HEAD)." }
                }
            }
        }
    ])
}
