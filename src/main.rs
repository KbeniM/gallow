use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};

use gallow::analysis::architecture::{analyze_architecture, to_dot};
use gallow::analysis::audit::{AuditVerdict, run_audit};
use gallow::analysis::dead_code::{DeadCodeOptions, analyze_dead_code};
use gallow::analysis::dupes::{DupesOptions, analyze_dupes};
use gallow::analysis::health::{HealthOptions, analyze_health};
use gallow::analysis::trace::trace_target;
use gallow::config::{Config, DupeMode};
use gallow::git::{changed_files_since, collect_churn};
use gallow::graph::ProjectIndex;
use gallow::mcp::serve_mcp;
use gallow::output::{
    OutputFormat, print_json, render_architecture_text, render_audit_text, render_dead_code_text,
    render_dupes_text, render_full_compact, render_full_sarif, render_full_text,
    render_health_text, render_trace_text,
};
use gallow::run_full_analysis;

#[derive(Parser)]
#[command(
    name = "gallow",
    version,
    about = "Codebase intelligence and static analysis for Godot / GDScript (inspired by fallow)"
)]
struct Cli {
    #[arg(value_name = "PATH", global = false)]
    path: Option<PathBuf>,

    #[arg(long, global = true, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,

    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[arg(long, global = true)]
    production: bool,

    #[arg(long, global = true)]
    no_color: bool,

    #[arg(long, global = true)]
    fail_on_issues: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Detect unused files, assets, symbols, autoloads, class_names, and unresolved references
    DeadCode(DeadCodeArgs),
    /// Analyze cyclomatic/cognitive complexity, oversized scripts, git churn hotspots, and health score
    Health(HealthArgs),
    /// Find copy-pasted GDScript code blocks using suffix-array clone detection
    Dupes(DupesArgs),
    /// Check circular dependencies, architectural layer boundaries, and coupling metrics
    #[command(alias = "arch", alias = "graph")]
    Architecture(ArchitectureArgs),
    /// Gate git-changed files against a base branch/ref (pass / warn / fail)
    Audit(AuditArgs),
    /// Trace definitions, entry-point reachability, and references for a file or symbol
    Trace(TraceArgs),
    /// Scaffold a gallow.toml configuration file in a Godot project
    Init(PathOnlyArgs),
    /// Run a stdio JSON-RPC MCP server for AI coding agents
    Mcp(PathOnlyArgs),
}

#[derive(Args)]
struct PathOnlyArgs {
    #[arg(default_value = ".")]
    path: PathBuf,
}

#[derive(Args)]
struct DeadCodeArgs {
    #[arg(default_value = ".")]
    path: PathBuf,
    #[arg(long)]
    include_exports: bool,
    #[arg(long)]
    no_assets: bool,
    #[arg(long)]
    changed_since: Option<String>,
    #[arg(long, default_value_t = 50)]
    limit: usize,
}

#[derive(Args)]
struct HealthArgs {
    #[arg(default_value = ".")]
    path: PathBuf,
    #[arg(long)]
    max_cyclomatic: Option<usize>,
    #[arg(long)]
    max_cognitive: Option<usize>,
    #[arg(long)]
    max_function_lines: Option<usize>,
    #[arg(long)]
    max_file_lines: Option<usize>,
    #[arg(long, default_value_t = 15)]
    top: usize,
    #[arg(long)]
    changed_since: Option<String>,
}

#[derive(Args)]
struct DupesArgs {
    #[arg(default_value = ".")]
    path: PathBuf,
    #[arg(long, value_enum)]
    mode: Option<DupeMode>,
    #[arg(long)]
    min_tokens: Option<usize>,
    #[arg(long)]
    min_lines: Option<usize>,
    #[arg(long)]
    skip_local: bool,
    #[arg(long)]
    trace: Option<String>,
    #[arg(long)]
    changed_since: Option<String>,
    #[arg(long, default_value_t = 25)]
    limit: usize,
}

#[derive(Args)]
struct ArchitectureArgs {
    #[arg(default_value = ".")]
    path: PathBuf,
    #[arg(long)]
    scripts_only: bool,
    #[arg(long)]
    dot: bool,
    #[arg(long)]
    changed_since: Option<String>,
    #[arg(long, default_value_t = 25)]
    limit: usize,
}

#[derive(Args)]
struct AuditArgs {
    #[arg(default_value = ".")]
    path: PathBuf,
    #[arg(long)]
    base: Option<String>,
    #[arg(long)]
    strict: bool,
}

#[derive(Args)]
struct TraceArgs {
    target: String,
    #[arg(default_value = ".")]
    path: PathBuf,
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();
    let use_color = !cli.no_color
        && std::env::var_os("NO_COLOR").is_none()
        && std::io::stdout().is_terminal();

    match cli.command {
        None => {
            let root = cli.path.unwrap_or_else(|| PathBuf::from("."));
            let config = Config::load(&root, cli.config.as_deref())?;
            let report = run_full_analysis(&root, &config, cli.production)?;

            match cli.format {
                OutputFormat::Text => print!("{}", render_full_text(&report, use_color)),
                OutputFormat::Json => print_json(&report),
                OutputFormat::Compact => print!("{}", render_full_compact(&report)),
                OutputFormat::Sarif => print_json(&render_full_sarif(&report)),
            }

            let has_issues = report.dead_code.total_issues > 0
                || report.architecture.total_issues > 0
                || !report.health.complex_functions.is_empty()
                || !report.dupes.groups.is_empty();
            if cli.fail_on_issues && has_issues {
                return Ok(ExitCode::from(1));
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Commands::DeadCode(args)) => {
            let config = Config::load(&args.path, cli.config.as_deref())?;
            let index = ProjectIndex::build(&args.path, &config, cli.production)?;
            let changed = args
                .changed_since
                .as_deref()
                .and_then(|r| changed_files_since(&index.files.root, r));
            let report = analyze_dead_code(
                &index,
                &config,
                &DeadCodeOptions {
                    check_exports: args.include_exports.then_some(true),
                    check_assets: args.no_assets.then_some(false),
                    changed_files: changed,
                },
            )?;
            match cli.format {
                OutputFormat::Json => print_json(&report),
                _ => print!("{}", render_dead_code_text(&report, use_color, args.limit)),
            }
            if cli.fail_on_issues && report.total_issues > 0 {
                return Ok(ExitCode::from(1));
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Commands::Health(args)) => {
            let config = Config::load(&args.path, cli.config.as_deref())?;
            let index = ProjectIndex::build(&args.path, &config, cli.production)?;
            let git = collect_churn(&index.files.root, config.health.churn_days);
            let changed = args
                .changed_since
                .as_deref()
                .and_then(|r| changed_files_since(&index.files.root, r));
            let report = analyze_health(
                &index,
                &config,
                &git,
                &HealthOptions {
                    max_cyclomatic: args.max_cyclomatic,
                    max_cognitive: args.max_cognitive,
                    max_function_lines: args.max_function_lines,
                    max_file_lines: args.max_file_lines,
                    top: args.top,
                    changed_files: changed,
                },
            );
            match cli.format {
                OutputFormat::Json => print_json(&report),
                _ => print!("{}", render_health_text(&report, use_color, args.top)),
            }
            if cli.fail_on_issues
                && (!report.complex_functions.is_empty() || !report.oversized_files.is_empty())
            {
                return Ok(ExitCode::from(1));
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Commands::Dupes(args)) => {
            let config = Config::load(&args.path, cli.config.as_deref())?;
            let index = ProjectIndex::build(&args.path, &config, cli.production)?;
            let changed = args
                .changed_since
                .as_deref()
                .and_then(|r| changed_files_since(&index.files.root, r));
            let report = analyze_dupes(
                &index,
                &config,
                &DupesOptions {
                    mode: args.mode,
                    min_tokens: args.min_tokens,
                    min_lines: args.min_lines,
                    skip_local: args.skip_local.then_some(true),
                    trace_file: args.trace,
                    changed_files: changed,
                },
            )?;
            match cli.format {
                OutputFormat::Json => print_json(&report),
                _ => print!("{}", render_dupes_text(&report, use_color, args.limit)),
            }
            if cli.fail_on_issues && !report.groups.is_empty() {
                return Ok(ExitCode::from(1));
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Commands::Architecture(args)) => {
            let config = Config::load(&args.path, cli.config.as_deref())?;
            let index = ProjectIndex::build(&args.path, &config, cli.production)?;
            if args.dot {
                print!("{}", to_dot(&index, args.scripts_only));
                return Ok(ExitCode::SUCCESS);
            }
            let changed = args
                .changed_since
                .as_deref()
                .and_then(|r| changed_files_since(&index.files.root, r));
            let report =
                analyze_architecture(&index, &config, args.scripts_only, changed.as_ref())?;
            match cli.format {
                OutputFormat::Json => print_json(&report),
                _ => print!("{}", render_architecture_text(&report, use_color, args.limit)),
            }
            if cli.fail_on_issues && report.total_issues > 0 {
                return Ok(ExitCode::from(1));
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Commands::Audit(args)) => {
            let config = Config::load(&args.path, cli.config.as_deref())?;
            let index = ProjectIndex::build(&args.path, &config, cli.production)?;
            let git = collect_churn(&index.files.root, config.health.churn_days);
            let report = run_audit(&index, &config, &git, args.base.as_deref())?;
            match cli.format {
                OutputFormat::Json => print_json(&report),
                _ => print!("{}", render_audit_text(&report, use_color)),
            }
            let failed = match report.verdict {
                AuditVerdict::Fail => true,
                AuditVerdict::Warn => args.strict,
                AuditVerdict::Pass => false,
            };
            Ok(if failed {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            })
        }
        Some(Commands::Trace(args)) => {
            let config = Config::load(&args.path, cli.config.as_deref())?;
            let index = ProjectIndex::build(&args.path, &config, cli.production)?;
            let report = trace_target(&index, &args.target);
            match cli.format {
                OutputFormat::Json => print_json(&report),
                _ => print!("{}", render_trace_text(&report, use_color)),
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(Commands::Init(args)) => {
            let dest = Config::config_path_in(&args.path);
            if dest.exists() {
                anyhow::bail!("{} already exists", dest.display());
            }
            let template = Config::default_template(&args.path);
            std::fs::write(&dest, template)?;
            println!("Created {}", dest.display());
            Ok(ExitCode::SUCCESS)
        }
        Some(Commands::Mcp(args)) => {
            serve_mcp(&args.path)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}
