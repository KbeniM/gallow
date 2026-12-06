use std::fs;
use std::path::Path;

use gallow::analysis::architecture::analyze_architecture;
use gallow::analysis::dead_code::{DeadCodeOptions, analyze_dead_code};
use gallow::analysis::dupes::{DupesOptions, analyze_dupes};
use gallow::analysis::health::{HealthOptions, analyze_health};
use gallow::analysis::trace::trace_target;
use gallow::config::{BoundaryRule, Config, DupeMode, LayerRule};
use gallow::git::GitInfo;
use gallow::graph::ProjectIndex;
use tempfile::tempdir;

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(p, body).unwrap();
}

#[test]
fn detects_dead_files_symbols_autoloads_and_unresolved_refs() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    write(
        root,
        "project.godot",
        r#"
config_version=5

[application]
config/name="Sample"
run/main_scene="res://src/main.tscn"

[autoload]
GameState="*res://src/state.gd"
DeadSingleton="*res://src/dead_singleton.gd"
"#,
    );

    write(
        root,
        "src/main.tscn",
        r#"
[gd_scene format=3 uid="uid://mainscene"]
[ext_resource type="Script" path="res://src/main.gd" id="1"]
[node name="Main" type="Node"]
script = ExtResource("1")
[connection signal="pressed" from="Btn" to="." method="_on_btn_pressed"]
"#,
    );

    write(
        root,
        "src/main.gd",
        r#"
extends Node

const USED_CONST := 42
const DEAD_CONST := 99
const BROKEN := preload("res://src/does_not_exist.gd")

signal used_sig
signal dead_sig

func _ready() -> void:
	print(USED_CONST)
	print(GameState.score)
	used_sig.emit()
	_used_helper()
	var helper := HelperClass.new()
	helper.do_work()

func _on_btn_pressed() -> void:
	pass

func _used_helper() -> void:
	pass

func _dead_helper() -> void:
	pass
"#,
    );

    write(
        root,
        "src/state.gd",
        r#"
extends Node
var score := 0
"#,
    );

    write(
        root,
        "src/dead_singleton.gd",
        r#"
extends Node
var unused_val := 1
"#,
    );

    write(
        root,
        "src/helper.gd",
        r#"
class_name HelperClass
extends RefCounted

func do_work() -> void:
	pass

func never_called() -> void:
	pass
"#,
    );

    write(
        root,
        "src/orphan.gd",
        r#"
extends Node
func foo() -> void:
	pass
"#,
    );

    let cfg = Config::default();
    let idx = ProjectIndex::build(root, &cfg, false).unwrap();
    let report = analyze_dead_code(&idx, &cfg, &DeadCodeOptions::default()).unwrap();

    assert!(
        report.unused_files.iter().any(|f| f.file == "src/orphan.gd"),
        "expected src/orphan.gd to be flagged unused: {:?}",
        report.unused_files
    );
    assert!(
        !report.unused_files.iter().any(|f| f.file == "src/helper.gd"),
        "src/helper.gd is referenced via class_name HelperClass"
    );
    assert!(
        report
            .unused_autoloads
            .iter()
            .any(|a| a.name == "DeadSingleton"),
        "expected DeadSingleton to be flagged unused"
    );
    assert!(
        !report.unused_autoloads.iter().any(|a| a.name == "GameState"),
        "GameState is referenced in main.gd"
    );
    assert!(
        report
            .unresolved_refs
            .iter()
            .any(|u| u.target == "res://src/does_not_exist.gd"),
        "expected broken preload to be flagged unresolved"
    );

    let unused_names: Vec<&str> = report.unused_symbols.iter().map(|s| s.name.as_str()).collect();
    assert!(unused_names.contains(&"DEAD_CONST"), "got {unused_names:?}");
    assert!(unused_names.contains(&"dead_sig"), "got {unused_names:?}");
    assert!(unused_names.contains(&"_dead_helper"), "got {unused_names:?}");
    assert!(unused_names.contains(&"never_called"), "got {unused_names:?}");

    assert!(!unused_names.contains(&"_ready"));
    assert!(!unused_names.contains(&"_on_btn_pressed"));
    assert!(!unused_names.contains(&"_used_helper"));
    assert!(!unused_names.contains(&"USED_CONST"));
    assert!(!unused_names.contains(&"used_sig"));

    let tr = trace_target(&idx, "HelperClass");
    assert!(tr.reachable);
    assert!(!tr.safe_to_remove);
    assert_eq!(tr.resolved_file.as_deref(), Some("src/helper.gd"));

    let tr_orphan = trace_target(&idx, "src/orphan.gd");
    assert!(!tr_orphan.reachable);
    assert!(tr_orphan.safe_to_remove);
}

#[test]
fn computes_complexity_and_detects_dupes_and_cycles_and_boundaries() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    write(
        root,
        "project.godot",
        r#"
[application]
run/main_scene="res://src/core/a.gd"
"#,
    );

    let duplicated_block = r#"
	var total := 0
	for i in range(10):
		if i % 2 == 0 and i > 1:
			total += i * 3
		elif i == 7 or i == 9:
			total -= i
		else:
			total += 1
	return total
"#;

    write(
        root,
        "src/core/a.gd",
        &format!(
            r#"
class_name CoreA
extends Node
const UI_B := preload("res://src/ui/b.gd")

func complex_fn(x: int, y: int) -> int:
	if x > 0:
		for i in range(x):
			if i > y and y > 0:
				while x > 2:
					if x == 3 or x == 4:
						return 1
					x -= 1
	return 0

func calc_a() -> int:
{duplicated_block}
"#
        ),
    );

    write(
        root,
        "src/ui/b.gd",
        &format!(
            r#"
class_name UiB
extends Node
const CORE_A := preload("res://src/core/a.gd")

func calc_b() -> int:
{duplicated_block}
"#
        ),
    );

    let mut cfg = Config::default();
    cfg.health.max_cognitive = 5;
    cfg.dupes.min_tokens = 25;
    cfg.dupes.min_lines = 5;
    cfg.architecture.layers.push(LayerRule {
        name: "core".into(),
        paths: vec!["src/core/**".into()],
        allow: vec!["core".into()],
        deny: vec![],
    });
    cfg.architecture.layers.push(LayerRule {
        name: "ui".into(),
        paths: vec!["src/ui/**".into()],
        allow: vec!["ui".into(), "core".into()],
        deny: vec![],
    });
    cfg.architecture.rules.push(BoundaryRule {
        name: "no-ui-in-core".into(),
        from: vec!["src/core/**".into()],
        deny: vec!["src/ui/**".into()],
        reason: Some("Core cannot import UI".into()),
    });

    let idx = ProjectIndex::build(root, &cfg, false).unwrap();

    let health = analyze_health(&idx, &cfg, &GitInfo::default(), &HealthOptions::default());
    assert!(
        health
            .complex_functions
            .iter()
            .any(|f| f.name == "complex_fn" && f.cognitive > 5),
        "expected complex_fn cognitive > 5: {:?}",
        health.complex_functions
    );

    let dupes = analyze_dupes(
        &idx,
        &cfg,
        &DupesOptions {
            mode: Some(DupeMode::Semantic),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        dupes.total_groups >= 1,
        "expected duplicated block to be detected: {dupes:?}"
    );

    let arch = analyze_architecture(&idx, &cfg, true, None).unwrap();
    assert_eq!(arch.cycles.len(), 1, "expected 1 cycle: {:?}", arch.cycles);
    assert!(
        arch.boundary_violations
            .iter()
            .any(|v| v.rule == "no-ui-in-core" || v.rule == "layer:core"),
        "expected boundary violation: {:?}",
        arch.boundary_violations
    );
}

#[test]
fn pure_data_scripts_without_functions_are_not_flagged_oversized() {
    let dir = tempdir().unwrap();
    let root = dir.path();

    write(
        root,
        "project.godot",
        "[application]\nrun/main_scene=\"res://src/logic.gd\"\n",
    );

    let mut data_body = String::from("class_name DataTable\nextends RefCounted\nconst ROWS := [\n");
    for i in 0..60 {
        data_body.push_str(&format!("\t{{\"id\": {i}}},\n"));
    }
    data_body.push_str("]\n");
    write(root, "src/data.gd", &data_body);

    let mut logic_body = String::from("extends Node\nfunc run() -> void:\n");
    for i in 0..60 {
        logic_body.push_str(&format!("\tvar v_{i} := {i}\n"));
    }
    write(root, "src/logic.gd", &logic_body);

    let mut cfg = Config::default();
    cfg.health.max_file_lines = 50;

    let idx = ProjectIndex::build(root, &cfg, false).unwrap();
    let health = analyze_health(&idx, &cfg, &GitInfo::default(), &HealthOptions::default());

    assert!(
        !health.oversized_files.iter().any(|f| f.file == "src/data.gd"),
        "pure data script with 0 functions should not be flagged oversized: {:?}",
        health.oversized_files
    );
    assert!(
        health.oversized_files.iter().any(|f| f.file == "src/logic.gd"),
        "long script with functions should be flagged oversized: {:?}",
        health.oversized_files
    );
}
