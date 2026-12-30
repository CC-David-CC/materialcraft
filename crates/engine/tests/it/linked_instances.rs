use materialcraft_engine::{
    Session,
    core::{Graph, NodeId, OutputFormat, Package, Value},
    execute, file_cmds, formats,
};
use serde_json::json;

fn source() -> (Package, NodeId) {
    let mut package = Package::new("Source file");
    let mut graph = Graph::new("Source");
    graph.size = [4, 4];
    graph.format = OutputFormat::F32;
    let value = graph.add_node("uniform", [0.0; 2]);
    graph.node_mut(value).unwrap().params.insert("color".into(), Value::Color([0.25, 0.5, 0.75, 1.0]));
    let output = graph.add_node("output", [200.0, 0.0]);
    graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text("color".into()));
    graph.connect(value, "output", output, "input").unwrap();
    package.graphs.push(graph);
    (package, value)
}

fn float_graph(name: &str) -> Graph {
    let mut graph = Graph::new(name);
    graph.format = OutputFormat::F32;
    graph
}

fn open(session: &mut Session, package: &Package, file: &str) -> u64 {
    file_cmds::open_bytes(session, &formats::sbs::write_sbs(package).unwrap(), Some(file.into())).unwrap();
    session.document_id
}

#[test]
fn extensionless_sources_remain_external_when_an_archive_reopens() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("sources.v1");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("source");
    let archive = root.path().join("caller.mcraft");
    let (source, _) = source();
    std::fs::write(&path, formats::sbs::write_sbs(&source).unwrap()).unwrap();
    let mut session = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut session, path.to_str().unwrap()).unwrap();
    let document = session.document_id;
    let mut caller = Package::new("Caller");
    caller.graphs.push(float_graph("Target"));
    open(&mut session, &caller, root.path().join("caller.sbs").to_str().unwrap());
    execute(&mut session, "graph.instance.add", &json!({"document":document,"graph":"Source"})).unwrap();
    execute(&mut session, "file.saveAs", &json!({"path":archive})).unwrap();
    assert_eq!(formats::project::unpack(&std::fs::read(&archive).unwrap()).unwrap().files.len(), 1);

    let mut reopened = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut reopened, archive.to_str().unwrap()).unwrap();
    let instance = reopened.graph().unwrap().instances().next().unwrap();
    assert_eq!(std::path::Path::new(&instance.package).canonicalize().unwrap(), path.canonicalize().unwrap());
    assert!(reopened.pkg.dependencies.contains_key(&instance.package));
}

#[test]
fn finishing_a_download_keeps_changes_to_a_linked_source_unsaved() {
    let (source, value) = source();
    let mut session = Session::new(source);
    session.path = Some(std::env::temp_dir().join("materialcraft-download-source.sbs").to_string_lossy().into_owned());
    let mut target = Package::new("Target");
    target.graphs.push(float_graph("Target"));
    let target_id = open(&mut session, &target, "target.sbs");
    execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap();
    let written = session.pkg.clone();
    execute(&mut session, "folder.create", &json!({"name":"Pending"})).unwrap();

    session.activate_document(0).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id": value, "param": "color", "value": [0.9, 0.1, 0.8, 1.0]})).unwrap();
    session.activate_document(target_id).unwrap();
    session.record_download("target.mcraft", &written);
    assert!(session.modified, "the linked source changed while the download was pending");
    session.undo().unwrap();
    assert!(session.modified, "undo refreshes the linked source from the current registry");
    let current = session.pkg.clone();
    session.record_download("target.mcraft", &current);
    assert!(!session.modified);
}

#[test]
fn source_edits_update_instances_and_dirty_dependents_before_saving() {
    let (source, value) = source();
    let mut session = Session::new(source);
    session.selection = vec![value];
    session.path = Some(std::env::temp_dir().join("materialcraft-instance-source.sbs").to_string_lossy().into_owned());
    let mut target = Package::new("Target file");
    target.graphs.push(float_graph("Target"));
    let target_id = open(&mut session, &target, "target.sbs");
    let instance = NodeId(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
    session.graph_mut().unwrap().size = [4; 2];
    session.cook();

    assert_eq!(session.output_ports(instance), ["color"]);
    assert!(session.cooked.nodes[&instance].error.is_none(), "{:?}", session.cooked.nodes[&instance].error);
    assert_eq!(session.cooked.image(instance, 0).unwrap().get(0, 0, false), [0.25, 0.5, 0.75, 1.0]);

    let history = session.history();
    session.modified = false;
    execute(&mut session, "package.activate", &json!({"document": 0})).unwrap();
    execute(&mut session, "graph.select", &json!({"ids": [value.0]})).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id": value.0, "param": "color", "value": [0.8, 0.2, 0.1, 1.0]})).unwrap();

    assert!(session.open_packages().iter().find(|entry| entry.0 == target_id).unwrap().3);

    execute(&mut session, "package.activate", &json!({"document": target_id})).unwrap();

    assert_eq!(session.history(), history);

    session.cook();

    assert_eq!(session.cooked.image(instance, 0).unwrap().get(0, 0, false), [0.8, 0.2, 0.1, 1.0]);

    execute(&mut session, "edit.undo", &json!({})).unwrap();

    assert!(session.graph().unwrap().nodes.is_empty());

    execute(&mut session, "edit.redo", &json!({})).unwrap();
    session.cook();

    assert_eq!(session.cooked.image(instance, 0).unwrap().get(0, 0, false), [0.8, 0.2, 0.1, 1.0]);
}

#[test]
fn creation_rejects_cycles_missing_outputs_and_incompatible_graph_kinds_atomically() {
    let (package, _) = source();
    let mut session = Session::new(package);
    let before = session.pkg.clone();
    assert!(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).is_err());
    assert_eq!(session.pkg, before);
    assert!(!session.can_undo());
    execute(&mut session, "file.new", &json!({"name": "Incomplete", "template": "empty"})).unwrap();
    assert!(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Incomplete"})).is_err());
    assert!(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source", "pattern": 1})).is_err());
    execute(&mut session, "file.new", &json!({"name": "Function", "kind": "function"})).unwrap();
    assert!(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).is_err());
}

#[test]
fn instance_add_with_invalid_connection_keeps_the_graph_and_history() {
    let (mut package, _) = source();
    let input = package.graphs[0].add_node("input_color", [0.0, 200.0]);
    package.graphs[0].node_mut(input).unwrap().params.insert("identifier".into(), Value::Text("image".into()));
    let mut target = float_graph("Target");
    let uniform = target.add_node("uniform", [0.0; 2]);
    let blend = target.add_node("blend", [200.0, 0.0]);
    target.connect(uniform, "output", blend, "foreground").unwrap();
    package.graphs.push(target);
    let mut session = Session::new(package);
    execute(&mut session, "graph.open", &json!({"graph": "Target"})).unwrap();
    session.selection = vec![blend];
    let before = session.pkg.clone();
    let selection = session.selection.clone();
    let modified = session.modified;

    for connection in [
        json!({"connectFrom": {"node": uniform.0, "port": "output", "instancePort": "missing"}}),
        json!({"connectTo": {"node": blend.0, "port": "foreground", "instancePort": "missing"}}),
    ] {
        let mut params = json!({"document": 0, "graph": "Source"});
        params.as_object_mut().unwrap().extend(connection.as_object().unwrap().clone());
        assert!(execute(&mut session, "graph.instance.add", &params).is_err());
        assert_eq!(session.pkg, before);
        assert_eq!(session.selection, selection);
        assert_eq!(session.modified, modified);
        assert!(!session.can_undo());
    }
}

#[test]
fn instance_add_rejects_a_cycle_through_a_legacy_graph_name() {
    let (mut package, _) = source();
    package.graphs[0].folder = "Folder".into();
    let mut consumer = float_graph("Consumer");
    consumer.add_node("output", [200.0, 0.0]);
    package.graphs.push(consumer);
    let mut session = Session::new(package);
    execute(&mut session, "graph.open", &json!({"graph": "Consumer"})).unwrap();
    execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Folder/Source"})).unwrap();
    session.graph_mut().unwrap().instances_mut().next().unwrap().graph = "Source".into();
    execute(&mut session, "graph.open", &json!({"graph": "Folder/Source"})).unwrap();
    let before = session.pkg.clone();
    let history = session.history();

    let error = execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Consumer"})).unwrap_err();

    assert!(error.to_string().contains("dependency cycle"));
    assert_eq!(session.pkg, before);
    assert_eq!(session.history(), history);
}

#[test]
fn failed_edit_groups_do_not_publish_source_changes() {
    let (source, value) = source();
    let mut session = Session::new(source);
    session.selection = vec![value];
    session.path = Some(std::env::temp_dir().join("materialcraft-group-source.sbs").to_string_lossy().into_owned());
    let mut target = Package::new("Target");
    target.graphs.push(float_graph("Target"));
    let target_id = open(&mut session, &target, "group-target.sbs");
    let instance = NodeId(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
    session.modified = false;
    execute(&mut session, "package.activate", &json!({"document": 0})).unwrap();
    let result = session.group("Failed source edit", |session| {
        execute(session, "graph.node.param", &json!({"id": value.0, "param": "color", "value": [1.0, 0.0, 0.0, 1.0]})).unwrap();
        execute(session, "graph.node.param", &json!({"id": 99999, "param": "color", "value": [0.0, 0.0, 0.0, 0.0]}))
    });

    assert!(result.is_err());
    assert!(!session.open_packages().iter().find(|entry| entry.0 == target_id).unwrap().3);

    execute(&mut session, "package.activate", &json!({"document": target_id})).unwrap();
    session.graph_mut().unwrap().size = [4; 2];
    session.cook();

    assert_eq!(session.cooked.image(instance, 0).unwrap().get(0, 0, false), [0.25, 0.5, 0.75, 1.0]);

    execute(&mut session, "package.activate", &json!({"document": 0})).unwrap();
    session.begin_group("Complete source edit on package switch");
    execute(&mut session, "graph.node.param", &json!({"id": value.0, "param": "color", "value": [1.0, 0.0, 0.0, 1.0]})).unwrap();
    execute(&mut session, "package.activate", &json!({"document": target_id})).unwrap();

    assert!(session.modified);

    session.cook();

    assert_eq!(session.cooked.image(instance, 0).unwrap().get(0, 0, false), [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn save_all_includes_dependents_changed_by_the_pending_group() {
    let directory = std::env::temp_dir().join(format!("materialcraft-save-all-linked-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let (source, value) = source();
    let mut session = Session::new(source);
    execute(&mut session, "file.save", &json!({"path": directory.join("source.sbs")})).unwrap();
    execute(&mut session, "file.newPackage", &json!({"name": "Target"})).unwrap();
    execute(&mut session, "file.new", &json!({"name": "Target", "template": "empty"})).unwrap();
    execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap();
    execute(&mut session, "file.save", &json!({"path": directory.join("target.sbs")})).unwrap();
    execute(&mut session, "package.activate", &json!({"document": 0})).unwrap();
    session.begin_group("Pending source edit");
    execute(&mut session, "graph.node.param", &json!({"id": value.0, "param": "color", "value": [1.0, 0.0, 0.0, 1.0]})).unwrap();
    assert_eq!(session.open_packages().iter().filter(|entry| entry.3).count(), 1);

    let result = execute(&mut session, "file.saveAll", &json!({})).unwrap();
    std::fs::remove_dir_all(directory).unwrap();

    assert_eq!(result["failed"], json!([]));
    assert_eq!(result["saved"].as_array().unwrap().len(), 2);
    assert!(session.open_packages().iter().all(|entry| !entry.3));
    assert_eq!(session.document_id, 0);
}

#[test]
fn instance_info_is_read_only_and_describes_the_source_reference() {
    let (source, _) = source();
    let mut session = Session::new(source);
    execute(&mut session, "file.new", &json!({"name": "Target", "template": "empty"})).unwrap();
    let instance = execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap();
    let before = session.pkg.clone();
    let history = session.history();
    let info = execute(&mut session, "graph.node.info", &json!({"id": instance})).unwrap();
    let info: serde_json::Value = serde_json::from_str(info["text"].as_str().unwrap()).unwrap();
    assert_eq!(info["instance"]["graph"], "Source");
    assert_eq!(session.pkg, before);
    assert_eq!(session.history(), history);
}

#[test]
fn updates_propagate_through_three_packages_and_cycles_are_rejected() {
    let (source, value) = source();
    let mut session = Session::new(source);
    session.selection = vec![value];
    session.path = Some(std::env::temp_dir().join("materialcraft-transitive-source.sbs").to_string_lossy().into_owned());
    let mut target = Package::new("Target");
    target.graphs.push(float_graph("Target"));
    let middle = open(&mut session, &target, "transitive-middle.sbs");
    let instance = execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap();
    let output = execute(&mut session, "graph.node.add", &json!({"def": "output"})).unwrap()["id"].as_u64().unwrap();
    execute(&mut session, "graph.connect", &json!({"from": instance, "fromPort": "color", "to": output})).unwrap();
    session.modified = false;
    let outer = open(&mut session, &target, "transitive-outer.sbs");
    let instance = NodeId(execute(&mut session, "graph.instance.add", &json!({"document": middle, "graph": "Target"})).unwrap()["id"].as_u64().unwrap());
    let output = execute(&mut session, "graph.node.add", &json!({"def": "output"})).unwrap()["id"].as_u64().unwrap();
    execute(&mut session, "graph.connect", &json!({"from": instance, "to": output})).unwrap();
    session.modified = false;
    session.graph_mut().unwrap().size = [4; 2];
    session.cook();

    assert_eq!(session.cooked.image(instance, 0).unwrap().get(0, 0, false), [0.25, 0.5, 0.75, 1.0]);

    execute(&mut session, "package.activate", &json!({"document": 0})).unwrap();

    assert!(execute(&mut session, "graph.instance.add", &json!({"document": outer, "graph": "Target"})).is_err());

    execute(&mut session, "graph.node.param", &json!({"id": value.0, "param": "color", "value": [0.1, 0.2, 0.3, 1.0]})).unwrap();

    assert!(session.open_packages().iter().filter(|entry| entry.0 != 0).all(|entry| entry.3));

    execute(&mut session, "package.activate", &json!({"document": outer})).unwrap();
    session.cook();

    assert_eq!(session.cooked.image(instance, 0).unwrap().get(0, 0, false), [0.1, 0.2, 0.3, 1.0]);
}

#[test]
fn closing_a_modified_source_discards_its_unsaved_changes_in_dependents() {
    let directory = std::env::temp_dir().join(format!("materialcraft-linked-discard-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let source_path = directory.join("source.sbs");
    let (source, value) = source();
    let mut session = Session::new(source);
    session.selection = vec![value];
    execute(&mut session, "file.save", &json!({"path": source_path})).unwrap();
    let mut target = Package::new("Target");
    target.graphs.push(float_graph("Target"));
    let target_id = open(&mut session, &target, "discard-target.sbs");
    let instance = NodeId(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
    execute(&mut session, "package.activate", &json!({"document": 0})).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id": value.0, "param": "color", "value": [1.0, 0.0, 0.0, 1.0]})).unwrap();

    assert!(execute(&mut session, "package.close", &json!({})).is_err());

    execute(&mut session, "package.close", &json!({"discard": true})).unwrap();

    assert_eq!(session.document_id, target_id);

    session.graph_mut().unwrap().size = [4; 2];
    session.cook();
    let color = session.cooked.image(instance, 0).unwrap().get(0, 0, false);

    assert!(color.into_iter().zip([0.25, 0.5, 0.75, 1.0]).all(|(actual, expected)| (actual - expected).abs() < 1e-6));

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn named_value_inputs_and_outputs_keep_their_type_across_files() {
    let mut source = Package::new("Value source");
    let mut graph = Graph::new("Source");
    let input = graph.add_node("input_value", [0.0; 2]);
    graph.node_mut(input).unwrap().params.extend([("identifier".into(), Value::Text("number".into())), ("default".into(), Value::Float(0.25))]);
    let output = graph.add_node("output", [200.0, 0.0]);
    graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text("result".into()));
    graph.connect(input, "output", output, "input").unwrap();
    source.graphs.push(graph);
    let mut session = Session::new(source);
    session.path = Some(std::env::temp_dir().join("materialcraft-value-source.sbs").to_string_lossy().into_owned());
    let mut target = Package::new("Target");
    target.graphs.push(float_graph("Target"));
    open(&mut session, &target, "value-target.sbs");
    let instance = NodeId(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
    let value = execute(&mut session, "graph.node.add", &json!({"def": "input_value", "params": {"default": 0.75}})).unwrap()["id"].as_u64().unwrap();
    execute(&mut session, "graph.connect", &json!({"from": value, "to": instance, "toPort": "number"})).unwrap();
    session.graph_mut().unwrap().size = [4; 2];
    session.cook();
    let cooked = &session.cooked.nodes[&instance];

    assert!(cooked.error.is_none(), "{:?}", cooked.error);
    assert_eq!(cooked.outputs[0].as_value(), Some(&Value::Float(0.75)));
    assert_eq!(session.output_ports(instance), ["result"]);
    assert!(!materialcraft_engine::MaterialSource { graph: session.graph, node: instance, port: "result".into() }.is_image(&session.pkg));

    let mut local = session.open_packages().into_iter().find(|entry| entry.0 == 0).unwrap().1.clone();
    let mut caller = session.graph().unwrap().clone();
    caller.node_mut(instance).unwrap().instance.as_mut().unwrap().package.clear();
    local.graphs.push(caller);
    local.dependencies.clear();
    let bytes = formats::sbs::write_sbs(&local).unwrap();
    let mut reopened = Session::new(formats::sbs::read_sbs(&bytes, "local.sbs", &|_| None).unwrap().pkg);
    execute(&mut reopened, "graph.open", &json!({"graph": "Target"})).unwrap();
    reopened.graph_mut().unwrap().size = [4; 2];
    reopened.cook();
    let instance = reopened.graph().unwrap().nodes.iter().find(|node| node.def == "graph_instance").unwrap().id;
    let cooked = &reopened.cooked.nodes[&instance];

    assert!(cooked.error.is_none(), "{:?}", cooked.error);
    assert_eq!(cooked.outputs[0].as_value(), Some(&Value::Float(0.75)));
}

#[test]
fn removing_a_source_output_does_not_erase_connected_instance_wires_on_save() {
    let (source, _) = source();
    let mut session = Session::new(source);
    session.path = Some(std::env::temp_dir().join("materialcraft-port-source.sbs").to_string_lossy().into_owned());
    let source_output = session.graph().unwrap().nodes.iter().find(|node| node.def == "output").unwrap().id;
    let mut target = Package::new("Target");
    target.graphs.push(float_graph("Target"));
    let target_id = open(&mut session, &target, "port-target.sbs");
    let instance = NodeId(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
    let output = execute(&mut session, "graph.node.add", &json!({"def": "output"})).unwrap()["id"].as_u64().unwrap();
    execute(&mut session, "graph.connect", &json!({"from": instance, "fromPort": "color", "to": output})).unwrap();
    execute(&mut session, "package.activate", &json!({"document": 0})).unwrap();
    execute(&mut session, "graph.select", &json!({"ids": [source_output]})).unwrap();
    execute(&mut session, "edit.delete", &json!({})).unwrap();
    execute(&mut session, "package.activate", &json!({"document": target_id})).unwrap();
    let bytes = file_cmds::save_bytes(&session).unwrap();
    let read = formats::sbs::read_sbs(&bytes, "target.sbs", &|_| None).unwrap();

    assert_eq!(read.pkg.graphs[0].connections.len(), 1);

    session.graph_mut().unwrap().size = [4; 2];
    session.cook();

    assert!(session.cooked.nodes[&instance].error.is_some());
}

#[test]
fn local_instances_follow_graph_renames_and_undo() {
    let (source, _) = source();
    let mut session = Session::new(source);
    execute(&mut session, "file.new", &json!({"name": "Target", "template": "empty"})).unwrap();
    let instance = NodeId(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
    execute(&mut session, "graph.rename", &json!({"graph": "Source", "name": "Renamed"})).unwrap();
    assert_eq!(session.graph().unwrap().node(instance).unwrap().instance.as_ref().unwrap().graph, "Renamed");
    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert_eq!(session.graph().unwrap().node(instance).unwrap().instance.as_ref().unwrap().graph, "Source");
}

#[test]
fn extracting_a_selection_cannot_create_an_instance_without_outputs() {
    let mut package = Package::new("Source");
    package.graphs.push(Graph::new("Graph"));
    let mut session = Session::new(package);
    execute(&mut session, "graph.node.add", &json!({"def": "uniform"})).unwrap();
    let before = session.pkg.clone();
    let history = session.history();
    assert!(execute(&mut session, "graph.createFromSelection", &json!({})).is_err());
    assert_eq!(session.pkg, before);
    assert_eq!(session.history(), history);
}

#[test]
fn saved_dependencies_reopen_without_source_files_in_explorer_and_missing_sources_keep_wires() {
    let directory = std::env::temp_dir().join(format!("materialcraft-linked-roundtrip-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let source_path = directory.join("source.sbs");
    let target_path = directory.join("target.sbs");
    let (source, _) = source();
    let mut session = Session::new(source);
    execute(&mut session, "file.save", &json!({"path": source_path})).unwrap();
    execute(&mut session, "file.newPackage", &json!({"name": "Target"})).unwrap();
    execute(&mut session, "file.new", &json!({"name": "Target", "template": "empty"})).unwrap();
    session.graph_mut().unwrap().format = OutputFormat::F32;
    let instance = execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap();
    let output = execute(&mut session, "graph.node.add", &json!({"def": "output"})).unwrap()["id"].as_u64().unwrap();
    execute(&mut session, "graph.connect", &json!({"from": instance, "fromPort": "color", "to": output})).unwrap();
    execute(&mut session, "file.save", &json!({"path": target_path})).unwrap();
    let saved = std::fs::read_to_string(&target_path).unwrap();

    assert!(saved.contains("filename v=\"source.sbs\""));
    assert!(!saved.contains(&directory.to_string_lossy().to_string()));

    let mut reopened = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut reopened, target_path.to_str().unwrap()).unwrap();

    assert!(reopened.load_warnings.is_empty(), "{:?}", reopened.load_warnings);
    assert_eq!(reopened.open_packages().len(), 2);

    execute(&mut reopened, "graph.open", &json!({"graph": "Target"})).unwrap();
    reopened.graph_mut().unwrap().size = [4; 2];
    reopened.cook();
    let graph = reopened.graph().unwrap();
    let output = graph.nodes.iter().find(|node| node.def == "output").unwrap().id;
    let color = reopened.cooked.image(output, 0).unwrap().get(0, 0, false);

    assert!(color.into_iter().zip([0.25, 0.5, 0.75, 1.0]).all(|(actual, expected)| (actual - expected).abs() < 1e-6));

    std::fs::remove_file(&source_path).unwrap();
    let mut missing = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut missing, target_path.to_str().unwrap()).unwrap();
    execute(&mut missing, "graph.open", &json!({"graph": "Target"})).unwrap();

    assert!(missing.load_warnings.iter().any(|warning| warning.contains("source.sbs")));
    assert_eq!(missing.graph().unwrap().connections.len(), 1);

    let resaved = file_cmds::save_bytes(&missing).unwrap();
    let resaved = formats::sbs::read_sbs(&resaved, "target.sbs", &|_| None).unwrap();

    assert_eq!(resaved.pkg.graph_by_name("Target").unwrap().1.connections.len(), 1);
    assert!(missing.path.is_some());

    std::fs::remove_dir_all(directory).unwrap();
}

fn assert_instance_color(session: &mut Session, instance: NodeId, expected: [f32; 4]) {
    let cooked = session.cook();
    assert_eq!(cooked.nodes[&instance].error, None);
    let actual = cooked.image(instance, 0).unwrap().get(0, 0, false);
    assert!(actual.into_iter().zip(expected).all(|(actual, expected)| (actual - expected).abs() < 1e-6), "{actual:?} != {expected:?}");
}

fn crystal_caller() -> Package {
    use materialcraft_engine::core::{GraphInstance, GraphPort};

    let mut target = Package::new("Caller");
    let mut graph = float_graph("Target");
    graph.size = [4; 2];
    let instance = graph.add_node("graph_instance", [0.; 2]);
    graph.node_mut(instance).unwrap().instance = Some(GraphInstance {
        package: "sbs://crystal_1.sbs".into(),
        graph: "crystal_1".into(),
        inputs: vec![],
        outputs: vec![GraphPort { identifier: "color".into(), type_code: 2 }],
        defaults: Default::default(),
        label: String::new(),
    });
    target.graphs.push(graph);
    target
}

#[test]
fn library_aliases_prefer_the_adjacent_archive_then_xml_per_document() {
    let directory = tempfile::tempdir().unwrap();
    let first = directory.path().join("first");
    let second = directory.path().join("second");
    let caller = crystal_caller();
    let (mut package, value) = source();
    package.graphs[0].name = "crystal_1".into();
    for folder in [&first, &second] {
        std::fs::create_dir(folder).unwrap();
        std::fs::write(folder.join("crystal_1.sbs"), formats::sbs::write_sbs(&package).unwrap()).unwrap();
    }

    let archive_color = [0.8, 0.1, 0.2, 1.0];
    package.graphs[0].node_mut(value).unwrap().params.insert("color".into(), Value::Color(archive_color));
    let archive = |package| formats::project::ProjectFiles::build(package, "package.mcraft", true).unwrap().zip().unwrap();
    std::fs::write(first.join("crystal_1.mcraft"), archive(&package)).unwrap();
    std::fs::write(first.join("caller.sbs"), formats::sbs::write_sbs(&caller).unwrap()).unwrap();
    std::fs::write(second.join("caller.mcraft"), archive(&caller)).unwrap();

    let mut session = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut session, first.join("caller.sbs").to_str().unwrap()).unwrap();
    let first_document = session.document_id;
    let instance = session.graph().unwrap().nodes[0].id;
    assert_instance_color(&mut session, instance, archive_color);

    file_cmds::open_file(&mut session, second.join("caller.mcraft").to_str().unwrap()).unwrap();
    assert_instance_color(&mut session, instance, [0.25, 0.5, 0.75, 1.0]);

    session.activate_document(first_document).unwrap();
    assert_instance_color(&mut session, instance, archive_color);
    session.selection = vec![instance];
    execute(&mut session, "edit.delete", &json!({})).unwrap();
    assert!(session.graph().unwrap().instances().next().is_none());
    session.undo().unwrap();
    assert_instance_color(&mut session, instance, archive_color);
}

#[test]
fn library_aliases_follow_the_new_folder_on_save_as_without_reopening() {
    let directory = tempfile::tempdir().unwrap();
    let local = directory.path().join("local");
    std::fs::create_dir(&local).unwrap();
    let caller = crystal_caller();
    let mut session = Session::new(Package::new("Initial"));
    open(&mut session, &caller, directory.path().join("original.sbs").to_str().unwrap());
    let instance = session.graph().unwrap().nodes[0].id;
    let (mut override_package, _) = source();
    override_package.graphs[0].name = "crystal_1".into();
    std::fs::write(local.join("crystal_1.sbs"), formats::sbs::write_sbs(&override_package).unwrap()).unwrap();

    execute(&mut session, "folder.create", &json!({"name":"Edited"})).unwrap();
    execute(&mut session, "file.saveAs", &json!({"path":local.join("moved.mcraft")})).unwrap();
    assert_instance_color(&mut session, instance, [0.25, 0.5, 0.75, 1.0]);
    session.undo().unwrap();
    assert_instance_color(&mut session, instance, [0.25, 0.5, 0.75, 1.0]);
    session.redo().unwrap();
    assert_instance_color(&mut session, instance, [0.25, 0.5, 0.75, 1.0]);
    execute(&mut session, "file.saveCopyAs", &json!({"path":directory.path().join("copy.sbs")})).unwrap();
    assert_instance_color(&mut session, instance, [0.25, 0.5, 0.75, 1.0]);
    execute(&mut session, "folder.create", &json!({"name":"Second"})).unwrap();
    execute(&mut session, "file.saveAs", &json!({"path":directory.path().join("back.sbs")})).unwrap();
    session.undo().unwrap();
    let link = session.graph().unwrap().instances().next().unwrap();
    assert_eq!(link.package, caller.graphs[0].instances().next().unwrap().package);
    assert!(session.pkg.dependencies[&link.package].graph_by_name(&link.graph).is_some());
}

#[test]
fn library_aliases_stay_linked_in_editable_files_and_publish_one_offline_copy() {
    use materialcraft_engine::{
        core::{Resource, ResourceBytes},
        image::{Image, Kind},
        material_cmds::material_bytes,
    };

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let color = [0.0, 1.0, 0.0, 1.0];
    let pixels = formats::encode(&Image::filled(2, 2, Kind::Color, color), "png", formats::Depth::U8, false).unwrap();
    let mut local = Package::new("Local");
    local.resources.push(Resource::new("Swatch", "swatch.png", ResourceBytes::new(pixels.clone())));
    let mut graph = float_graph("crystal_1");
    graph.size = [4; 2];
    let bitmap = graph.add_node("bitmap", [0.0; 2]);
    graph.node_mut(bitmap).unwrap().params.insert("resource".into(), Value::Text("Swatch".into()));
    let output = graph.add_node("output", [200.0, 0.0]);
    graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text("color".into()));
    graph.connect(bitmap, "output", output, "input").unwrap();
    local.graphs.push(graph);
    let neighbor = root.join("crystal_1.mcraft");
    formats::project::ProjectFiles::build(&local, "crystal_1.mcraft", true).unwrap().write_archive(&neighbor).unwrap();

    let mut caller = crystal_caller();
    let graph = &mut caller.graphs[0];
    let first = graph.nodes[0].id;
    // Two different aliases and a direct file link share one local implementation
    let mut add = |file: &str, y| {
        let mut instance = graph.node(first).unwrap().instance.clone().unwrap();
        instance.package = file.to_owned();
        let id = graph.add_node("graph_instance", [0.0, y]);
        graph.node_mut(id).unwrap().instance = Some(instance);
        id
    };
    let second = add("sbs://nested/crystal_1.sbs", 200.0);
    let direct = add("crystal_1.mcraft", 400.0);
    for (source, name) in [(first, "basecolor"), (second, "emissive"), (direct, "reflection")] {
        let output = graph.add_node("output", [200.0, 0.0]);
        graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text(name.into()));
        graph.connect(source, "color", output, "input").unwrap();
    }

    let original = formats::sbs::write_sbs(&caller).unwrap();
    let mut session = Session::new(Package::new("Initial"));
    file_cmds::open_bytes_scoped(&mut session, &original, root.join("original.sbs").to_str().unwrap(), &|file| {
        (std::path::Path::new(file) == neighbor).then(|| std::fs::read(file).unwrap())
    })
    .unwrap();
    for file in ["editable.mcraft", "editable.sbs"] {
        let path = root.join(file);
        execute(&mut session, "file.saveAs", &json!({"path":path})).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let xml = if file_cmds::is_mcraft(file) {
            let archive = formats::project::unpack(&bytes).unwrap();
            assert_eq!(archive.files.len(), 1, "the source package and its bitmap belong to the neighbor");
            archive.xml().unwrap().to_vec()
        } else {
            bytes
        };
        let saved = formats::sbs::read_sbs(&xml, file, &|_| None).unwrap().pkg;
        assert!(saved.graphs[0].instances().map(|link| &link.package).eq(caller.graphs[0].instances().map(|link| &link.package)));
        session = Session::new(Package::new("Reopened"));
        file_cmds::open_file(&mut session, path.to_str().unwrap()).unwrap();
        assert!(session.load_warnings.is_empty(), "{:?}", session.load_warnings);
        assert_instance_color(&mut session, first, color);
    }

    let bytes = material_bytes(&session, 0).unwrap();
    drop(session);
    directory.close().unwrap();
    let archive = formats::project::unpack(&bytes).unwrap();
    assert_eq!(archive.entry, "source.sbs");
    assert!(archive.files.iter().any(|(name, data)| name.starts_with("resources/") && data.as_slice() == pixels));
    let (package, entry) = formats::material::read_material(&bytes).unwrap();
    assert_eq!(package.graphs.len(), caller.graphs.len() + local.graphs.len());
    let instances: Vec<_> = package.graphs[entry].instances().collect();
    assert_eq!(instances.len(), caller.graphs[0].instances().count());
    assert!(instances.iter().all(|link| link.package.is_empty() && link.graph == instances[0].graph));
    let mut offline = Session::with_library(package, Default::default());
    execute(&mut offline, "graph.open", &json!({"graph": entry})).unwrap();
    for output in offline.graph().unwrap().nodes.iter().filter(|n| n.def == "output").map(|n| n.id).collect::<Vec<_>>() {
        assert_instance_color(&mut offline, output, color);
    }
}

#[test]
fn scoped_library_aliases_use_only_permitted_neighbors_before_the_installed_library() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let caller = root.join("caller.sbs");
    let bytes = formats::sbs::write_sbs(&crystal_caller()).unwrap();
    let (mut package, _) = source();
    package.graphs[0].name = "crystal_1".into();
    let xml = root.join("crystal_1.sbs");
    std::fs::write(&xml, formats::sbs::write_sbs(&package).unwrap()).unwrap();
    std::fs::write(root.join("crystal_1.mcraft"), b"inaccessible").unwrap();
    let open = |allow_xml| {
        let mut session = Session::new(Package::new("Initial"));
        file_cmds::open_bytes_scoped(&mut session, &bytes, caller.to_str().unwrap(), &|path| {
            (allow_xml && std::path::Path::new(path) == xml).then(|| std::fs::read(path).unwrap())
        })
        .unwrap();
        session
    };

    let mut allowed = open(true);
    let instance = allowed.graph().unwrap().nodes[0].id;
    assert_instance_color(&mut allowed, instance, [0.25, 0.5, 0.75, 1.0]);

    let denied = open(false);
    let link = denied.graph().unwrap().instances().next().unwrap();
    assert_eq!(link.package, "sbs://crystal_1.sbs");
    assert!(denied.pkg.dependencies[&link.package].graph_by_name(&link.graph).is_some());
}

#[test]
fn reload_reconnects_a_repaired_graph_and_respects_edits_in_an_open_source() {
    let dir = tempfile::tempdir().unwrap();
    let linked = dir.path().join("source.sbs");
    let caller = dir.path().join("caller.sbs");
    let (mut package, value) = source();
    let mut setup = Session::new(package.clone());
    execute(&mut setup, "file.save", &json!({"path":linked})).unwrap();
    let mut target = Package::new("Caller");
    target.graphs.push(float_graph("Target"));
    open(&mut setup, &target, caller.to_str().unwrap());
    execute(&mut setup, "graph.instance.add", &json!({"document":0, "graph":"Source"})).unwrap();
    execute(&mut setup, "file.save", &json!({})).unwrap();

    let original = std::fs::read(&linked).unwrap();
    package.graphs[0].name = "Other".into();
    std::fs::write(&linked, formats::sbs::write_sbs(&package).unwrap()).unwrap();
    let mut session = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut session, caller.to_str().unwrap()).unwrap();
    let caller_id = session.document_id;
    let instance = session.graph().unwrap().nodes.iter().find(|node| node.instance.is_some()).unwrap().id;

    assert!(session.cook().nodes[&instance].error.is_some());

    std::fs::write(&linked, &original).unwrap();
    execute(&mut session, "file.reload", &json!({})).unwrap();

    assert!(session.load_warnings.is_empty(), "{:?}", session.load_warnings);
    assert_instance_color(&mut session, instance, [0.25, 0.5, 0.75, 1.0]);

    file_cmds::open_file(&mut session, linked.to_str().unwrap()).unwrap();
    let edited = [0.8, 0.2, 0.1, 1.0];
    execute(&mut session, "graph.node.param", &json!({"id":value.0, "param":"color", "value":edited})).unwrap();
    session.activate_document(caller_id).unwrap();
    execute(&mut session, "file.reload", &json!({"discard":true})).unwrap();

    assert_instance_color(&mut session, instance, edited);
    assert_eq!(std::fs::read(linked).unwrap(), original);
}

#[test]
fn moved_sbs_and_graph_reconnect_by_name_and_keep_the_new_paths_on_save() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let old = root.join("original/source.sbs");
    let new = root.join("source.sbs");
    let caller = root.join("caller.sbs");
    std::fs::create_dir(old.parent().unwrap()).unwrap();
    let (mut package, _) = source();
    package.graphs[0].folder = "Old".into();
    let mut setup = Session::new(package.clone());
    execute(&mut setup, "file.save", &json!({"path":old})).unwrap();
    let mut target = Package::new("Caller");
    target.graphs.push(float_graph("Target"));
    open(&mut setup, &target, caller.to_str().unwrap());
    execute(&mut setup, "graph.instance.add", &json!({"document":0,"graph":"Old/Source"})).unwrap();
    execute(&mut setup, "file.save", &json!({})).unwrap();
    let saved = std::fs::read(&caller).unwrap();

    package.graphs[0].folder = "New".into();
    let replacement = String::from_utf8(formats::sbs::write_sbs(&package).unwrap()).unwrap().replacen(formats::sbs::output_format_version(None), "0.1.3", 1);
    std::fs::write(&new, &replacement).unwrap();
    let reopen = || {
        let mut session = Session::new(Package::new("Initial"));
        file_cmds::open_file(&mut session, caller.to_str().unwrap()).unwrap();
        session
    };
    let exact = reopen();

    assert_eq!(exact.graph().unwrap().instances().next().unwrap().graph, "Old/Source");

    std::fs::remove_file(old).unwrap();
    let mut recovered = reopen();

    assert!(recovered.load_warnings.is_empty(), "{:?}", recovered.load_warnings);

    let instance = recovered.graph().unwrap().instances().next().unwrap();
    assert_eq!(instance.graph, "New/Source");
    assert_eq!(std::path::Path::new(&instance.package), new.canonicalize().unwrap());
    assert_eq!(std::fs::read(&caller).unwrap(), saved);

    let id = recovered.graph().unwrap().nodes.iter().find(|n| n.instance.is_some()).unwrap().id;
    assert_instance_color(&mut recovered, id, [0.25, 0.5, 0.75, 1.0]);

    execute(&mut recovered, "file.save", &json!({})).unwrap();
    assert_eq!(std::fs::read_to_string(&new).unwrap(), replacement);

    let saved = std::fs::read_to_string(&caller).unwrap();
    assert!(!saved.contains("original/source.sbs") && saved.contains("New/Source"), "{saved}");

    let reloaded = reopen();
    assert!(reloaded.load_warnings.is_empty());
    assert_eq!(reloaded.graph().unwrap().instances().next().unwrap().graph, "New/Source");

    let converted = new.with_extension("mcraft");
    let archive = formats::project::ProjectFiles::build(&package, "source.mcraft", true).unwrap();
    std::fs::write(&converted, archive.zip().unwrap()).unwrap();
    std::fs::remove_file(&new).unwrap();
    let mut recovered = reopen();

    assert!(recovered.load_warnings.is_empty(), "{:?}", recovered.load_warnings);

    let instance = recovered.graph().unwrap().instances().next().unwrap();
    assert_eq!(std::path::Path::new(&instance.package), converted.canonicalize().unwrap());
    assert_instance_color(&mut recovered, id, [0.25, 0.5, 0.75, 1.0]);
}

#[test]
fn scoped_recovery_requires_a_unique_matching_graph_and_respects_the_original_read() {
    use std::cell::RefCell;

    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let caller = root.join("caller.sbs");
    let old = root.join("previous/source.sbs");
    let new = root.join("source.sbs");
    let (mut package, _) = source();
    package.graphs[0].folder = "Original".into();
    let mut setup = Session::new(package.clone());
    setup.path = Some(old.to_string_lossy().into_owned());
    let mut target = Package::new("Caller");
    target.graphs.push(float_graph("Target"));
    open(&mut setup, &target, caller.to_str().unwrap());

    // Every instance shares the same lookup, including incompatible candidates
    for _ in 0..4 {
        execute(&mut setup, "graph.instance.add", &json!({"document":0,"graph":"Original/Source"})).unwrap();
    }

    let saved = file_cmds::save_bytes(&setup).unwrap();
    let reads = RefCell::new(Vec::new());
    let reopen = |original: Option<&[u8]>, sibling: Option<&[u8]>| {
        reads.borrow_mut().clear();
        let mut session = Session::new(Package::new("Initial"));
        file_cmds::open_bytes_scoped(&mut session, &saved, caller.to_str().unwrap(), &|file| {
            let file = std::path::Path::new(file);
            reads.borrow_mut().push(file.to_path_buf());
            if file == old {
                original.map(<[u8]>::to_vec)
            } else if file == new {
                sibling.map(<[u8]>::to_vec)
            } else {
                assert_eq!(file, new.with_extension("mcraft"));
                None
            }
        })
        .unwrap();
        session
    };

    package.graphs[0].folder = "Moved".into();
    let unique = formats::sbs::write_sbs(&package).unwrap();
    let exact = reopen(Some(&unique), None);

    assert_eq!(exact.graph().unwrap().instances().next().unwrap().graph, "Moved/Source");
    assert_eq!(reads.borrow().as_slice(), std::slice::from_ref(&old));

    let recovered = reopen(None, Some(&unique));
    assert_eq!(recovered.graph().unwrap().instances().next().unwrap().graph, "Moved/Source");
    assert_eq!(reads.borrow().as_slice(), [old.clone(), new.clone()]);
    assert!(recovered.load_warnings.is_empty());

    let invalid = reopen(Some(b"malformed"), Some(&unique));
    assert!(!invalid.load_warnings.is_empty());
    assert_eq!(reads.borrow().as_slice(), std::slice::from_ref(&old));
    assert_eq!(invalid.graph().unwrap().instances().next().unwrap().graph, "Original/Source");

    let mut duplicate = package.graphs[0].clone();
    duplicate.folder = "Another".into();
    package.graphs.push(duplicate);
    let ambiguous = formats::sbs::write_sbs(&package).unwrap();
    package.graphs.truncate(1);
    package.graphs[0].name = "Different".into();
    let wrong = formats::sbs::write_sbs(&package).unwrap();
    let missing_graph = reopen(Some(&wrong), Some(&unique));

    assert!(missing_graph.load_warnings.iter().any(|warning| warning.contains("Original/Source")));
    assert_eq!(reads.borrow().as_slice(), std::slice::from_ref(&old));

    for sibling in [Some(ambiguous.as_slice()), Some(wrong.as_slice()), None] {
        let missing = reopen(None, sibling);

        assert_eq!(reads.borrow().iter().filter(|file| **file == new).count(), 1, "{reads:?}");

        let reference = missing.graph().unwrap().instances().next().unwrap();
        assert_eq!(reference.graph, "Original/Source");
        assert_eq!(std::path::Path::new(&reference.package), old);
        assert!(!missing.load_warnings.is_empty());
        assert!(!missing.pkg.dependencies.contains_key(new.to_str().unwrap()));
    }
}

// Recreate the old private-package layout with a root SBS and a sidecar in the same ZIP
fn legacy_archive(package: &Package) -> formats::project::ProjectFiles {
    let mut project = package.clone();
    let source = project.graphs[0].instances().next().unwrap().package.clone();
    let private = "mcraft://legacy!/source.sbs".to_owned();
    project.dependencies.insert(private.clone(), package.dependencies[&source].clone());
    formats::project::remap_package_references(&mut project, &[(source, private)].into());

    formats::project::ProjectFiles::build(&project, formats::project::SBS_ENTRY, false).unwrap()
}

#[test]
fn reloading_a_caller_replaces_the_graphs_inside_a_linked_archive() {
    let directory = tempfile::tempdir().unwrap();
    let linked = directory.path().join("source.sbs");
    let archive = directory.path().join("middle.mcraft");
    let caller = directory.path().join("caller.sbs");
    let (package, _) = source();
    let mut setup = Session::new(package);
    execute(&mut setup, "file.save", &json!({"path":linked})).unwrap();
    let mut middle = Package::new("Middle");
    middle.graphs.push(float_graph("Paint"));
    let middle_id = open(&mut setup, &middle, archive.to_str().unwrap());
    let id = execute(&mut setup, "graph.instance.add", &json!({"document":0, "graph":"Source"})).unwrap()["id"].clone();
    execute(&mut setup, "graph.node.add", &json!({"def":"output","params":{"identifier":"color"},"connectFrom":{"node":id,"port":"color"}})).unwrap();
    let mut files = legacy_archive(&setup.pkg);
    let good = files.zip().unwrap();
    let member = files.files.keys().find(|name| **name != files.entry).unwrap().clone();
    let (mut wrong, _) = source();
    wrong.graphs[0].name = "Other".into();
    files.files.insert(member, materialcraft_engine::core::ResourceBytes::new(formats::sbs::write_sbs(&wrong).unwrap()));
    std::fs::write(&archive, files.zip().unwrap()).unwrap();

    let mut outer = Package::new("Caller");
    outer.graphs.push(float_graph("Result"));
    open(&mut setup, &outer, caller.to_str().unwrap());
    execute(&mut setup, "graph.instance.add", &json!({"document":middle_id, "graph":"Paint"})).unwrap();
    execute(&mut setup, "file.save", &json!({})).unwrap();
    let mut session = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut session, caller.to_str().unwrap()).unwrap();
    let instance = session.graph().unwrap().instances().next().unwrap();

    assert_eq!(std::path::Path::new(&instance.package), archive.canonicalize().unwrap());

    let node = session.graph().unwrap().nodes[0].id;
    assert!(session.cook().nodes[&node].error.is_some());

    std::fs::write(&archive, good).unwrap();
    execute(&mut session, "file.reload", &json!({})).unwrap();

    assert!(session.load_warnings.is_empty());
    assert_instance_color(&mut session, node, [0.25, 0.5, 0.75, 1.0]);

    let prefix = formats::project::dependency_prefix(archive.canonicalize().unwrap().to_str().unwrap());
    let mut middle = setup.package(middle_id).unwrap().clone();
    let source_path = middle.graphs[0].instances().next().unwrap().package.clone();
    let archive_key = archive.canonicalize().unwrap().to_string_lossy().into_owned();
    let mut obsolete = Vec::new();
    let mut retained_counts = Vec::new();
    for red in [0.1, 0.2, 0.3] {
        let old_member = session.pkg.dependencies[&archive_key].graphs[0].instances().next().unwrap().package.clone();
        obsolete.push((old_member.clone(), std::sync::Arc::downgrade(&session.pkg.dependencies[&old_member])));
        let (mut replacement, color_node) = source();
        let color = [red, 0.5, 0.75, 1.0];
        replacement.graphs[0].node_mut(color_node).unwrap().params.insert("color".into(), Value::Color(color));
        middle.dependencies.insert(source_path.clone(), std::sync::Arc::new(replacement));
        let updated = legacy_archive(&middle);
        std::fs::write(&archive, updated.zip().unwrap()).unwrap();

        execute(&mut session, "file.reload", &json!({})).unwrap();

        assert_instance_color(&mut session, node, color);
        retained_counts.push(session.pkg.dependencies.keys().filter(|path| path.starts_with(&prefix) && !path.ends_with("!/package.sbs")).count());
    }

    assert_eq!(retained_counts, [1, 1, 1], "only the current bundled source should remain after each reload");

    for (path, member) in obsolete {
        assert!(!session.pkg.dependencies.contains_key(&path), "obsolete member {path} survived reload");
        assert!(member.upgrade().is_none(), "obsolete member {path} is still owned");
    }
}

#[test]
fn incomplete_archive_opens_with_a_warning_and_keeps_the_wired_instance_disconnected() {
    let (source, _) = source();
    let mut setup = Session::new(source);
    setup.path = Some("source.sbs".into());
    let mut target = Package::new("Caller");
    target.graphs.push(float_graph("Target"));
    open(&mut setup, &target, "caller.sbs");
    let instance = execute(&mut setup, "graph.instance.add", &json!({"document":0, "graph":"Source"})).unwrap()["id"].as_u64().unwrap();
    let output = execute(&mut setup, "graph.node.add", &json!({"def":"output"})).unwrap()["id"].as_u64().unwrap();
    execute(&mut setup, "graph.connect", &json!({"from":instance, "fromPort":"color", "to":output})).unwrap();

    let mut files = legacy_archive(&setup.pkg);
    let member = files.files.keys().find(|path| **path != files.entry).unwrap().clone();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("caller.mcraft");
    std::fs::write(&path, files.zip().unwrap()).unwrap();
    let mut cached = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut cached, path.to_str().unwrap()).unwrap();

    assert!(cached.load_warnings.is_empty());

    let missing = files.files.remove(&member).unwrap();
    let mut session = Session::new(Package::new("Initial"));
    file_cmds::open_bytes_scoped(&mut session, &files.zip().unwrap(), "caller.mcraft", &|_| panic!("read outside the archive")).unwrap();

    assert!(session.load_warnings.iter().any(|warning| warning.contains(&member)), "{:?}", session.load_warnings);

    let graph = session.graph().unwrap();
    assert_eq!(graph.connections.len(), 1);

    let instance = graph.nodes.iter().find(|node| node.instance.is_some()).unwrap().id;
    assert!(session.cook().nodes[&instance].error.is_some());

    assert_instance_color(&mut cached, instance, [0.25, 0.5, 0.75, 1.0]);

    std::fs::write(&path, files.zip().unwrap()).unwrap();
    let reload = execute(&mut cached, "file.reload", &json!({})).unwrap();

    assert!(!reload["warnings"].as_array().unwrap().is_empty());
    assert!(cached.cook().nodes[&instance].error.is_some(), "reload must discard obsolete archive members");
    assert!(cached.path.is_none(), "a broken archive must not become an in-place save target");

    files.files.insert(member, missing);
    std::fs::write(&path, files.zip().unwrap()).unwrap();
    execute(&mut cached, "file.reload", &json!({})).unwrap();

    assert!(cached.load_warnings.is_empty());
    assert_instance_color(&mut cached, instance, [0.25, 0.5, 0.75, 1.0]);
}

#[test]
fn older_link_loads_quietly_and_is_upgraded_only_when_saved_separately() {
    let directory = tempfile::tempdir().unwrap();
    let linked = directory.path().join("source.sbs");
    let caller = directory.path().join("caller.sbs");
    let (package, value) = source();
    let mut session = Session::new(package);
    execute(&mut session, "graph.exposed.add", &json!({"id": "tint", "bind": {"node": value, "param": "color"}})).unwrap();
    execute(&mut session, "file.save", &json!({"path": linked})).unwrap();
    let mut target = Package::new("Target");
    target.graphs.push(float_graph("Target"));
    open(&mut session, &target, caller.to_str().unwrap());
    session.graph_mut().unwrap().size = [4; 2];
    execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap();
    execute(&mut session, "file.save", &json!({})).unwrap();
    let schema = formats::sbs::output_format_version(None);
    let old = std::fs::read_to_string(&linked).unwrap().replacen(schema, "0.1.3", 1);
    std::fs::write(&linked, &old).unwrap();
    let mut denied = Session::new(Package::new("Initial"));
    file_cmds::open_bytes_scoped(&mut denied, &std::fs::read(&caller).unwrap(), caller.to_str().unwrap(), &|_| None).unwrap();

    assert!(denied.load_warnings.iter().any(|warning| warning.contains("missing or inaccessible dependency")));
    assert!(denied.load_warnings.iter().all(|warning| !warning.contains("0.1.3")));

    let reopen = |file: &std::path::Path| {
        let mut fresh = Session::new(Package::new("Initial"));
        file_cmds::open_file(&mut fresh, file.to_str().unwrap()).unwrap();
        fresh
    };

    let mut loaded = reopen(&caller);

    assert!(loaded.load_warnings.is_empty(), "{:?}", loaded.load_warnings);

    let linked_key = linked.canonicalize().unwrap().to_string_lossy().into_owned();
    assert_eq!(loaded.pkg.dependencies[&linked_key].format_version.as_deref(), Some("0.1.3"));

    let inspection = materialcraft_engine::inspect::session(&loaded, None);
    assert!(!inspection["package"]["warnings"].to_string().contains("0.1.3"));
    assert!(!inspection["log"].to_string().contains("0.1.3"));

    let caller_id = loaded.document_id;
    loaded.activate_document(0).unwrap();

    assert!(loaded.load_warnings.is_empty());
    loaded.activate_document(caller_id).unwrap();
    assert!(loaded.load_warnings.is_empty());
    assert!(!loaded.modified);

    let before = std::fs::read(&caller).unwrap();
    execute(&mut loaded, "file.save", &json!({})).unwrap();

    assert_eq!(std::fs::read_to_string(&linked).unwrap(), old);
    assert_eq!(std::fs::read(&caller).unwrap(), before);
    assert!(loaded.load_warnings.is_empty());

    file_cmds::open_file(&mut loaded, linked.to_str().unwrap()).unwrap();
    execute(&mut loaded, "file.save", &json!({})).unwrap();
    loaded.activate_document(caller_id).unwrap();

    assert!(loaded.load_warnings.is_empty());
    assert!(!loaded.modified);

    execute(&mut loaded, "file.reload", &json!({})).unwrap();
    assert!(loaded.load_warnings.is_empty());

    let mut migrated = reopen(&caller);

    assert_eq!(std::fs::read(&caller).unwrap(), before);
    assert!(migrated.load_warnings.is_empty(), "{:?}", migrated.load_warnings);
    assert_eq!(migrated.pkg.dependencies[&linked_key].format_version.as_deref(), Some(schema));

    let instance = migrated.graph().unwrap().nodes.iter().find(|node| node.def == "graph_instance").unwrap().id;
    let original = [0.25, 0.5, 0.75, 1.0];

    assert_instance_color(&mut migrated, instance, original);

    execute(&mut migrated, "graph.node.param", &json!({"id": instance, "param": "tint", "value": [0.5, 0.25, 0.75, 1.0]})).unwrap();
    assert_instance_color(&mut migrated, instance, [0.5, 0.25, 0.75, 1.0]);

    execute(&mut migrated, "edit.undo", &json!({})).unwrap();
    assert_instance_color(&mut migrated, instance, original);
}

#[test]
fn undo_in_active_and_inactive_documents_preserves_the_saved_schema() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.sbs");
    let schema = formats::sbs::output_format_version(None);
    let (mut package, id) = source();
    package.format_version = Some("0.1.3".into());
    for inactive in [false, true] {
        let mut session = Session::new(package.clone());
        execute(&mut session, "graph.node.param", &json!({"id": id, "param": "color", "value": [0.2, 0.3, 0.4, 1.0]})).unwrap();
        execute(&mut session, "file.save", &json!({"path":file})).unwrap();
        if inactive {
            open(&mut session, &package, dir.path().join("other.sbs").to_str().unwrap());
        }

        assert!(session.undo_document(0).unwrap().is_some());
        assert_eq!(session.package(0).unwrap().format_version.as_deref(), Some(schema));
        assert!(session.redo_document(0).unwrap().is_some());
        assert_eq!(session.package(0).unwrap().format_version.as_deref(), Some(schema));
    }
}

#[test]
fn discarding_a_changed_link_and_replacing_its_dependency_refresh_transitive_sources() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.sbs");
    let second = dir.path().join("second.sbs");
    let middle = dir.path().join("middle.sbs");
    let outer = dir.path().join("outer.sbs");
    let (package, _) = source();
    let mut setup = Session::new(package.clone());
    execute(&mut setup, "file.save", &json!({"path":first})).unwrap();
    for path in [&middle, &outer] {
        let document = setup.document_id;
        open(&mut setup, &package, path.to_str().unwrap());
        execute(&mut setup, "graph.instance.add", &json!({"document":document, "graph":"Source"})).unwrap();
        execute(&mut setup, "file.save", &json!({})).unwrap();
    }
    let old = std::fs::read_to_string(&first).unwrap().replacen(formats::sbs::output_format_version(None), "0.1.3", 1);
    std::fs::write(&first, &old).unwrap();
    std::fs::write(&second, &old).unwrap();

    let mut session = Session::new(package);
    file_cmds::open_file(&mut session, outer.to_str().unwrap()).unwrap();
    let caller = session.document_id;

    assert!(session.load_warnings.is_empty());

    let mid = &session.pkg.dependencies[middle.canonicalize().unwrap().to_str().unwrap()];
    let instance = mid.graphs[0].instances().next().unwrap();

    assert_eq!(std::path::Path::new(&instance.package), first.canonicalize().unwrap());
    assert_eq!(session.pkg.dependencies[&instance.package].format_version.as_deref(), Some("0.1.3"));

    file_cmds::open_file(&mut session, middle.to_str().unwrap()).unwrap();
    let document = session.document_id;
    execute(&mut session, "graph.node.add", &json!({"def":"uniform"})).unwrap();

    // Recover the stale folder relative to the middle package
    let replacement = std::fs::read_to_string(&middle).unwrap().replace("first.sbs", "old/second.sbs");
    std::fs::write(&middle, replacement).unwrap();
    session.activate_document(caller).unwrap();
    execute(&mut session, "package.close", &json!({"document":document, "discard":true})).unwrap();

    assert!(session.load_warnings.is_empty());

    let mid = &session.pkg.dependencies[middle.canonicalize().unwrap().to_str().unwrap()];
    let instance = mid.graphs[0].instances().next().unwrap();

    assert_eq!(std::path::Path::new(&instance.package), second.canonicalize().unwrap());
    assert_eq!(session.pkg.dependencies[&instance.package].format_version.as_deref(), Some("0.1.3"));

    session.activate_document(0).unwrap();
    execute(&mut session, "graph.node.add", &json!({"def":"uniform"})).unwrap();
    execute(&mut session, "file.saveCopyAs", &json!({"path":second})).unwrap();

    assert!(session.path.is_none() && session.modified);

    session.activate_document(caller).unwrap();
    let saved = &session.pkg.dependencies[second.canonicalize().unwrap().to_str().unwrap()];

    assert_eq!(saved.format_version.as_deref(), Some(formats::sbs::output_format_version(None)));
    assert_eq!(std::fs::read_to_string(first).unwrap(), old);
}

#[test]
fn saving_a_copy_refreshes_open_callers_using_the_destination_folder() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let destination = root.join("destination");
    std::fs::create_dir(&destination).unwrap();
    let (mut helper, value) = source();
    helper.graphs[0].name = "crystal_1".into();
    std::fs::write(root.join("crystal_1.sbs"), formats::sbs::write_sbs(&helper).unwrap()).unwrap();
    let destination_color = [0.9, 0.1, 0.2, 1.0];
    helper.graphs[0].node_mut(value).unwrap().params.insert("color".into(), Value::Color(destination_color));
    std::fs::write(destination.join("crystal_1.sbs"), formats::sbs::write_sbs(&helper).unwrap()).unwrap();

    // The caller already uses the destination, but that file has never needed the local helper
    let copy = destination.join("copy.mcraft");
    let (mut previous, _) = source();
    previous.graphs[0].name = "Target".into();
    formats::project::ProjectFiles::build(&previous, "copy.mcraft", true).unwrap().write_archive(&copy).unwrap();
    let mut caller = crystal_caller();
    let link = caller.graphs[0].instances_mut().next().unwrap();
    link.package = "copy.mcraft".into();
    link.graph = "Target".into();
    let mut session = Session::new(Package::new("Initial"));
    let consumer = open(&mut session, &caller, destination.join("caller.sbs").to_str().unwrap());
    let consumer_instance = session.graph().unwrap().nodes[0].id;

    let mut original = crystal_caller();
    let graph = &mut original.graphs[0];
    let instance = graph.nodes[0].id;
    let output = graph.add_node("output", [200.0, 0.0]);
    graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text("color".into()));
    graph.connect(instance, "color", output, "input").unwrap();
    let document = open(&mut session, &original, root.join("original.sbs").to_str().unwrap());
    execute(&mut session, "folder.create", &json!({"name":"Edited"})).unwrap();
    let path = session.path.clone();
    let history = session.history();

    execute(&mut session, "file.saveCopyAs", &json!({"path":copy})).unwrap();

    assert_eq!(session.document_id, document);
    assert_eq!(session.path, path);
    assert_eq!(session.history(), history);
    assert!(session.modified);
    assert_instance_color(&mut session, instance, [0.25, 0.5, 0.75, 1.0]);
    session.activate_document(consumer).unwrap();
    assert_instance_color(&mut session, consumer_instance, destination_color);
}

#[test]
fn saving_a_copy_over_a_closed_link_preserves_the_clean_origin() {
    let dir = tempfile::tempdir().unwrap();
    let linked = dir.path().join("source.sbs");
    let caller = dir.path().join("caller.sbs");
    let (package, _) = source();
    let mut session = Session::new(package);
    execute(&mut session, "file.save", &json!({"path":linked})).unwrap();
    let mut target = Package::new("Caller");
    target.graphs.push(float_graph("Caller"));
    open(&mut session, &target, caller.to_str().unwrap());
    execute(&mut session, "graph.instance.add", &json!({"document":0, "graph":"Source"})).unwrap();
    execute(&mut session, "file.save", &json!({})).unwrap();
    execute(&mut session, "package.close", &json!({"document":0})).unwrap();
    let path = session.path.clone();
    let key = linked.canonicalize().unwrap().to_string_lossy().into_owned();

    assert!(!session.modified);
    assert_eq!(session.pkg.dependencies[&key].graphs[0].name, "Source");

    execute(&mut session, "file.saveCopyAs", &json!({"path":linked})).unwrap();

    assert_eq!(session.pkg.dependencies[&key].graphs[0].name, "Caller");
    assert_eq!(session.path, path);
    assert!(!session.modified);
}

#[test]
fn discarding_a_link_restores_its_saved_contents_without_version_warnings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.sbs");
    let (source, _) = source();
    let mut session = Session::new(source);
    execute(&mut session, "file.save", &json!({"path":file})).unwrap();
    let current = std::fs::read_to_string(&file).unwrap();
    let old = current.replacen(formats::sbs::output_format_version(None), "0.1.3", 1);
    let mut target = Package::new("Target");
    target.graphs.push(float_graph("Target"));
    let mut callers = Vec::new();
    for name in ["first.sbs", "second.sbs"] {
        callers.push(open(&mut session, &target, dir.path().join(name).to_str().unwrap()));
        execute(&mut session, "graph.instance.add", &json!({"document":0, "graph":"Source"})).unwrap();
    }
    let unrelated = open(&mut session, &target, dir.path().join("other.sbs").to_str().unwrap());
    let key = file.canonicalize().unwrap().to_string_lossy().into_owned();
    for (disk, expected) in [(&old, "0.1.3"), (&current, formats::sbs::output_format_version(None))] {
        file_cmds::open_file(&mut session, file.to_str().unwrap()).unwrap();
        let document = session.document_id;
        let value = session.graph().unwrap().nodes.iter().find(|node| node.def == "uniform").unwrap().id;
        execute(&mut session, "graph.node.param", &json!({"id":value, "param":"color", "value":[0.9, 0.3, 0.1, 1.0]})).unwrap();
        session.activate_document(callers[0]).unwrap();
        std::fs::write(&file, disk).unwrap();
        execute(&mut session, "package.close", &json!({"document":document, "discard":true})).unwrap();

        for &caller in &callers {
            session.activate_document(caller).unwrap();
            assert!(session.load_warnings.is_empty());
            assert_eq!(session.pkg.dependencies[&key].format_version.as_deref(), Some(expected));

            let id = session.graph().unwrap().nodes.iter().find(|node| node.instance.is_some()).unwrap().id;
            assert_instance_color(&mut session, id, [0.25, 0.5, 0.75, 1.0]);
        }
        session.activate_document(unrelated).unwrap();

        assert!(session.load_warnings.is_empty());
        assert!(!session.modified);
    }
}

#[test]
fn instance_defaults_follow_current_source_inputs_before_and_after_save() {
    for linked in [false, true] {
        let directory = std::env::temp_dir().join(format!("materialcraft-current-inputs-{}-{linked}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let source_path = directory.join("source.sbs");
        let target_path = directory.join("target.sbs");
        let (package, value) = source();
        let mut session = Session::new(package);
        session.path = Some(source_path.to_string_lossy().into_owned());
        execute(&mut session, "graph.exposed.add", &json!({"id": "tint", "bind": {"node": value, "param": "color"}})).unwrap();
        execute(&mut session, "graph.exposed.set", &json!({"id": "tint", "value": [0.2, 0.3, 0.4, 1.0]})).unwrap();
        let target_document = if linked {
            let mut target = Package::new("Target");
            target.graphs.push(float_graph("Target"));
            open(&mut session, &target, target_path.to_str().unwrap())
        } else {
            execute(&mut session, "file.new", &json!({"name": "Target", "template": "empty"})).unwrap();
            session.graph_mut().unwrap().format = OutputFormat::F32;
            session.document_id
        };
        let target_graph = session.graph;
        let instance = NodeId(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());
        session.graph_mut().unwrap().size = [4; 2];

        for expected in [[0.2, 0.3, 0.4, 1.0], [0.8, 0.6, 0.4, 1.0]] {
            execute(&mut session, "package.activate", &json!({"document": 0})).unwrap();
            session.graph = 0;
            execute(&mut session, "graph.exposed.set", &json!({"id": "tint", "value": expected})).unwrap();
            execute(&mut session, "package.activate", &json!({"document": target_document})).unwrap();
            session.graph = target_graph;
            let cooked = session.cook();

            assert_eq!(cooked.nodes[&instance].error, None);
            assert_eq!(cooked.nodes[&instance].parameters["tint"], Value::Color(expected));

            assert_instance_color(&mut session, instance, expected);
        }

        let source_bytes = formats::sbs::write_sbs(session.open_packages().iter().find(|entry| entry.0 == 0).unwrap().1).unwrap();
        std::fs::write(&source_path, source_bytes).unwrap();
        std::fs::write(&target_path, file_cmds::save_bytes(&session).unwrap()).unwrap();
        let mut reopened = Session::new(Package::new("Initial"));
        file_cmds::open_file(&mut reopened, target_path.to_str().unwrap()).unwrap();

        assert!(reopened.load_warnings.is_empty(), "{:?}", reopened.load_warnings);

        reopened.graph = target_graph;
        reopened.graph_mut().unwrap().size = [4; 2];
        let instance = reopened.graph().unwrap().nodes.iter().find(|node| node.def == "graph_instance").unwrap().id;
        assert_instance_color(&mut reopened, instance, [0.8, 0.6, 0.4, 1.0]);

        execute(&mut reopened, "graph.node.param", &json!({"id": instance, "param": "tint", "value": [0.1, 0.2, 0.3, 1.0]})).unwrap();
        assert_instance_color(&mut reopened, instance, [0.1, 0.2, 0.3, 1.0]);
        execute(&mut reopened, "graph.node.reset", &json!({"id": instance, "param": "tint"})).unwrap();
        assert_instance_color(&mut reopened, instance, [0.8, 0.6, 0.4, 1.0]);
        std::fs::remove_dir_all(directory).unwrap();
    }
}

#[test]
fn instance_constant_capture_uses_the_current_source_input_without_a_prior_cook() {
    let (package, value) = source();
    let mut session = Session::new(package);
    execute(&mut session, "graph.exposed.add", &json!({"id": "tint", "bind": {"node": value, "param": "color"}})).unwrap();
    execute(&mut session, "graph.exposed.set", &json!({"id": "tint", "value": [0.8, 0.6, 0.4, 1.0]})).unwrap();
    execute(&mut session, "file.new", &json!({"name": "Target", "template": "empty"})).unwrap();
    let instance = NodeId(execute(&mut session, "graph.instance.add", &json!({"document": 0, "graph": "Source"})).unwrap()["id"].as_u64().unwrap());

    let info = execute(&mut session, "graph.node.parameterInfo", &json!({"id": instance, "param": "tint"})).unwrap();
    assert_eq!(info["value"], json!(Value::Color([0.8, 0.6, 0.4, 1.0])));
    execute(&mut session, "graph.node.function", &json!({"id": instance, "param": "tint", "mode": "constant"})).unwrap();
    session.graph = 0;
    execute(&mut session, "graph.exposed.set", &json!({"id": "tint", "value": [0.0, 0.0, 0.0, 1.0]})).unwrap();
    session.graph = 1;
    session.graph_mut().unwrap().size = [4; 2];

    assert_instance_color(&mut session, instance, [0.8, 0.6, 0.4, 1.0]);
}

fn linked_archive(directory: &std::path::Path) -> (Session, NodeId) {
    let archive = directory.join("middle.mcraft");
    let caller = directory.join("caller.sbs");
    let (package, _) = source();
    let mut setup = Session::new(package);
    execute(&mut setup, "file.save", &json!({"path":directory.join("source.sbs")})).unwrap();

    let mut middle = Package::new("Middle");
    middle.graphs.push(float_graph("Paint"));
    let middle_id = open(&mut setup, &middle, directory.join("middle.sbs").to_str().unwrap());
    let id = execute(&mut setup, "graph.instance.add", &json!({"document":0, "graph":"Source"})).unwrap()["id"].clone();
    execute(&mut setup, "graph.node.add", &json!({"def":"output","params":{"identifier":"color"},"connectFrom":{"node":id,"port":"color"}})).unwrap();
    execute(&mut setup, "file.save", &json!({})).unwrap();
    execute(&mut setup, "file.save", &json!({"path":archive})).unwrap();
    std::fs::write(&archive, legacy_archive(&setup.pkg).zip().unwrap()).unwrap();

    let mut outer = Package::new("Caller");
    outer.graphs.push(float_graph("Result"));
    open(&mut setup, &outer, caller.to_str().unwrap());
    execute(&mut setup, "graph.instance.add", &json!({"document":middle_id, "graph":"Paint"})).unwrap();
    execute(&mut setup, "file.save", &json!({})).unwrap();

    let mut session = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut session, caller.to_str().unwrap()).unwrap();
    let node = session.graph().unwrap().nodes[0].id;

    assert_instance_color(&mut session, node, [0.25, 0.5, 0.75, 1.0]);

    (session, node)
}

#[test]
fn undo_after_migrating_a_legacy_archive_preserves_its_helpers() {
    for delete_before_save in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("middle.mcraft");
        drop(linked_archive(directory.path()));
        let mut session = Session::new(Package::new("Initial"));
        file_cmds::open_file(&mut session, path.to_str().unwrap()).unwrap();
        let instance = session.graph().unwrap().nodes.iter().find(|node| node.instance.is_some()).unwrap().id;
        let reference = |session: &Session| session.graph().unwrap().instances().next().unwrap().package.clone();
        assert!(reference(&session).starts_with("mcraft://"));
        if delete_before_save {
            session
                .edit("Remove the helper", |session| {
                    session.pkg.graphs[0] = float_graph("Paint");
                    Ok(())
                })
                .unwrap();
        } else {
            execute(&mut session, "folder.create", &json!({"name":"Edited"})).unwrap();
        }

        execute(&mut session, "file.save", &json!({})).unwrap();
        let committed = (!delete_before_save).then(|| reference(&session));
        session.undo().unwrap();
        assert!(session.modified);
        if let Some(committed) = committed {
            assert!(std::path::Path::new(&committed).is_file());
            assert_eq!(reference(&session), committed);
        }
        assert_instance_color(&mut session, instance, [0.25, 0.5, 0.75, 1.0]);
        session.redo().unwrap();
        assert!(!session.modified);
        session.undo().unwrap();
        execute(&mut session, "file.save", &json!({})).unwrap();
        let mut reopened = Session::new(Package::new("Initial"));
        file_cmds::open_file(&mut reopened, path.to_str().unwrap()).unwrap();
        assert!(std::path::Path::new(&reference(&reopened)).is_file());
        assert_instance_color(&mut reopened, instance, [0.25, 0.5, 0.75, 1.0]);
    }
}

#[test]
fn archive_discard_reloads_a_replaced_member_with_the_same_name() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("middle.mcraft");
    let (mut session, node) = linked_archive(directory.path());
    let caller = session.document_id;
    file_cmds::open_file(&mut session, archive.to_str().unwrap()).unwrap();
    let document = session.document_id;
    let old_member = &session.graph().unwrap().instances().next().unwrap().package;
    let old = std::sync::Arc::downgrade(&session.pkg.dependencies[old_member]);
    execute(&mut session, "graph.node.add", &json!({"def":"uniform"})).unwrap();

    let mut files = formats::project::unpack(&std::fs::read(&archive).unwrap()).unwrap();
    let member = files.files.keys().find(|name| **name != files.entry).unwrap().clone();
    let (mut replacement, value) = source();
    let color = [0.8, 0.1, 0.3, 1.0];
    replacement.graphs[0].node_mut(value).unwrap().params.insert("color".into(), Value::Color(color));
    files.files.insert(member, materialcraft_engine::core::ResourceBytes::new(formats::sbs::write_sbs(&replacement).unwrap()));
    std::fs::write(&archive, files.zip().unwrap()).unwrap();

    session.activate_document(caller).unwrap();
    execute(&mut session, "package.close", &json!({"document":document, "discard":true})).unwrap();

    assert_instance_color(&mut session, node, color);
    assert!(old.upgrade().is_none());
}

#[test]
fn archive_copy_tracks_live_source_edits_and_reopens_the_saved_color() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("middle.mcraft");
    let (mut session, node) = linked_archive(directory.path());
    let caller = session.document_id;
    file_cmds::open_file(&mut session, directory.path().join("middle.sbs").to_str().unwrap()).unwrap();
    let middle = session.document_id;
    file_cmds::open_file(&mut session, directory.path().join("source.sbs").to_str().unwrap()).unwrap();
    let source = session.document_id;
    let value = session.graph().unwrap().nodes.iter().find(|node| node.def == "uniform").unwrap().id;
    let saved = [0.7, 0.1, 0.4, 1.0];
    execute(&mut session, "graph.node.param", &json!({"id":value, "param":"color", "value":saved})).unwrap();
    execute(&mut session, "file.save", &json!({})).unwrap();

    session.activate_document(middle).unwrap();
    execute(&mut session, "file.saveCopyAs", &json!({"path":archive})).unwrap();
    let files = formats::project::unpack(&std::fs::read(&archive).unwrap()).unwrap();
    assert_eq!(files.files.len(), 1, "a linked source stays outside the archive");
    assert!(std::str::from_utf8(files.xml().unwrap()).unwrap().contains(r#"<filename v="source.sbs""#));
    session.activate_document(caller).unwrap();

    assert!(session.modified);

    execute(&mut session, "file.save", &json!({})).unwrap();

    session.activate_document(middle).unwrap();
    execute(&mut session, "file.saveCopyAs", &json!({"path":archive})).unwrap();
    session.activate_document(caller).unwrap();

    assert!(!session.modified);

    session.activate_document(source).unwrap();
    let edited = [0.9, 0.4, 0.2, 1.0];
    execute(&mut session, "graph.node.param", &json!({"id":value, "param":"color", "value":edited})).unwrap();

    let mut reopened = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut reopened, directory.path().join("caller.sbs").to_str().unwrap()).unwrap();

    assert_instance_color(&mut reopened, node, saved);

    session.activate_document(caller).unwrap();
    assert_instance_color(&mut session, node, edited);
    execute(&mut session, "package.close", &json!({"document": source, "discard":true})).unwrap();
    assert_instance_color(&mut session, node, saved);
}

#[test]
fn archive_open_rejected_at_the_document_limit_preserves_live_links() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("middle.mcraft");
    let (mut session, node) = linked_archive(directory.path());
    let caller = session.document_id;
    let replacement = formats::project::ProjectFiles::build(&source().0, "middle.mcraft", true).unwrap();
    std::fs::write(&archive, replacement.zip().unwrap()).unwrap();
    while session.open_packages().len() < 64 {
        execute(&mut session, "file.newPackage", &json!({})).unwrap();
    }

    let error = file_cmds::open_file(&mut session, archive.to_str().unwrap()).unwrap_err();
    assert!(error.to_string().contains("at most 64"));

    session.activate_document(caller).unwrap();

    assert_instance_color(&mut session, node, [0.25, 0.5, 0.75, 1.0]);
}

#[test]
fn damaged_closed_archive_reopens_for_recovery_without_changing_live_callers() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("middle.mcraft");
    let (mut session, node) = linked_archive(directory.path());
    let caller = session.document_id;
    let mut files = formats::project::unpack(&std::fs::read(&archive).unwrap()).unwrap();
    let member = files.files.keys().find(|name| **name != files.entry).unwrap().clone();
    let original = files.files.remove(&member).unwrap();
    std::fs::write(&archive, files.zip().unwrap()).unwrap();

    file_cmds::open_file(&mut session, archive.to_str().unwrap()).unwrap();

    let recovered = session.document_id;
    let instance = session.graph().unwrap().nodes.iter().find(|node| node.instance.is_some()).unwrap().id;
    assert!(session.path.is_none());
    assert!(session.load_warnings.iter().any(|warning| warning.contains(&member)));
    assert!(session.cook().nodes[&instance].error.is_some());

    session.activate_document(caller).unwrap();
    assert_instance_color(&mut session, node, [0.25, 0.5, 0.75, 1.0]);

    session.activate_document(recovered).unwrap();
    execute(&mut session, "file.reload", &json!({})).unwrap();
    assert!(session.cook().nodes[&instance].error.is_some());
    session.activate_document(caller).unwrap();
    assert_instance_color(&mut session, node, [0.25, 0.5, 0.75, 1.0]);

    files.files.insert(member, original);
    std::fs::write(&archive, files.zip().unwrap()).unwrap();
    session.activate_document(recovered).unwrap();
    execute(&mut session, "file.reload", &json!({})).unwrap();
    assert!(session.path.is_some());
    assert_instance_color(&mut session, instance, [0.25, 0.5, 0.75, 1.0]);
}

#[test]
fn recovered_archive_members_do_not_replace_working_cached_members() {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("middle.mcraft");
    let (mut session, node) = linked_archive(directory.path());
    let caller = session.document_id;
    let archive_key = archive.canonicalize().unwrap().to_string_lossy().into_owned();
    let original_member = session.pkg.dependencies[&archive_key].graphs[0].instances().next().unwrap().package.clone();
    let original = std::sync::Arc::downgrade(&session.pkg.dependencies[&original_member]);
    let mut files = formats::project::unpack(&std::fs::read(&archive).unwrap()).unwrap();
    let member = files.files.keys().find(|name| **name != files.entry).unwrap().clone();
    let (mut replacement, value) = source();
    let recovered_color = [0.8, 0.1, 0.3, 1.0];
    replacement.graphs[0].node_mut(value).unwrap().params.insert("color".into(), Value::Color(recovered_color));
    files.files.insert(member, materialcraft_engine::core::ResourceBytes::new(formats::sbs::write_sbs(&replacement).unwrap()));
    let mut root = formats::sbs::read_sbs(files.xml().unwrap(), &files.entry, &|_| None).unwrap().pkg;
    let mut broken = root.graphs[0].clone();
    broken.name = "Broken".into();
    broken.instances_mut().next().unwrap().package = "absent.sbs".into();
    root.graphs.push(broken);
    files.files.insert(files.entry.clone(), materialcraft_engine::core::ResourceBytes::new(formats::sbs::write_sbs(&root).unwrap()));
    std::fs::write(&archive, files.zip().unwrap()).unwrap();

    let mut recovered_member = None;
    for _ in 0..3 {
        file_cmds::open_file(&mut session, archive.to_str().unwrap()).unwrap();
        let recovered = session.document_id;
        let instance = session.graph().unwrap().nodes.iter().find(|node| node.instance.is_some()).unwrap().id;
        let key = session.graph().unwrap().instances().next().unwrap().package.clone();

        assert!(session.path.is_none());
        assert!(session.load_warnings.iter().any(|warning| warning.contains("absent.sbs")));
        assert_instance_color(&mut session, instance, recovered_color);
        if let Some(previous) = &recovered_member {
            assert_eq!(&key, previous);
        }
        recovered_member = Some(key);

        session.activate_document(caller).unwrap();
        assert_instance_color(&mut session, node, [0.25, 0.5, 0.75, 1.0]);
        execute(&mut session, "package.close", &json!({"document":recovered,"discard":true})).unwrap();
    }

    assert!(original.upgrade().is_some());
    let recovered = std::sync::Arc::downgrade(&session.pkg.dependencies[&recovered_member.unwrap()]);
    execute(&mut session, "package.closeAll", &json!({"discard":true})).unwrap();

    assert!(original.upgrade().is_none());
    assert!(recovered.upgrade().is_none());
}

fn native_sbs_save_keeps_committed_sidecar_links(command: &str) {
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("middle.mcraft");
    let destination = directory.path().join("middle.sbs");
    let caller_path = directory.path().join("native-caller.sbs");
    drop(linked_archive(directory.path()));
    let mut session = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut session, destination.to_str().unwrap()).unwrap();
    let destination_document = session.document_id;
    let mut caller = Package::new("Caller");
    caller.graphs.push(float_graph("Result"));
    let caller_document = open(&mut session, &caller, caller_path.to_str().unwrap());
    let node = NodeId(execute(&mut session, "graph.instance.add", &json!({"document":destination_document,"graph":"Paint"})).unwrap()["id"].as_u64().unwrap());
    execute(&mut session, "file.save", &json!({})).unwrap();
    execute(&mut session, "package.close", &json!({"document":destination_document})).unwrap();
    file_cmds::open_file(&mut session, archive.to_str().unwrap()).unwrap();
    let author = session.document_id;
    let previous_path = session.path.clone();
    let previous_graphs = session.pkg.graphs.clone();
    let previous_modified = session.modified;
    let previous_history = session.history();
    let destination_key = destination.canonicalize().unwrap().to_string_lossy().into_owned();
    let previous_link = session.pkg.dependencies[&destination_key].clone();
    let previous_xml = std::fs::read(&destination).unwrap();
    let files = file_cmds::save_files_at(&session, &destination_key).unwrap();
    let sidecar = files.files.keys().find(|name| **name != files.entry && name.ends_with(".sbs")).unwrap();
    let conflict = directory.path().join(sidecar);
    std::fs::create_dir_all(conflict.parent().unwrap()).unwrap();
    std::fs::write(&conflict, b"different sidecar contents").unwrap();
    drop(files);

    assert!(execute(&mut session, command, &json!({"path":destination})).is_err());
    assert_eq!(session.path, previous_path);
    assert_eq!(session.pkg.graphs, previous_graphs);
    assert_eq!(session.modified, previous_modified);
    assert_eq!(session.history(), previous_history);
    assert!(std::sync::Arc::ptr_eq(&session.pkg.dependencies[&destination_key], &previous_link));
    assert_eq!(std::fs::read(&destination).unwrap(), previous_xml);

    std::fs::remove_file(conflict).unwrap();
    drop(previous_link);

    execute(&mut session, command, &json!({"path":destination})).unwrap();
    let saved_reference = session.pkg.dependencies[&destination_key].graphs[0].instances().next().unwrap().package.clone();

    if command == "file.saveCopyAs" {
        assert_eq!(session.path, previous_path);
        assert_eq!(session.pkg.graphs, previous_graphs);
        assert_eq!(session.modified, previous_modified);
        assert_eq!(session.history(), previous_history);
    } else {
        assert_eq!(session.path.as_deref(), destination.canonicalize().unwrap().to_str());
        assert_eq!(session.graph().unwrap().instances().next().unwrap().package, saved_reference);
    }

    session.activate_document(caller_document).unwrap();
    execute(&mut session, "file.save", &json!({})).unwrap();
    session.activate_document(author).unwrap();
    let parameters = if command == "file.saveCopyAs" { json!({"path":destination}) } else { json!({}) };
    execute(&mut session, if command == "file.saveCopyAs" { command } else { "file.save" }, &parameters).unwrap();
    session.activate_document(caller_document).unwrap();
    assert!(!session.modified);

    if command == "file.saveCopyAs" {
        execute(&mut session, "package.close", &json!({"document":author})).unwrap();
    }

    let mut files = formats::project::unpack(&std::fs::read(&archive).unwrap()).unwrap();
    let member = files.files.keys().find(|name| **name != files.entry).unwrap().clone();
    let (mut replacement, value) = source();
    replacement.graphs[0].node_mut(value).unwrap().params.insert("color".into(), Value::Color([0.8, 0.1, 0.3, 1.0]));
    files.files.insert(member, materialcraft_engine::core::ResourceBytes::new(formats::sbs::write_sbs(&replacement).unwrap()));
    std::fs::write(&archive, files.zip().unwrap()).unwrap();
    file_cmds::open_file(&mut session, archive.to_str().unwrap()).unwrap();

    let mut reopened = Session::new(Package::new("Initial"));
    file_cmds::open_file(&mut reopened, caller_path.to_str().unwrap()).unwrap();
    assert_instance_color(&mut reopened, node, [0.25, 0.5, 0.75, 1.0]);

    session.activate_document(caller_document).unwrap();
    assert_instance_color(&mut session, node, [0.25, 0.5, 0.75, 1.0]);
    assert!(std::path::Path::new(&saved_reference).is_file());
}

#[test]
fn native_save_publishes_committed_sidecars() {
    native_sbs_save_keeps_committed_sidecar_links("file.save");
}

#[test]
fn native_save_as_publishes_committed_sidecars() {
    native_sbs_save_keeps_committed_sidecar_links("file.saveAs");
}

#[test]
fn native_save_copy_publishes_committed_sidecars() {
    native_sbs_save_keeps_committed_sidecar_links("file.saveCopyAs");
}
