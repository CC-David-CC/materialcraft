use std::path::{Path, PathBuf};
use std::process::Command;

use materialcraft_engine::core::{Graph, Package, PatternGraph, PatternNodeKind, Value};
use materialcraft_engine::formats::sbs::write_sbs;

use crate::workdir;

/// A project whose graph instances another, where one FX-Map repeats a square just over the ordinary limits
/// on both visits and repeated shapes.
fn heavy_project(dir: &Path) -> PathBuf {
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Iterate);
    let inner = pattern.add(PatternNodeKind::Iterate).unwrap();
    let square = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.nodes[0].children = vec![None, Some(inner)];
    pattern.nodes[0].parameters.insert("numberadded".into(), Value::Int(150));
    pattern.nodes[1].children = vec![None, Some(square)];
    pattern.nodes[1].parameters.insert("numberadded".into(), Value::Int(9000));
    pattern.nodes[2].parameters.insert("patterntype".into(), Value::Int(2));

    let mut heavy = Graph::new("heavy");
    heavy.size = [2, 2];
    let fx_map = heavy.add_node("fx_map", [0.0; 2]);
    let parameters = &mut heavy.node_mut(fx_map).unwrap().params;
    parameters.insert("pattern".into(), Value::PatternGraph(Box::new(pattern)));
    parameters.insert("color_mode".into(), Value::Bool(false));
    let heavy_output = heavy.add_node("output", [100.0, 0.0]);
    heavy.connect(fx_map, "output", heavy_output, "input").unwrap();

    let mut main = Graph::new("main");
    main.size = [2, 2];
    let instance = main.add_node("graph_instance", [0.0; 2]);
    main.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text("heavy".into()));
    let output = main.add_node("output", [100.0, 0.0]);
    main.connect(instance, "output", output, "input").unwrap();

    let mut package = Package::new("budget");
    package.graphs = vec![main, heavy];
    let path = dir.join("heavy.sbs");
    std::fs::write(&path, write_sbs(&package).unwrap()).unwrap();
    path
}

/// Exports with the variable and the flag given, and returns the exit code and stderr.
fn export(project: &Path, variable: Option<&str>, flag: Option<&str>) -> (Option<i32>, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_materialcraft-cli"));
    command.env("MATERIALCRAFT_NO_PREFS", "1").env("MATERIALCRAFT_COMPUTE", "cpu").env_remove("MATERIALCRAFT_FXMAP_BUDGET");
    if let Some(value) = variable {
        command.env("MATERIALCRAFT_FXMAP_BUDGET", value);
    }
    command.arg("export").arg(project).arg(project.with_extension("maps")).args(["--graph", "main"]);
    if let Some(value) = flag {
        command.args(["--fx-map-budget", value]);
    }

    let output = command.output().unwrap();
    (output.status.code(), String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn a_larger_budget_finishes_a_nested_pattern_the_ordinary_limits_stop() {
    let dir = workdir("fx-map-budget");
    let project = heavy_project(&dir);

    let (code, err) = export(&project, None, None);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("budget"), "{err}");

    for (variable, flag) in [(None, Some("2")), (Some("2"), None), (Some("many"), Some("2"))] {
        let (code, err) = export(&project, variable, flag);
        assert_eq!(code, Some(0), "{variable:?} {flag:?}: {err}");
    }

    let (code, err) = export(&project, Some("2"), Some("1"));
    assert_eq!(code, Some(1), "the flag wins over the variable: {err}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_budget_out_of_range_is_refused_before_the_project_is_read() {
    let missing = Path::new("missing.mcraft");

    for value in ["0", "257", "many"] {
        let (code, err) = export(missing, None, Some(value));
        assert_eq!(code, Some(2), "{err}");
        assert!(err.contains("--fx-map-budget"), "{err}");

        let (code, err) = export(missing, Some(value), None);
        assert_eq!(code, Some(2), "{err}");
        assert!(err.contains("MATERIALCRAFT_FXMAP_BUDGET is not"), "{err}");
    }
}
