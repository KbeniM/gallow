# gallow

Fast, zero-config codebase intelligence and static analysis for **Godot 4 / GDScript** — inspired by [fallow](https://github.com/fallow-rs/fallow) for TypeScript.

Written in Rust. Parses `project.godot`, `.gd`, `.tscn`, `.tres`, `.uid`, `.import`, and `.gdshader` files in parallel into one unified project graph.

## Features

- **Dead code (`gallow dead-code`)** — unused scripts, scenes, resources, assets, functions, vars, consts, signals, enums, inner classes, `class_name`s, autoloads, and unresolved `res://` / `uid://` references. Respects Godot lifecycle virtuals, `.tscn` `[connection]` handlers, inheritance overrides, `.import` external material references, and dynamic path prefix patterns.
- **Health & complexity (`gallow health`)** — cyclomatic & Sonar-style cognitive complexity, nesting depth, function/file length, git-churn hotspots, and a 0–100 health score (A–F grade).
- **Duplication (`gallow dupes`)** — O(n log n) suffix-array + LCP clone detection with `strict`, `mild`, `weak`, and `semantic` (renamed-variable) modes, `--skip-local`, and `--trace`.
- **Architecture (`gallow architecture`)** — circular dependency detection (Tarjan SCC), configurable layer & path boundary rules in `gallow.toml`, coupling metrics (fan-in / fan-out / instability), and Graphviz `--dot` export.
- **Diff audit (`gallow audit --base main`)** — PR gating scoped to changed files (`pass`, `warn`, or `fail` verdict).
- **Reference tracing (`gallow trace <target>`)** — inspect definitions, entry-point reachability, incoming/outgoing edges, symbol references, and removal safety.
- **Agent-native MCP server (`gallow mcp`)** — stdio JSON-RPC 2.0 MCP server exposing structured tools (`gallow_overview`, `gallow_dead_code`, `gallow_health`, `gallow_dupes`, `gallow_architecture`, `gallow_trace`, `gallow_audit`) for AI coding assistants.
- **Output formats** — `--format text|json|compact|sarif`.

## Quick Start

```bash
cargo install --path

# Full analysis on a Godot project
gallow /path/to/godot-project

# Focused subcommands
gallow dead-code /path/to/godot-project --production
gallow health /path/to/godot-project --top 15
gallow dupes /path/to/godot-project --mode semantic
gallow architecture /path/to/godot-project --scripts-only
gallow audit /path/to/godot-project --base main
gallow trace Player /path/to/godot-project

# Generate optional gallow.toml
gallow init /path/to/godot-project

# Start MCP server
gallow mcp /path/to/godot-project
```
