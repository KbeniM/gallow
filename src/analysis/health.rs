use rustc_hash::FxHashSet;
use serde::Serialize;

use crate::config::Config;
use crate::git::GitInfo;
use crate::graph::ProjectIndex;

#[derive(Debug, Clone, Serialize)]
pub struct FunctionFinding {
    pub file: String,
    pub name: String,
    pub owner_class: Option<String>,
    pub line: usize,
    pub end_line: usize,
    pub lines: usize,
    pub params: usize,
    pub cyclomatic: usize,
    pub cognitive: usize,
    pub max_nesting: usize,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileHealth {
    pub file: String,
    pub lines: usize,
    pub code_lines: usize,
    pub functions: usize,
    pub max_cyclomatic: usize,
    pub max_cognitive: usize,
    pub total_cognitive: usize,
    pub fan_in: usize,
    pub fan_out: usize,
    pub churn_commits: usize,
    pub churn_lines: usize,
    pub hotspot_score: f64,
    pub oversized: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct HealthReport {
    pub score: u32,
    pub grade: String,
    pub total_scripts: usize,
    pub total_code_lines: usize,
    pub total_functions: usize,
    pub avg_cyclomatic: f64,
    pub avg_cognitive: f64,
    pub complex_functions: Vec<FunctionFinding>,
    pub oversized_files: Vec<FileHealth>,
    pub hotspots: Vec<FileHealth>,
}

#[derive(Debug, Clone, Default)]
pub struct HealthOptions {
    pub max_cyclomatic: Option<usize>,
    pub max_cognitive: Option<usize>,
    pub max_function_lines: Option<usize>,
    pub max_file_lines: Option<usize>,
    pub top: usize,
    pub changed_files: Option<FxHashSet<String>>,
}

pub fn analyze_health(
    index: &ProjectIndex,
    config: &Config,
    git: &GitInfo,
    opts: &HealthOptions,
) -> HealthReport {
    let max_cyc = opts.max_cyclomatic.unwrap_or(config.health.max_cyclomatic);
    let max_cog = opts.max_cognitive.unwrap_or(config.health.max_cognitive);
    let max_fn_lines = opts
        .max_function_lines
        .unwrap_or(config.health.max_function_lines);
    let max_file_lines = opts
        .max_file_lines
        .unwrap_or(config.health.max_file_lines);
    let max_nesting = config.health.max_nesting;
    let max_params = config.health.max_params;
    let top = if opts.top == 0 { 15 } else { opts.top };

    let mut complex_functions = Vec::new();
    let mut file_metrics = Vec::new();
    let mut total_code_lines = 0usize;
    let mut total_functions = 0usize;
    let mut sum_cyc = 0usize;
    let mut sum_cog = 0usize;

    for gd in &index.files.gd_files {
        if let Some(ref changed) = opts.changed_files
            && !changed.contains(gd)
        {
            continue;
        }
        let Some(script) = index.scripts.get(gd) else {
            continue;
        };

        total_code_lines += script.code_lines;
        let mut f_max_cyc = 0usize;
        let mut f_max_cog = 0usize;
        let mut f_total_cog = 0usize;

        for func in &script.functions {
            total_functions += 1;
            sum_cyc += func.cyclomatic;
            sum_cog += func.cognitive;
            f_max_cyc = f_max_cyc.max(func.cyclomatic);
            f_max_cog = f_max_cog.max(func.cognitive);
            f_total_cog += func.cognitive;

            let mut reasons = Vec::new();
            if func.cyclomatic > max_cyc {
                reasons.push(format!("cyclomatic {} > {max_cyc}", func.cyclomatic));
            }
            if func.cognitive > max_cog {
                reasons.push(format!("cognitive {} > {max_cog}", func.cognitive));
            }
            if func.lines > max_fn_lines {
                reasons.push(format!("lines {} > {max_fn_lines}", func.lines));
            }
            if func.max_nesting > max_nesting {
                reasons.push(format!("nesting {} > {max_nesting}", func.max_nesting));
            }
            if func.params > max_params {
                reasons.push(format!("params {} > {max_params}", func.params));
            }

            if !reasons.is_empty() {
                complex_functions.push(FunctionFinding {
                    file: gd.clone(),
                    name: func.name.clone(),
                    owner_class: func.owner_class.clone(),
                    line: func.line,
                    end_line: func.end_line,
                    lines: func.lines,
                    params: func.params,
                    cyclomatic: func.cyclomatic,
                    cognitive: func.cognitive,
                    max_nesting: func.max_nesting,
                    reasons,
                });
            }
        }

        let fan_out = index
            .edges
            .get(gd)
            .map(|es| {
                es.iter()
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
                    .map(|(from, _, _)| from.as_str())
                    .collect::<FxHashSet<_>>()
                    .len()
            })
            .unwrap_or(0);

        let churn_commits = *git.churn_by_file.get(gd).unwrap_or(&0);
        let churn_lines = *git.lines_changed_by_file.get(gd).unwrap_or(&0);
        let complexity_weight =
            (f_max_cog as f64) * 1.4 + (f_total_cog as f64) * 0.25 + (script.code_lines as f64) * 0.04;
        let churn_mult = if git.is_repo {
            1.0 + (churn_commits as f64).ln_1p() * 1.25
        } else {
            1.0
        };
        let hotspot_score = (complexity_weight * churn_mult * 10.0).round() / 10.0;

        file_metrics.push(FileHealth {
            file: gd.clone(),
            lines: script.line_count,
            code_lines: script.code_lines,
            functions: script.functions.len(),
            max_cyclomatic: f_max_cyc,
            max_cognitive: f_max_cog,
            total_cognitive: f_total_cog,
            fan_in,
            fan_out,
            churn_commits,
            churn_lines,
            hotspot_score,
            oversized: script.line_count > max_file_lines && !script.functions.is_empty(),
        });
    }

    complex_functions.sort_by(|a, b| {
        b.cognitive
            .cmp(&a.cognitive)
            .then(b.cyclomatic.cmp(&a.cyclomatic))
            .then(b.lines.cmp(&a.lines))
    });

    let mut oversized_files: Vec<FileHealth> = file_metrics
        .iter()
        .filter(|f| f.oversized)
        .cloned()
        .collect();
    oversized_files.sort_by(|a, b| b.lines.cmp(&a.lines));

    let mut hotspots = file_metrics.clone();
    hotspots.sort_by(|a, b| {
        b.hotspot_score
            .partial_cmp(&a.hotspot_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hotspots.truncate(top);

    let total_scripts = file_metrics.len();
    let avg_cyclomatic = if total_functions > 0 {
        ((sum_cyc as f64 / total_functions as f64) * 100.0).round() / 100.0
    } else {
        0.0
    };
    let avg_cognitive = if total_functions > 0 {
        ((sum_cog as f64 / total_functions as f64) * 100.0).round() / 100.0
    } else {
        0.0
    };

    let score = compute_health_score(
        total_scripts,
        total_functions,
        complex_functions.len(),
        oversized_files.len(),
        avg_cognitive,
    );
    let grade = match score {
        90..=100 => "A",
        80..=89 => "B",
        70..=79 => "C",
        60..=69 => "D",
        _ => "F",
    }
    .to_string();

    HealthReport {
        score,
        grade,
        total_scripts,
        total_code_lines,
        total_functions,
        avg_cyclomatic,
        avg_cognitive,
        complex_functions,
        oversized_files,
        hotspots,
    }
}

fn compute_health_score(
    total_scripts: usize,
    total_functions: usize,
    complex_fn_count: usize,
    oversized_file_count: usize,
    avg_cognitive: f64,
) -> u32 {
    if total_scripts == 0 {
        return 100;
    }
    let fn_denom = total_functions.max(1) as f64;
    let complex_ratio = complex_fn_count as f64 / fn_denom;
    let oversized_ratio = oversized_file_count as f64 / total_scripts as f64;

    let penalty_complex = (complex_ratio * 160.0).min(45.0);
    let penalty_oversized = (oversized_ratio * 80.0).min(25.0);
    let penalty_avg_cog = ((avg_cognitive - 3.0).max(0.0) * 3.0).min(30.0);

    let raw = (100.0 - penalty_complex - penalty_oversized - penalty_avg_cog).clamp(0.0, 100.0);
    raw.round() as u32
}
