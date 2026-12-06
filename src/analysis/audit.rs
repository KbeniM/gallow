use anyhow::Result;
use rustc_hash::FxHashSet;
use serde::Serialize;

use crate::analysis::architecture::{ArchitectureReport, analyze_architecture};
use crate::analysis::dead_code::{DeadCodeOptions, DeadCodeReport, analyze_dead_code};
use crate::analysis::dupes::{DupesOptions, DupesReport, analyze_dupes};
use crate::analysis::health::{HealthOptions, HealthReport, analyze_health};
use crate::config::Config;
use crate::git::{GitInfo, changed_files_since, default_base_ref};
use crate::graph::ProjectIndex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AuditVerdict {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditReport {
    pub base_ref: String,
    pub changed_files: Vec<String>,
    pub verdict: AuditVerdict,
    pub reasons: Vec<String>,
    pub dead_code: DeadCodeReport,
    pub health: HealthReport,
    pub dupes: DupesReport,
    pub architecture: ArchitectureReport,
}

pub fn run_audit(
    index: &ProjectIndex,
    config: &Config,
    git: &GitInfo,
    base: Option<&str>,
) -> Result<AuditReport> {
    let base_ref = base
        .map(|s| s.to_string())
        .unwrap_or_else(|| default_base_ref(&index.files.root));

    let changed: FxHashSet<String> = changed_files_since(&index.files.root, &base_ref)
        .unwrap_or_default();

    let mut changed_list: Vec<String> = changed.iter().cloned().collect();
    changed_list.sort();

    let dead_code = analyze_dead_code(
        index,
        config,
        &DeadCodeOptions {
            changed_files: Some(changed.clone()),
            ..Default::default()
        },
    )?;

    let health = analyze_health(
        index,
        config,
        git,
        &HealthOptions {
            changed_files: Some(changed.clone()),
            top: 10,
            ..Default::default()
        },
    );

    let dupes = analyze_dupes(
        index,
        config,
        &DupesOptions {
            changed_files: Some(changed.clone()),
            ..Default::default()
        },
    )?;

    let architecture = analyze_architecture(index, config, false, Some(&changed))?;

    let mut fail_reasons = Vec::new();
    let mut warn_reasons = Vec::new();

    if !dead_code.unresolved_refs.is_empty() {
        fail_reasons.push(format!(
            "{} unresolved resource reference(s)",
            dead_code.unresolved_refs.len()
        ));
    }
    if !architecture.boundary_violations.is_empty() {
        fail_reasons.push(format!(
            "{} architecture boundary violation(s)",
            architecture.boundary_violations.len()
        ));
    }
    if !architecture.cycles.is_empty() {
        fail_reasons.push(format!(
            "{} circular dependency cycle(s) touching changed files",
            architecture.cycles.len()
        ));
    }
    if !dead_code.unused_files.is_empty() {
        warn_reasons.push(format!(
            "{} unused file(s)",
            dead_code.unused_files.len()
        ));
    }
    if !dead_code.unused_symbols.is_empty() {
        warn_reasons.push(format!(
            "{} unused symbol(s)",
            dead_code.unused_symbols.len()
        ));
    }
    if !health.complex_functions.is_empty() {
        warn_reasons.push(format!(
            "{} over-complex function(s)",
            health.complex_functions.len()
        ));
    }
    if !dupes.groups.is_empty() {
        warn_reasons.push(format!(
            "{} duplicated code clone group(s)",
            dupes.groups.len()
        ));
    }

    let verdict = if !fail_reasons.is_empty() {
        AuditVerdict::Fail
    } else if !warn_reasons.is_empty() {
        AuditVerdict::Warn
    } else {
        AuditVerdict::Pass
    };

    let mut reasons = fail_reasons;
    reasons.extend(warn_reasons);

    Ok(AuditReport {
        base_ref,
        changed_files: changed_list,
        verdict,
        reasons,
        dead_code,
        health,
        dupes,
        architecture,
    })
}
