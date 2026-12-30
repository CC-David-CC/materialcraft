use materialcraft_engine::{
    AnnotationSelection,
    core::{NodeId, Pin},
    execute,
    formats::sbs::{read_sbs, write_sbs},
    new_session,
};
use serde_json::json;

#[test]
fn an_empty_active_package_does_not_block_edits_to_another_canvas() {
    let mut session = new_session();
    let source = materialcraft_engine::GraphTarget::active(&session);
    let frame = execute(&mut session, "graph.frame.add", &json!({"title":"First","rect":[0,0,200,200]})).unwrap();
    execute(&mut session, "file.newPackage", &json!({"empty":true})).unwrap();
    let change = json!({"document":source.document,"graph":source.graph,"canvas":{"kind":"graph"},"id":frame["id"],"title":"Updated"});
    execute(&mut session, "graph.frame.edit", &change).unwrap();
    assert!(session.pkg.graphs.is_empty());
    assert_eq!(source.get(&session).unwrap().frames[0].title, change["title"]);
}

#[test]
fn moving_a_frame_carries_every_contained_item_once_without_node_selection() {
    let mut session = new_session();
    let node = NodeId(execute(&mut session, "graph.node.add", &json!({"def": "uniform", "at": [35, 45]})).unwrap()["id"].as_u64().unwrap());
    let outside = NodeId(execute(&mut session, "graph.node.add", &json!({"def": "uniform", "at": [800, 800]})).unwrap()["id"].as_u64().unwrap());
    let nested = execute(&mut session, "graph.frame.add", &json!({"rect": [20, 20, 200, 160]})).unwrap()["id"].as_u64().unwrap();
    execute(&mut session, "graph.comment.add", &json!({"at": [50, 100], "text": "Carried comment"})).unwrap();
    session.graph_mut().unwrap().pins.push(Pin { id: 99, name: "Bookmark".into(), pos: [60.0, 60.0] });
    let frame = execute(&mut session, "graph.frame.add", &json!({"rect": [0, 0, 400, 300]})).unwrap()["id"].as_u64().unwrap();
    assert!(session.selection.is_empty());
    assert_eq!(session.annotation_selection, Some(AnnotationSelection::Frame(frame)));
    let original = session.pkg.clone();

    execute(&mut session, "graph.frame.move", &json!({"id": frame, "by": [50, 20], "snapToGrid": true})).unwrap();
    let graph = session.graph().unwrap();
    assert_eq!(graph.node(node).unwrap().pos, [99.0, 77.0]);
    assert_eq!(graph.node(outside).unwrap().pos, [800.0, 800.0]);
    assert_eq!(graph.comments[0].pos, [114.0, 132.0]);
    assert_eq!(graph.pins[0].pos, [124.0, 92.0]);
    assert_eq!(graph.frames.iter().find(|candidate| candidate.id == nested).unwrap().rect, [84.0, 52.0, 200.0, 160.0]);
    assert_eq!(graph.frames.iter().find(|candidate| candidate.id == frame).unwrap().rect, [64.0, 32.0, 400.0, 300.0]);

    session.undo().unwrap();
    assert_eq!(session.pkg, original);
    session.redo().unwrap();
    assert_eq!(session.graph().unwrap().node(node).unwrap().pos, [99.0, 77.0]);
}

#[test]
fn annotation_properties_and_selection_survive_edits_undo_and_native_save() {
    let mut session = new_session();
    let frame = execute(&mut session, "graph.frame.add", &json!({})).unwrap()["id"].as_u64().unwrap();
    execute(
        &mut session,
        "graph.frame.edit",
        &json!({"id": frame, "title": "Hidden title", "titleVisible": false, "description": "Description", "color": [0.1, 0.2, 0.3, 0.4]}),
    )
    .unwrap();
    let comment = execute(&mut session, "graph.comment.add", &json!({"text": "Plain text"})).unwrap()["id"].as_u64().unwrap();
    let loaded = read_sbs(&write_sbs(&session.pkg).unwrap(), "annotations.sbs", &|_| None).unwrap();
    assert!(loaded.warnings.is_empty());
    let graph = &loaded.pkg.graphs[0];
    assert_eq!(graph.frames[0].title, "Hidden title");
    assert!(!graph.frames[0].title_visible);
    assert_eq!(graph.frames[0].description, "Description");
    assert_eq!(graph.comments[0].text, "Plain text");
    for (actual, expected) in graph.frames[0].color.iter().zip([0.1, 0.2, 0.3, 0.4]) {
        assert!((actual - expected).abs() < 0.00001);
    }

    execute(&mut session, "edit.delete", &json!({})).unwrap();
    assert!(session.graph().unwrap().comments.is_empty());
    session.undo().unwrap();
    assert_eq!(session.annotation_selection, Some(AnnotationSelection::Comment(comment)));
    execute(&mut session, "graph.annotation.select", &json!({"kind": "frame", "id": frame})).unwrap();
    execute(&mut session, "edit.delete", &json!({})).unwrap();
    assert!(session.graph().unwrap().frames.is_empty());
    assert_eq!(session.graph().unwrap().comments.len(), 1);
}

#[test]
fn invalid_frame_colors_leave_the_graph_unchanged() {
    let mut session = new_session();
    let id = execute(&mut session, "graph.frame.add", &json!({"color": null})).unwrap()["id"].as_u64().unwrap();
    let original = session.pkg.clone();

    execute(&mut session, "graph.frame.edit", &json!({"id": id, "color": null})).unwrap();
    assert_eq!(session.pkg, original);

    for (command, parameters) in [
        ("graph.frame.add", json!({"color": [1, 0, 0, null]})),
        ("graph.frame.edit", json!({"id": id, "title": "Changed", "rect": [8, 16, 64, 64], "color": [1, 0, 0, null]})),
    ] {
        let error = execute(&mut session, command, &parameters).unwrap_err();
        assert!(error.to_string().contains("color"), "{error}");
        assert_eq!(session.pkg, original);
    }
}

#[test]
fn annotation_positions_snap_only_when_requested() {
    let mut session = new_session();
    execute(&mut session, "graph.grid.size", &json!({"size": 20})).unwrap();
    for (add, edit) in [("graph.pin.add", "graph.pin.edit"), ("graph.comment.add", "graph.comment.edit")] {
        let id = execute(&mut session, add, &json!({"at": [12, -27], "snapToGrid": true})).unwrap()["id"].clone();
        let position = |session: &materialcraft_engine::Session| {
            let graph = session.graph().unwrap();
            if add == "graph.pin.add" { graph.pins[0].pos } else { graph.comments[0].pos }
        };
        assert_eq!(position(&session), [20.0, -20.0], "{add}");
        execute(&mut session, edit, &json!({"id": id, "at": [17, -12]})).unwrap();
        assert_eq!(position(&session), [17.0, -12.0], "no implicit grid in {edit}");
        execute(&mut session, edit, &json!({"id": id, "at": [33, -15], "snapToGrid": true})).unwrap();
        assert_eq!(position(&session), [40.0, -20.0], "{edit}");
    }
}

/// Pins share annotation selection, properties, deletion and undo.
#[test]
fn navigation_pins_select_edit_delete_and_save() {
    for kind in ["material", "function"] {
        let mut session = new_session();
        if kind == "function" {
            execute(&mut session, "file.new", &json!({"kind": kind})).unwrap();
        }
        let id = execute(&mut session, "graph.pin.add", &json!({"at": [-64, 128]})).unwrap()["id"].as_u64().unwrap();
        execute(&mut session, "graph.annotation.select", &json!({"kind": "pin", "id": id})).unwrap();
        execute(&mut session, "graph.pin.edit", &json!({"id": id, "description": "Start & <finish>", "at": [48, -96]})).unwrap();
        let loaded = read_sbs(&write_sbs(&session.pkg).unwrap(), "pins.sbs", &|_| None).unwrap();
        assert!(loaded.warnings.is_empty());
        let graph = loaded.pkg.graph_by_name(&session.graph().unwrap().sbs_path()).unwrap().1;
        assert_eq!(graph.pins[0].name, "Start & <finish>");
        assert_eq!(graph.pins[0].pos, [48.0, -96.0]);

        execute(&mut session, "edit.delete", &json!({})).unwrap();
        assert!(session.graph().unwrap().pins.is_empty());
        assert!(session.annotation_selection.is_none());
        session.undo().unwrap();
        assert_eq!(session.graph().unwrap().pins[0].name, "Start & <finish>");
        assert_eq!(serde_json::to_value(session.annotation_selection).unwrap(), json!({"kind": "pin", "id": id}));
        let original = session.pkg.clone();
        assert!(execute(&mut session, "graph.pin.edit", &json!({"id": 999999, "description": "Missing"})).is_err());
        assert_eq!(session.pkg, original);
    }
}

/// A graph's nodes and annotations share one id counter, which continues with unused ids after its limit.
#[test]
fn ids_stay_unique_when_the_counter_reaches_its_limit() {
    for pin in [u64::MAX - 2, u64::MAX] {
        let mut session = new_session();
        let graph = session.graph_mut().unwrap();
        graph.next_id = u64::MAX - 1;
        graph.pins.push(Pin { id: pin, name: "Last".into(), pos: [0.0; 2] });
        let parameters = json!({"def": "uniform", "at": [0, 0], "text": "Note", "rect": [0, 0, 64, 64]});
        for command in ["graph.node.add", "graph.pin.add", "graph.node.add", "graph.comment.add", "graph.frame.add", "graph.node.add"] {
            execute(&mut session, command, &parameters).unwrap();
            execute(&mut session, "graph.pin.edit", &json!({"id": pin, "description": command})).unwrap();
        }

        let graph = session.graph().unwrap();
        let annotations = graph.frames.iter().map(|frame| frame.id).chain(graph.comments.iter().map(|comment| comment.id));
        let ids: Vec<u64> = graph.nodes.iter().map(|node| node.id.0).chain(annotations).chain(graph.pins.iter().map(|pin| pin.id)).collect();
        let unique: std::collections::BTreeSet<_> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "{ids:?}");
    }
}

#[test]
fn exhausted_embedded_annotation_ids_leave_the_outer_counter_unchanged() {
    use materialcraft_engine::{
        AnnotationTarget, FunctionGraphTarget,
        core::{CanvasAnnotations, FunctionGraph, PatternGraph, Value},
    };

    for definition in ["pixel_processor", "fx_map"] {
        let mut session = new_session();
        let owner = NodeId(execute(&mut session, "graph.node.add", &json!({"def": definition})).unwrap()["id"].as_u64().unwrap());
        let graph = session.graph_mut().unwrap();
        let outer_next_id = graph.next_id;
        let node = graph.node_mut(owner).unwrap();
        let pins = [1, u64::MAX].map(|id| Pin { id, name: "Checkpoint".into(), pos: [0.0; 2] }).to_vec();
        let annotations = CanvasAnnotations { pins, ..Default::default() };
        let target = if definition == "fx_map" {
            let pattern = PatternGraph { annotations, ..Default::default() };
            node.params.insert("pattern".into(), Value::PatternGraph(Box::new(pattern)));
            AnnotationTarget::Pattern { owner }
        } else {
            let function = FunctionGraph { annotations, ..Default::default() };
            node.params.insert("function".into(), Value::Function(Box::new(function)));
            AnnotationTarget::Function { target: FunctionGraphTarget::Parameter { node: owner, parameter: "function".into() } }
        };

        let parameters = target.parameters();
        for command in ["graph.frame.add", "graph.comment.add", "graph.pin.add"] {
            execute(&mut session, command, &parameters).unwrap();
            assert_eq!(session.graph().unwrap().next_id, outer_next_id, "{definition}: {command}");
        }

        let items = target.items(&session).unwrap();
        let ids = items.frames.iter().map(|frame| frame.id).chain(items.comments.iter().map(|comment| comment.id)).chain(items.pins.iter().map(|pin| pin.id));
        let unique: std::collections::BTreeSet<_> = ids.collect();
        assert_eq!(unique.len(), 5, "{definition}: {unique:?}");
    }
}

/// Every graph item edits its destination canvas and survives native SBS save/reload.
#[test]
fn library_graph_items_work_in_material_function_and_embedded_canvases() {
    use materialcraft_engine::{
        AnnotationTarget, FunctionGraphTarget, Session,
        core::{FunctionGraph, NodeId, Value},
    };
    for kind in ["material", "function", "pixel_processor", "value_processor", "dynamic", "fx_map"] {
        let mut session = new_session();
        let target = match kind {
            "material" => AnnotationTarget::Graph,
            "function" => {
                execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
                AnnotationTarget::Graph
            }
            _ => {
                let definition = if kind == "dynamic" { "uniform" } else { kind };
                let node = NodeId(execute(&mut session, "graph.node.add", &json!({"def": definition})).unwrap()["id"].as_u64().unwrap());
                match kind {
                    "fx_map" => AnnotationTarget::Pattern { owner: node },
                    "dynamic" => {
                        session.graph_mut().unwrap().node_mut(node).unwrap().functions.insert("color".into(), FunctionGraph::default());
                        AnnotationTarget::Function { target: FunctionGraphTarget::Dynamic { node, parameter: "color".into() } }
                    }
                    _ => AnnotationTarget::Function { target: FunctionGraphTarget::Parameter { node, parameter: "function".into() } },
                }
            }
        };
        let mut parameters = target.parameters();
        for entry in ["item:comment", "item:frame", "item:pin", "node:dot"] {
            let snap = matches!(entry, "item:comment" | "item:pin");
            parameters["at"] = if snap { json!([57, 135]) } else { json!([64, 128]) };
            parameters["snapToGrid"] = json!(snap);
            parameters["entry"] = json!(entry);
            let before = session.pkg.clone();
            execute(&mut session, "library.add", &parameters).unwrap();
            let after = session.pkg.clone();
            session.undo().unwrap();

            assert_eq!(session.pkg, before, "{kind}: {entry} undo");
            session.redo().unwrap();

            assert_eq!(session.pkg, after, "{kind}: {entry} redo");
        }
        let items = target.items(&session).unwrap();

        assert_eq!((items.comments.len(), items.frames.len(), items.pins.len()), (1, 1, 1), "{kind}");
        let mut pin_parameters = target.parameters();
        pin_parameters["id"] = json!(items.pins[0].id);
        pin_parameters["kind"] = json!("pin");
        execute(&mut session, "graph.annotation.select", &pin_parameters).unwrap();
        pin_parameters["description"] = json!("Checkpoint & <finish>");
        execute(&mut session, "graph.pin.edit", &pin_parameters).unwrap();

        let loaded = read_sbs(&write_sbs(&session.pkg).unwrap(), "graph-items.sbs", &|_| None).unwrap();
        let mut reopened = Session::new(loaded.pkg);
        reopened.graph = reopened.pkg.graph_by_name(&session.graph().unwrap().sbs_path()).unwrap().0;
        let graph = reopened.graph().unwrap();
        let saved = match kind {
            "material" | "function" => AnnotationTarget::Graph.items(&reopened).unwrap(),
            "fx_map" => match &graph.nodes.iter().find(|node| node.def == kind).unwrap().params["pattern"] {
                Value::PatternGraph(graph) => graph.annotations.clone(),
                other => panic!("unexpected {other:?}"),
            },
            "dynamic" => graph.nodes.iter().find(|node| node.def == "uniform").unwrap().functions["color"].annotations.clone(),
            _ => match &graph.nodes.iter().find(|node| node.def == kind).unwrap().params["function"] {
                Value::Function(graph) => graph.annotations.clone(),
                other => panic!("unexpected {other:?}"),
            },
        };
        assert_eq!((saved.comments.len(), saved.frames.len(), saved.pins.len()), (1, 1, 1), "{kind}");
        assert_eq!(saved.pins[0].name, "Checkpoint & <finish>", "{kind}");
        assert_eq!(saved.pins[0].pos, [64.0, 128.0], "{kind}");
        assert_eq!(saved.comments[0].pos, [64.0, 128.0], "{kind}");
        if target != AnnotationTarget::Graph {
            assert!(graph.frames.is_empty() && graph.comments.is_empty() && graph.pins.is_empty(), "{kind}: parent must stay untouched");
        }
        execute(&mut session, "edit.delete", &json!({})).unwrap();
        assert!(target.items(&session).unwrap().pins.is_empty(), "{kind}");
        session.undo().unwrap();

        assert_eq!(target.items(&session).unwrap().pins[0].name, "Checkpoint & <finish>");
    }
}
