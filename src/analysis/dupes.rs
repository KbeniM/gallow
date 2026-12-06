use std::path::Path;

use anyhow::Result;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;

use crate::config::{Config, DupeMode};
use crate::graph::ProjectIndex;
use crate::lexer::{Keyword, TokenKind};

#[derive(Debug, Clone, Serialize)]
pub struct CloneInstance {
    pub file: String,
    pub start_line: usize,
    pub end_line: usize,
    pub lines: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct CloneGroup {
    pub token_count: usize,
    pub line_count: usize,
    pub instances: Vec<CloneInstance>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DupesReport {
    pub mode: DupeMode,
    pub total_groups: usize,
    pub total_clones: usize,
    pub duplicated_lines: usize,
    pub total_lines: usize,
    pub duplication_percent: f64,
    pub groups: Vec<CloneGroup>,
}

#[derive(Debug, Clone, Default)]
pub struct DupesOptions {
    pub mode: Option<DupeMode>,
    pub min_tokens: Option<usize>,
    pub min_lines: Option<usize>,
    pub skip_local: Option<bool>,
    pub trace_file: Option<String>,
    pub changed_files: Option<FxHashSet<String>>,
}

#[derive(Clone, Copy)]
struct TokenMeta {
    file_idx: u32,
    line: u32,
}

pub fn analyze_dupes(
    index: &ProjectIndex,
    config: &Config,
    opts: &DupesOptions,
) -> Result<DupesReport> {
    let mode = opts.mode.unwrap_or(config.dupes.mode);
    let min_tokens = opts.min_tokens.unwrap_or(config.dupes.min_tokens).max(10);
    let min_lines = opts.min_lines.unwrap_or(config.dupes.min_lines).max(2);
    let skip_local = opts.skip_local.unwrap_or(config.dupes.skip_local);
    let ignore_set = Config::compile_globs(&config.dupes.ignore)?;

    let mut file_names: Vec<String> = Vec::new();
    let mut seq: Vec<u32> = Vec::new();
    let mut meta: Vec<TokenMeta> = Vec::new();
    let mut interner: FxHashMap<String, u32> = FxHashMap::default();
    let mut next_tok_id: u32 = 1;
    let mut total_lines = 0usize;

    let mut sentinel_id: u32 = u32::MAX;

    for gd in &index.files.gd_files {
        if ignore_set.is_match(gd) {
            continue;
        }
        let Some(script) = index.scripts.get(gd) else {
            continue;
        };
        let fidx = file_names.len() as u32;
        file_names.push(gd.clone());
        total_lines += script.code_lines;

        for tok in &script.tokens {
            let Some(key) = normalize_token(&tok.kind, mode) else {
                continue;
            };
            let id = *interner.entry(key).or_insert_with(|| {
                let id = next_tok_id;
                next_tok_id += 1;
                id
            });
            seq.push(id);
            meta.push(TokenMeta {
                file_idx: fidx,
                line: tok.line as u32,
            });
        }

        seq.push(sentinel_id);
        sentinel_id -= 1;
        meta.push(TokenMeta {
            file_idx: u32::MAX,
            line: 0,
        });
    }

    if seq.len() < min_tokens * 2 {
        return Ok(DupesReport {
            mode,
            total_groups: 0,
            total_clones: 0,
            duplicated_lines: 0,
            total_lines,
            duplication_percent: 0.0,
            groups: Vec::new(),
        });
    }

    let sa = build_suffix_array(&seq);
    let lcp = build_lcp(&seq, &sa);

    let mut raw_groups: Vec<(usize, Vec<usize>)> = Vec::new();
    let n = sa.len();
    let mut i = 1;
    while i < n {
        if lcp[i] < min_tokens {
            i += 1;
            continue;
        }
        let mut min_l = lcp[i];
        let mut j = i;
        while j + 1 < n && lcp[j + 1] >= min_tokens {
            j += 1;
            min_l = min_l.min(lcp[j]);
        }

        let raw_positions: Vec<usize> = (i - 1..=j).map(|k| sa[k]).collect();
        let best_len = find_longest_common_in_run(&seq, &raw_positions, min_l);

        let mut positions: Vec<usize> = raw_positions
            .iter()
            .copied()
            .filter(|&p| {
                let end = p + best_len - 1;
                if end >= meta.len() {
                    return false;
                }
                let m0 = meta[p];
                let m1 = meta[end];
                if m0.file_idx == u32::MAX || m0.file_idx != m1.file_idx {
                    return false;
                }
                if p > 0
                    && meta[p - 1].file_idx == m0.file_idx
                    && raw_positions.iter().any(|&other| {
                        other != p
                            && other > 0
                            && meta[other - 1].file_idx == meta[other].file_idx
                            && seq[other - 1] == seq[p - 1]
                    })
                {
                    return false;
                }
                true
            })
            .collect();

        if positions.len() >= 2 && best_len >= min_tokens {
            positions.sort_unstable();
            let mut non_overlapping: Vec<usize> = Vec::new();
            for p in positions {
                if let Some(&prev) = non_overlapping.last() {
                    if meta[prev].file_idx == meta[p].file_idx && p < prev + best_len {
                        continue;
                    }
                }
                non_overlapping.push(p);
            }
            if non_overlapping.len() >= 2 {
                raw_groups.push((best_len, non_overlapping));
            }
        }

        i = j + 1;
    }

    raw_groups.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.len().cmp(&a.1.len())));

    let mut accepted: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut covered_spans: Vec<(u32, usize, usize)> = Vec::new();

    for (len, positions) in raw_groups {
        let mut kept_positions = Vec::new();
        for p in positions {
            let fidx = meta[p].file_idx;
            let start = p;
            let end = p + len;
            let subsumed = covered_spans.iter().any(|&(cf, cs, ce)| {
                cf == fidx && start >= cs && end <= ce
            });
            if !subsumed {
                kept_positions.push(p);
            }
        }
        if kept_positions.len() < 2 {
            continue;
        }
        for &p in &kept_positions {
            covered_spans.push((meta[p].file_idx, p, p + len));
        }
        accepted.push((len, kept_positions));
    }

    let mut groups = Vec::new();
    let mut dup_line_set: FxHashSet<(usize, usize)> = FxHashSet::default();

    for (tok_len, positions) in accepted {
        let mut instances: Vec<CloneInstance> = positions
            .into_iter()
            .filter_map(|p| {
                let m0 = meta[p];
                let m1 = meta[p + tok_len - 1];
                let start_line = m0.line as usize;
                let end_line = m1.line as usize;
                let lines = end_line.saturating_sub(start_line) + 1;
                if lines < min_lines {
                    return None;
                }
                Some(CloneInstance {
                    file: file_names[m0.file_idx as usize].clone(),
                    start_line,
                    end_line,
                    lines,
                })
            })
            .collect();

        instances.sort_by(|a, b| a.file.cmp(&b.file).then(a.start_line.cmp(&b.start_line)));
        instances.dedup_by(|a, b| a.file == b.file && a.start_line == b.start_line);

        if instances.len() < 2 {
            continue;
        }

        if skip_local {
            let dirs: FxHashSet<String> = instances
                .iter()
                .map(|inst| {
                    Path::new(&inst.file)
                        .parent()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default()
                })
                .collect();
            if dirs.len() < 2 {
                continue;
            }
        }

        if let Some(ref trace) = opts.trace_file {
            let needle = trace.trim_start_matches("res://");
            if !instances.iter().any(|inst| inst.file == needle || inst.file.ends_with(needle)) {
                continue;
            }
        }

        if let Some(ref changed) = opts.changed_files
            && !instances.iter().any(|inst| changed.contains(&inst.file))
        {
            continue;
        }

        let avg_lines = instances.iter().map(|i| i.lines).min().unwrap_or(0);
        for inst in &instances {
            if let Some(fidx) = file_names.iter().position(|f| f == &inst.file) {
                for l in inst.start_line..=inst.end_line {
                    dup_line_set.insert((fidx, l));
                }
            }
        }

        groups.push(CloneGroup {
            token_count: tok_len,
            line_count: avg_lines,
            instances,
        });
    }

    groups.sort_by(|a, b| {
        (b.line_count * b.instances.len())
            .cmp(&(a.line_count * a.instances.len()))
            .then(b.token_count.cmp(&a.token_count))
    });

    let total_clones: usize = groups.iter().map(|g| g.instances.len()).sum();
    let duplicated_lines = dup_line_set.len();
    let duplication_percent = if total_lines > 0 {
        ((duplicated_lines as f64 / total_lines as f64) * 10000.0).round() / 100.0
    } else {
        0.0
    };

    Ok(DupesReport {
        mode,
        total_groups: groups.len(),
        total_clones,
        duplicated_lines,
        total_lines,
        duplication_percent,
        groups,
    })
}

fn find_longest_common_in_run(seq: &[u32], positions: &[usize], min_lcp: usize) -> usize {
    if positions.len() < 2 {
        return 0;
    }
    let mut len = min_lcp;
    let first = positions[0];
    while first + len < seq.len() {
        let ch = seq[first + len];
        if ch > u32::MAX - 1_000_000 {
            break;
        }
        if positions[1..]
            .iter()
            .all(|&p| p + len < seq.len() && seq[p + len] == ch)
        {
            len += 1;
        } else {
            break;
        }
    }
    len
}

fn normalize_token(kind: &TokenKind, mode: DupeMode) -> Option<String> {
    match kind {
        TokenKind::Eof => None,
        TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent => match mode {
            DupeMode::Strict => Some(format!("{kind:?}")),
            DupeMode::Mild | DupeMode::Weak | DupeMode::Semantic => None,
        },
        TokenKind::Ident(s) => match mode {
            DupeMode::Strict | DupeMode::Mild | DupeMode::Weak => Some(format!("I:{s}")),
            DupeMode::Semantic => Some("I:$ID".into()),
        },
        TokenKind::StringLit(s) => match mode {
            DupeMode::Strict | DupeMode::Mild => Some(format!("S:{s}")),
            DupeMode::Weak | DupeMode::Semantic => Some("S:$STR".into()),
        },
        TokenKind::StringName(s) => match mode {
            DupeMode::Strict | DupeMode::Mild => Some(format!("SN:{s}")),
            DupeMode::Weak | DupeMode::Semantic => Some("SN:$STR".into()),
        },
        TokenKind::NodePath(s) => match mode {
            DupeMode::Strict | DupeMode::Mild => Some(format!("NP:{s}")),
            DupeMode::Weak | DupeMode::Semantic => Some("NP:$NP".into()),
        },
        TokenKind::IntLit(s) => match mode {
            DupeMode::Strict | DupeMode::Mild => Some(format!("N:{s}")),
            DupeMode::Weak | DupeMode::Semantic => Some("N:$NUM".into()),
        },
        TokenKind::FloatLit(s) => match mode {
            DupeMode::Strict | DupeMode::Mild => Some(format!("F:{s}")),
            DupeMode::Weak | DupeMode::Semantic => Some("F:$NUM".into()),
        },
        TokenKind::Annotation(a) => Some(format!("@{a}")),
        TokenKind::Keyword(kw) => Some(format!("K:{}", kw_code(*kw))),
        TokenKind::AugAssign(op) => Some(format!("A:{op}")),
        other => Some(format!("P:{other:?}")),
    }
}

fn kw_code(kw: Keyword) -> u8 {
    kw as u8
}

fn build_suffix_array(s: &[u32]) -> Vec<usize> {
    let n = s.len();
    if n == 0 {
        return Vec::new();
    }
    let mut sa: Vec<usize> = (0..n).collect();
    let mut rank: Vec<i64> = s.iter().map(|&x| x as i64).collect();
    let mut tmp: Vec<i64> = vec![0; n];

    sa.sort_unstable_by_key(|&i| rank[i]);
    tmp[sa[0]] = 0;
    for i in 1..n {
        tmp[sa[i]] = tmp[sa[i - 1]] + if rank[sa[i]] != rank[sa[i - 1]] { 1 } else { 0 };
    }
    std::mem::swap(&mut rank, &mut tmp);

    let mut k = 1usize;
    while k < n {
        sa.sort_unstable_by(|&a, &b| {
            let ra = rank[a];
            let rb = rank[b];
            if ra != rb {
                return ra.cmp(&rb);
            }
            let ra2 = if a + k < n { rank[a + k] } else { -1 };
            let rb2 = if b + k < n { rank[b + k] } else { -1 };
            ra2.cmp(&rb2)
        });

        tmp[sa[0]] = 0;
        let mut classes = 0i64;
        for i in 1..n {
            let a = sa[i - 1];
            let b = sa[i];
            let same_first = rank[a] == rank[b];
            let ra2 = if a + k < n { rank[a + k] } else { -1 };
            let rb2 = if b + k < n { rank[b + k] } else { -1 };
            if !same_first || ra2 != rb2 {
                classes += 1;
            }
            tmp[b] = classes;
        }
        std::mem::swap(&mut rank, &mut tmp);
        if classes as usize + 1 == n {
            break;
        }
        k <<= 1;
    }

    sa
}

fn build_lcp(s: &[u32], sa: &[usize]) -> Vec<usize> {
    let n = s.len();
    if n == 0 {
        return Vec::new();
    }
    let mut inv = vec![0usize; n];
    for (i, &pos) in sa.iter().enumerate() {
        inv[pos] = i;
    }
    let mut lcp = vec![0usize; n];
    let mut h = 0usize;
    for i in 0..n {
        let r = inv[i];
        if r == 0 {
            h = 0;
            continue;
        }
        let j = sa[r - 1];
        while i + h < n && j + h < n && s[i + h] == s[j + h] {
            h += 1;
        }
        lcp[r] = h;
        h = h.saturating_sub(1);
    }
    lcp
}
