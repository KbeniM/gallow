use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub ignore: Vec<String>,
    pub entry_points: Vec<String>,
    pub dev_paths: Vec<String>,
    pub dead_code: DeadCodeConfig,
    pub health: HealthConfig,
    pub dupes: DupesConfig,
    pub architecture: ArchitectureConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DeadCodeConfig {
    pub check_assets: bool,
    pub check_exports: bool,
    pub ignore_symbols: Vec<String>,
    pub ignore_files: Vec<String>,
    pub ignore_assets: Vec<String>,
    pub asset_extensions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HealthConfig {
    pub max_cyclomatic: usize,
    pub max_cognitive: usize,
    pub max_function_lines: usize,
    pub max_file_lines: usize,
    pub max_nesting: usize,
    pub max_params: usize,
    pub churn_days: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DupesConfig {
    pub mode: DupeMode,
    pub min_tokens: usize,
    pub min_lines: usize,
    pub skip_local: bool,
    pub ignore: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum DupeMode {
    Strict,
    Mild,
    Weak,
    Semantic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchitectureConfig {
    pub check_cycles: bool,
    pub max_fan_out: usize,
    pub layers: Vec<LayerRule>,
    pub rules: Vec<BoundaryRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerRule {
    pub name: String,
    pub paths: Vec<String>,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoundaryRule {
    pub name: String,
    pub from: Vec<String>,
    pub deny: Vec<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            ignore: vec![
                ".godot/**".into(),
                ".git/**".into(),
                ".scratch/**".into(),
                "addons/**".into(),
                "exports/**".into(),
                "build/**".into(),
            ],
            entry_points: Vec::new(),
            dev_paths: vec!["tests/**".into(), "test/**".into(), "tools/**".into()],
            dead_code: DeadCodeConfig::default(),
            health: HealthConfig::default(),
            dupes: DupesConfig::default(),
            architecture: ArchitectureConfig::default(),
        }
    }
}

impl Default for DeadCodeConfig {
    fn default() -> Self {
        Self {
            check_assets: true,
            check_exports: false,
            ignore_symbols: Vec::new(),
            ignore_files: Vec::new(),
            ignore_assets: vec![
                "icon.*".into(),
                "docs/**".into(),
                "assets/references/**".into(),
                "meshes/source/**".into(),
            ],
            asset_extensions: vec![
                "png".into(),
                "jpg".into(),
                "jpeg".into(),
                "webp".into(),
                "svg".into(),
                "ogg".into(),
                "wav".into(),
                "mp3".into(),
                "glb".into(),
                "gltf".into(),
                "obj".into(),
                "fbx".into(),
                "ttf".into(),
                "otf".into(),
                "woff2".into(),
                "gdshader".into(),
                "gdshaderinc".into(),
            ],
        }
    }
}

impl Default for HealthConfig {
    fn default() -> Self {
        Self {
            max_cyclomatic: 15,
            max_cognitive: 15,
            max_function_lines: 80,
            max_file_lines: 500,
            max_nesting: 4,
            max_params: 6,
            churn_days: 90,
        }
    }
}

impl Default for DupesConfig {
    fn default() -> Self {
        Self {
            mode: DupeMode::Mild,
            min_tokens: 50,
            min_lines: 6,
            skip_local: false,
            ignore: Vec::new(),
        }
    }
}

impl Default for ArchitectureConfig {
    fn default() -> Self {
        Self {
            check_cycles: true,
            max_fan_out: 15,
            layers: Vec::new(),
            rules: Vec::new(),
        }
    }
}

impl Config {
    pub fn load(project_root: &Path, explicit_path: Option<&Path>) -> Result<Self> {
        let path = match explicit_path {
            Some(p) => Some(p.to_path_buf()),
            None => {
                let candidate = project_root.join("gallow.toml");
                if candidate.is_file() {
                    Some(candidate)
                } else {
                    let dot = project_root.join(".gallow.toml");
                    dot.is_file().then_some(dot)
                }
            }
        };

        match path {
            Some(p) => {
                let raw = std::fs::read_to_string(&p)
                    .with_context(|| format!("failed to read config {}", p.display()))?;
                let cfg: Config = toml::from_str(&raw)
                    .with_context(|| format!("failed to parse config {}", p.display()))?;
                Ok(cfg)
            }
            None => Ok(Self::default()),
        }
    }

    pub fn compile_globs(patterns: &[String]) -> Result<GlobSet> {
        let mut builder = GlobSetBuilder::new();
        for pattern in patterns {
            builder.add(
                Glob::new(pattern)
                    .with_context(|| format!("invalid glob pattern: {pattern}"))?,
            );
        }
        Ok(builder.build()?)
    }

    pub fn default_template(project_root: &Path) -> String {
        let mut extra_entries = String::new();
        if project_root.join("tests").is_dir() {
            extra_entries.push_str("#   \"tests/**/*.gd\",\n");
        }
        if project_root.join("tools").is_dir() {
            extra_entries.push_str("#   \"tools/**/*.gd\",\n");
        }
        format!(
            r#"# gallow configuration — codebase intelligence for Godot / GDScript

ignore = [
  ".godot/**",
  ".git/**",
  ".scratch/**",
  "addons/**",
  "exports/**",
  "build/**",
]

# Additional entry points beyond project.godot (main_scene, autoloads, themes, plugins)
entry_points = [
{extra_entries}]

# Directories excluded under --production
dev_paths = ["tests/**", "test/**", "tools/**"]

[dead_code]
check_assets = true
check_exports = false
ignore_symbols = []
ignore_files = []
ignore_assets = ["icon.*"]

[health]
max_cyclomatic = 15
max_cognitive = 15
max_function_lines = 80
max_file_lines = 500
max_nesting = 4
max_params = 6
churn_days = 90

[dupes]
mode = "mild" # strict | mild | weak | semantic
min_tokens = 50
min_lines = 6
skip_local = false
ignore = []

[architecture]
check_cycles = true
max_fan_out = 15

# Optional layered architecture rules:
# [[architecture.layers]]
# name = "ui"
# paths = ["src/ui/**"]
# allow = ["ui", "core", "shared"]
#
# [[architecture.rules]]
# name = "no-ui-in-core"
# from = ["src/core/**"]
# deny = ["src/ui/**"]
# reason = "Core domain logic must not depend on UI scenes or scripts."
"#
        )
    }

    pub fn config_path_in(project_root: &Path) -> PathBuf {
        project_root.join("gallow.toml")
    }
}
