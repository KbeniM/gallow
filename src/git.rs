use std::path::Path;
use std::process::Command;

use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Debug, Default, Clone)]
pub struct GitInfo {
    pub is_repo: bool,
    pub churn_by_file: FxHashMap<String, usize>,
    pub lines_changed_by_file: FxHashMap<String, usize>,
}

pub fn collect_churn(root: &Path, days: u32) -> GitInfo {
    let mut info = GitInfo::default();
    let since = format!("--since={days} days ago");
    let output = Command::new("git")
        .current_dir(root)
        .args(["log", &since, "--numstat", "--format=format:COMMIT"])
        .output();

    let Ok(output) = output else {
        return info;
    };
    if !output.status.success() {
        return info;
    }
    info.is_repo = true;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut seen_in_commit: FxHashSet<String> = FxHashSet::default();

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed == "COMMIT" {
            seen_in_commit.clear();
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split('\t');
        let Some(added_s) = parts.next() else {
            continue;
        };
        let Some(removed_s) = parts.next() else {
            continue;
        };
        let Some(raw_path) = parts.next() else {
            continue;
        };
        let path = normalize_git_rename(raw_path);
        let added = added_s.parse::<usize>().unwrap_or(0);
        let removed = removed_s.parse::<usize>().unwrap_or(0);
        *info.lines_changed_by_file.entry(path.clone()).or_insert(0) += added + removed;
        if seen_in_commit.insert(path.clone()) {
            *info.churn_by_file.entry(path).or_insert(0) += 1;
        }
    }

    info
}

pub fn changed_files_since(root: &Path, base_ref: &str) -> Option<FxHashSet<String>> {
    let mut files = FxHashSet::default();

    let diff_spec = format!("{base_ref}...HEAD");
    let committed = Command::new("git")
        .current_dir(root)
        .args(["diff", "--name-only", "--diff-filter=ACMR", &diff_spec])
        .output()
        .ok();

    let mut any_ok = false;
    if let Some(out) = committed {
        if out.status.success() {
            any_ok = true;
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let p = line.trim().replace('\\', "/");
                if !p.is_empty() {
                    files.insert(p);
                }
            }
        } else {
            let fallback = Command::new("git")
                .current_dir(root)
                .args(["diff", "--name-only", "--diff-filter=ACMR", base_ref])
                .output()
                .ok();
            if let Some(fb) = fallback
                && fb.status.success()
            {
                any_ok = true;
                for line in String::from_utf8_lossy(&fb.stdout).lines() {
                    let p = line.trim().replace('\\', "/");
                    if !p.is_empty() {
                        files.insert(p);
                    }
                }
            }
        }
    }

    if let Ok(working) = Command::new("git")
        .current_dir(root)
        .args(["status", "--porcelain"])
        .output()
        && working.status.success()
    {
        any_ok = true;
        for line in String::from_utf8_lossy(&working.stdout).lines() {
            if line.len() < 4 {
                continue;
            }
            let status = &line[..2];
            if status.contains('D') {
                continue;
            }
            let mut path = line[3..].trim();
            if let Some((_, rhs)) = path.split_once(" -> ") {
                path = rhs;
            }
            let p = path.trim_matches('"').replace('\\', "/");
            if !p.is_empty() {
                files.insert(p);
            }
        }
    }

    any_ok.then_some(files)
}

pub fn default_base_ref(root: &Path) -> String {
    for candidate in ["main", "master", "HEAD"] {
        if let Ok(out) = Command::new("git")
            .current_dir(root)
            .args(["rev-parse", "--verify", "--quiet", candidate])
            .output()
            && out.status.success()
        {
            return candidate.to_string();
        }
    }
    "HEAD".to_string()
}

fn normalize_git_rename(raw: &str) -> String {
    let s = raw.replace('\\', "/");
    if let Some(open) = s.find('{')
        && let Some(arrow) = s[open..].find(" => ")
        && let Some(close) = s[open + arrow..].find('}')
    {
        let prefix = &s[..open];
        let new_mid = &s[open + arrow + 4..open + arrow + close];
        let suffix = &s[open + arrow + close + 1..];
        return format!("{prefix}{new_mid}{suffix}").replace("//", "/");
    }
    if let Some((_, rhs)) = s.split_once(" => ") {
        return rhs.to_string();
    }
    s
}
