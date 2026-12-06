pub mod analysis;
pub mod config;
pub mod git;
pub mod graph;
pub mod lexer;
pub mod mcp;
pub mod output;
pub mod parser;
pub mod project;
pub mod resource;

use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use serde::Serialize;

use crate::analysis::architecture::{ArchitectureReport, analyze_architecture};
use crate::analysis::dead_code::{DeadCodeOptions, DeadCodeReport, analyze_dead_code};
use crate::analysis::dupes::{DupesOptions, DupesReport, analyze_dupes};
use crate::analysis::health::{HealthOptions, HealthReport, analyze_health};
use crate::config::Config;
use crate::git::collect_churn;
use crate::graph::ProjectIndex;

#[derive(Debug, Clone, Serialize)]
pub struct ProjectSummary {
    pub project_name: Option<String>,
    pub root: String,
    pub scripts: usize,
    pub scenes: usize,
    pub resources: usize,
    pub assets: usize,
    pub entry_points: usize,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone, Serialize)]
pub struct FullReport {
    pub summary: ProjectSummary,
    pub dead_code: DeadCodeReport,
    pub health: HealthReport,
    pub dupes: DupesReport,
    pub architecture: ArchitectureReport,
}

pub fn run_full_analysis(
    root: &Path,
    config: &Config,
    production: bool,
) -> Result<FullReport> {
    let start = Instant::now();
    let index = ProjectIndex::build(root, config, production)?;
    let git = collect_churn(&index.files.root, config.health.churn_days);

    let dead_code = analyze_dead_code(&index, config, &DeadCodeOptions::default())?;
    let health = analyze_health(&index, config, &git, &HealthOptions::default());
    let dupes = analyze_dupes(&index, config, &DupesOptions::default())?;
    let architecture = analyze_architecture(&index, config, false, None)?;

    let summary = ProjectSummary {
        project_name: index.files.meta.name.clone(),
        root: index.files.root.display().to_string(),
        scripts: index.files.gd_files.len(),
        scenes: index.files.tscn_files.len(),
        resources: index.files.tres_files.len(),
        assets: index.files.asset_files.len(),
        entry_points: index.entry_points.len(),
        elapsed_ms: start.elapsed().as_millis(),
    };

    Ok(FullReport {
        summary,
        dead_code,
        health,
        dupes,
        architecture,
    })
}
