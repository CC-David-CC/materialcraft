use materialcraft_engine::{Session, core::Package, execute, file_cmds, formats, inspect};
use serde_json::json;

#[test]
fn closing_the_last_package_leaves_no_document_and_opening_does_not_restore_it() {
    let mut session = Session::new(Package::new("Untitled package"));
    let closed = session.document_id;
    execute(&mut session, "package.close", &json!({})).unwrap();

    assert!(session.open_packages().is_empty());
    assert!(inspect::session(&session, None)["package"].is_null());
    assert!(session.package(closed).is_err());
    assert!(execute(&mut session, "package.activate", &json!({"document": closed})).is_err());
    assert!(file_cmds::save_bytes(&session).is_err());
    assert!(execute(&mut session, "folder.create", &json!({"name": "Hidden"})).is_err());
    assert!(execute(&mut session, "file.new", &json!({"template": "invalid"})).is_err());
    assert!(session.open_packages().is_empty());

    let bytes = formats::sbs::write_sbs(&Package::new("Reopened")).unwrap();
    file_cmds::open_bytes(&mut session, &bytes, Some("reopened.sbs".into())).unwrap();

    assert_eq!(session.open_packages().len(), 1);
    assert_ne!(session.document_id, closed);
    assert_eq!(session.pkg.name, "Reopened");

    execute(&mut session, "package.closeAll", &json!({})).unwrap();

    assert!(session.open_packages().is_empty());

    execute(&mut session, "file.new", &json!({"template": "empty", "name": "New graph"})).unwrap();

    assert_eq!(session.open_packages().len(), 1);
    assert_eq!(session.graph().unwrap().name, "New graph");
    assert!(execute(&mut session, "package.close", &json!({})).is_err());

    execute(&mut session, "package.close", &json!({"discard": true})).unwrap();

    assert!(session.open_packages().is_empty());
    assert!(!session.can_undo());

    execute(&mut session, "file.newPackage", &json!({})).unwrap();

    assert_eq!(session.open_packages().len(), 1);
}

#[test]
fn closing_all_packages_checks_edits_and_leaves_no_placeholder() {
    let mut session = materialcraft_engine::new_session();
    execute(&mut session, "graph.node.add", &json!({"def": "uniform"})).unwrap();
    execute(&mut session, "file.newPackage", &json!({"name": "Second"})).unwrap();

    assert!(execute(&mut session, "package.closeAll", &json!({})).is_err());
    assert_eq!(session.open_packages().len(), 2);

    execute(&mut session, "package.closeAll", &json!({"discard": true})).unwrap();

    assert!(session.open_packages().is_empty());
    assert!(session.graph().is_err());
    assert!(!session.can_undo());
    assert!(!session.modified);

    execute(&mut session, "package.closeAll", &json!({})).unwrap();

    assert!(session.open_packages().is_empty());
}

#[test]
fn opening_another_package_preserves_edits_selection_and_undo() {
    let mut session = Session::new(Package::new("First"));
    execute(&mut session, "file.new", &json!({"template": "empty", "name": "Source"})).unwrap();
    let added = execute(&mut session, "graph.node.add", &json!({"def": "uniform"})).unwrap();
    let history = session.history();
    let selection = session.selection.clone();
    let original = file_cmds::save_bytes(&session).unwrap();
    let bytes = formats::sbs::write_sbs(&Package::new("Second")).unwrap();

    file_cmds::open_bytes(&mut session, &bytes, Some("second.sbs".into())).unwrap();

    assert_eq!(inspect::session(&session, None)["documents"].as_array().unwrap().len(), 2);
    execute(&mut session, "package.activate", &json!({"document": 0})).unwrap();
    // Other open packages extend the runtime dependency registry without editing this document
    assert_eq!(file_cmds::save_bytes(&session).unwrap(), original);
    assert_eq!(session.selection, selection);
    assert_eq!(session.history(), history);
    assert!(session.modified);

    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert!(session.graph().unwrap().nodes.iter().all(|node| node.id.0 != added["id"].as_u64().unwrap()));
}

#[test]
fn saving_a_new_file_preserves_its_identity_across_path_aliases() {
    let directory = std::env::temp_dir().join(format!("materialcraft-save-identity-{}", std::process::id()));
    let files = directory.join("files");
    std::fs::create_dir_all(&files).unwrap();
    // Unix aliases exercise the same mismatch as Windows short paths and canonical prefixes
    #[cfg(unix)]
    let requested = {
        let alias = directory.join("alias");
        std::os::unix::fs::symlink(&files, &alias).unwrap();
        alias.join("source.sbs")
    };
    #[cfg(not(unix))]
    let requested = files.join("source.sbs");

    let mut session = Session::new(Package::new("Source"));
    execute(&mut session, "file.new", &json!({"template": "empty", "name": "Source"})).unwrap();
    let saved = execute(&mut session, "file.save", &json!({"path": requested})).unwrap();
    let canonical = requested.canonicalize().unwrap();
    assert_eq!(saved["path"], json!(canonical));
    assert_eq!(session.path.as_deref(), canonical.to_str());

    let document = session.document_id;
    execute(&mut session, "graph.node.add", &json!({"def": "uniform"})).unwrap();
    let edited = session.pkg.clone();
    let history = session.history();
    for path in [&requested, &canonical] {
        file_cmds::open_file(&mut session, path.to_str().unwrap()).unwrap();
        assert_eq!(session.document_id, document);
        assert_eq!(session.open_packages().len(), 1);
        assert_eq!(session.pkg, edited);
        assert_eq!(session.history(), history);
        assert!(session.modified);
        assert_eq!(session.path.as_deref(), canonical.to_str());
    }
    assert_eq!(execute(&mut session, "file.save", &json!({})).unwrap()["path"], saved["path"]);

    execute(&mut session, "file.newPackage", &json!({"name": "Other"})).unwrap();
    let bytes = std::fs::read(&canonical).unwrap();
    for path in [&requested, &canonical] {
        let error = execute(&mut session, "file.saveAs", &json!({"path": path})).unwrap_err();
        assert!(error.to_string().contains("another open package already uses this file"));
        assert_eq!(std::fs::read(&canonical).unwrap(), bytes);
    }
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn undo_and_redo_use_the_latest_save_point_even_in_a_background_package() {
    let folder = tempfile::tempdir().unwrap();
    for background in [false, true] {
        let mut session = Session::new(Package::new("Original"));
        let id = session.document_id;
        execute(&mut session, "folder.create", &json!({"name": "Edited"})).unwrap();
        execute(&mut session, "file.save", &json!({"path": folder.path().join("state.mcraft")})).unwrap();
        let saved = session.pkg.clone();
        if background {
            execute(&mut session, "file.newPackage", &json!({"name": "Other"})).unwrap();
        }

        session.undo_document(id).unwrap().unwrap();
        assert_ne!(session.package(id).unwrap(), &saved);
        assert!(session.open_packages().iter().any(|entry| entry.0 == id && entry.3));
        if !background {
            assert_eq!(session.saved_package(), Some(&saved));
        }
        assert!(execute(&mut session, "package.close", &json!({"document": id})).is_err());
        session.redo_document(id).unwrap().unwrap();
        assert_eq!(session.package(id).unwrap(), &saved);
        assert!(session.open_packages().iter().any(|entry| entry.0 == id && !entry.3));

        session.undo_document(id).unwrap().unwrap();
        session.activate_document(id).unwrap();
        execute(&mut session, "file.save", &json!({})).unwrap();
        session.redo_document(id).unwrap().unwrap();
        assert!(session.modified, "the old saved state on the redo stack is now an unsaved edit");
    }
}

#[test]
fn save_all_writes_every_modified_package_with_a_file_and_lists_the_rest() {
    let folder = std::env::temp_dir().join(format!("materialcraft-save-all-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let first_path = folder.join("first.sbs");
    let saved_path = folder.canonicalize().unwrap().join("first.sbs");
    let second_path = folder.join("second.sbs");

    let mut session = Session::new(Package::new("First"));
    execute(&mut session, "file.save", &json!({"path": first_path.to_str().unwrap()})).unwrap();
    execute(&mut session, "file.new", &json!({"template": "empty"})).unwrap();
    let first = session.document_id;

    execute(&mut session, "file.newPackage", &json!({"name": "Second"})).unwrap();
    execute(&mut session, "file.save", &json!({"path": second_path.to_str().unwrap()})).unwrap();
    let unchanged = std::fs::metadata(&second_path).unwrap().modified().unwrap();

    execute(&mut session, "file.newPackage", &json!({"name": "Unsaved"})).unwrap();
    execute(&mut session, "graph.node.add", &json!({"def": "uniform"})).unwrap();
    let active = session.document_id;

    let reply = execute(&mut session, "file.saveAll", &json!({})).unwrap();

    assert_eq!(reply["saved"], json!([saved_path.to_str().unwrap()]));
    assert_eq!(reply["withoutFile"], json!(["Unsaved"]));
    assert_eq!(reply["failed"], json!([]));
    assert_eq!(session.document_id, active, "the package that was active stays active");
    assert!(session.open_packages().iter().any(|entry| entry.0 == first && !entry.3), "the first package is saved");
    assert!(session.open_packages().iter().any(|entry| entry.0 == active && entry.3), "the package without a file keeps its edits");
    assert_eq!(std::fs::metadata(&second_path).unwrap().modified().unwrap(), unchanged, "an unmodified package is not written again");

    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_new_graph_can_start_its_own_package_and_take_any_size() {
    let mut session = Session::new(Package::new("Existing"));
    let existing = session.document_id;

    let reply = execute(&mut session, "file.new", &json!({"template": "pbr", "name": "Tall", "size": 512, "height": 2048, "newPackage": true})).unwrap();

    assert_eq!(reply["name"], "Tall");
    assert_ne!(session.document_id, existing);
    assert_eq!(session.open_packages().len(), 2);
    assert_eq!(session.graph().unwrap().size, [9, 11]);

    // A refused request opens nothing
    assert!(execute(&mut session, "file.new", &json!({"template": "invalid", "newPackage": true})).is_err());
    assert!(execute(&mut session, "file.new", &json!({"folder": "Missing", "newPackage": true})).is_err());
    assert_eq!(session.open_packages().len(), 2);
}

#[test]
fn a_refused_graph_leaves_the_active_package_unchanged() {
    let mut session = Session::new(Package::new("First"));
    let destination = session.document_id;
    execute(&mut session, "file.newPackage", &json!({"name": "Second"})).unwrap();
    let original = session.document_id;

    let refused = execute(&mut session, "file.new", &json!({"document": destination, "template": "invalid"}));

    assert!(refused.is_err());
    assert_eq!(session.document_id, original);
    assert!(session.package(destination).unwrap().graphs.is_empty());

    execute(&mut session, "file.new", &json!({"document": destination, "template": "empty", "name": "New graph"})).unwrap();

    assert_eq!(session.document_id, destination);
    assert_eq!(session.graph().unwrap().name, "New graph");
}

#[test]
fn a_new_package_resolves_reserved_graph_names() {
    for new_package in [true, false] {
        let mut session = Session::new(Package::new("Existing"));
        let original = session.document_id;
        if !new_package {
            execute(&mut session, "package.close", &json!({})).unwrap();
            assert!(session.open_packages().is_empty());
        }

        let mut parameters = json!({"template": "empty", "name": "Resources"});
        if new_package {
            parameters["newPackage"] = json!(true);
        }
        let reply = execute(&mut session, "file.new", &parameters).unwrap();

        assert_eq!(reply["name"], "Resources_1", "newPackage: {new_package}");
        assert_eq!(session.graph().unwrap().name, "Resources_1");
        assert!(session.pkg.folder_paths().contains("Resources"));
        assert_ne!(session.document_id, original);
        assert_eq!(session.open_packages().len(), if new_package { 2 } else { 1 });
    }
}

/// Guards autosave (review on #347): an edit made while a package is inactive changes the revision it has once active
/// again, so a backup recorded for its old revision does not hide the edit.
#[test]
fn an_inactive_edit_advances_the_revision_seen_after_activation() {
    let mut session = materialcraft_engine::new_session();
    let first = session.document_id;
    execute(&mut session, "file.newPackage", &json!({"name": "Second"})).unwrap();
    let second = session.document_id;
    execute(&mut session, "package.activate", &json!({"document": first})).unwrap();
    // The revision a backup of the first package would hold.
    let before = session.revision();
    execute(&mut session, "package.activate", &json!({"document": second})).unwrap();
    execute(&mut session, "graph.size", &json!({"document": first, "width": 32})).unwrap();
    execute(&mut session, "package.activate", &json!({"document": first})).unwrap();
    assert_ne!(session.revision(), before, "the inactive edit is a new revision");
}

#[test]
fn bundled_graphs_keep_their_original_file_until_saved_elsewhere() {
    // Model an installed copy without touching any shipped packages
    let assets = std::env::current_exe().unwrap().with_file_name("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let bundled = tempfile::tempdir_in(assets).unwrap();
    let original = bundled.path().join("source.sbs");
    let bytes = file_cmds::save_bytes(&materialcraft_engine::new_session()).unwrap();
    std::fs::write(&original, &bytes).unwrap();
    let mut session = Session::new(Package::new("User"));
    file_cmds::open_file(&mut session, original.to_str().unwrap()).unwrap();
    execute(&mut session, "graph.rename", &json!({"name": "Edited"})).unwrap();
    let history = session.history();
    let path = session.path.clone();

    let error = execute(&mut session, "file.save", &json!({})).unwrap_err();
    assert!(error.to_string().contains("read-only"));
    let reply = execute(&mut session, "file.saveAll", &json!({})).unwrap();
    assert_eq!(reply["withoutFile"], json!([session.pkg.name]));
    assert_eq!(reply["saved"], json!([]));
    assert_eq!(session.path, path);
    assert!(session.modified);
    assert_eq!(session.history(), history);

    // A user's own assets folder and a file with the same name are writable
    let local = tempfile::tempdir().unwrap();
    let folder = local.path().join("assets");
    std::fs::create_dir(&folder).unwrap();
    let copy = folder.join("source.sbs");
    execute(&mut session, "file.saveAs", &json!({"path": copy})).unwrap();
    assert!(!session.modified);
    assert_eq!(session.path.as_deref(), copy.canonicalize().unwrap().to_str());

    let mut reopened = materialcraft_engine::new_session();
    file_cmds::open_file(&mut reopened, copy.to_str().unwrap()).unwrap();
    assert_eq!(reopened.graph().unwrap().name, "Edited");
    assert_eq!(std::fs::read(original).unwrap(), bytes);
}

#[test]
fn explicit_save_paths_cannot_replace_bundled_packages() {
    let assets = std::env::current_exe().unwrap().with_file_name("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let bundled = tempfile::tempdir_in(assets).unwrap();
    let path = bundled.path().join("source.mcraft");
    let bytes = file_cmds::save_files_at(&materialcraft_engine::new_session(), "source.mcraft").unwrap().zip().unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let mut session = materialcraft_engine::new_session();
    execute(&mut session, "graph.rename", &json!({"name": "Edited"})).unwrap();

    for command in ["file.save", "file.saveAs", "file.saveCopyAs"] {
        let error = execute(&mut session, command, &json!({"path": path})).unwrap_err();
        assert!(error.to_string().contains("read-only"), "{command}: {error}");
    }

    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert!(session.path.is_none());
    assert!(session.modified);
}

#[test]
fn sbs_saves_report_builtin_font_compatibility() {
    let directory = std::env::temp_dir().join(format!("materialcraft-font-save-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let mut session = materialcraft_engine::new_session();
    let path = directory.join("original.sbs");
    execute(&mut session, "file.save", &json!({"path": path})).unwrap();
    execute(&mut session, "graph.node.add", &json!({"def": "text", "params": {"text": "Test", "fontdata": "materialcraft://font/stroke"}})).unwrap();

    let copy = execute(&mut session, "file.saveCopyAs", &json!({"path": directory.join("copy.sbs")})).unwrap();
    let archive = execute(&mut session, "file.saveCopyAs", &json!({"path": directory.join("copy.mcraft")})).unwrap();
    let all = execute(&mut session, "file.saveAll", &json!({})).unwrap();

    assert!(copy["warnings"].as_array().is_some_and(|warnings| !warnings.is_empty()));
    assert!(archive.get("warnings").is_none());
    assert_eq!(all["warnings"], json!([{"path": path.canonicalize().unwrap(), "message": copy["warnings"][0]}]));
    assert!(!session.modified);

    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn sbs_saves_warn_about_transitive_archived_fonts() {
    use materialcraft_engine::core::{Graph, GraphInstance, Value};
    use std::sync::Arc;

    fn caller(name: &str, dependency: &str, target: &str) -> Package {
        let mut graph = Graph::new(name);
        let id = graph.add_node("graph_instance", [0.0; 2]);
        graph.node_mut(id).unwrap().instance = Some(GraphInstance {
            label: String::new(),
            package: dependency.into(),
            graph: target.into(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            defaults: Default::default(),
        });
        let mut package = Package::new(name);
        package.graphs.push(graph);
        package
    }

    let mut leaf = Package::new("Leaf");
    let mut graph = Graph::new("Leaf");
    let text = graph.add_node("text", [0.0; 2]);
    graph.node_mut(text).unwrap().params.insert("fontdata".into(), Value::Text("materialcraft://font/stroke".into()));
    leaf.graphs.push(graph);
    let middle = "mcraft://legacy!/middle.sbs";
    let child = "mcraft://legacy!/leaf.sbs";
    let mut root = caller("Root", middle, "Middle");
    root.dependencies.insert(middle.into(), Arc::new(caller("Middle", child, "Leaf")));
    root.dependencies.insert(child.into(), Arc::new(leaf));
    let directory = tempfile::tempdir().unwrap();
    let archive = directory.path().join("source.mcraft");
    let files = formats::project::ProjectFiles::build(&root, formats::project::SBS_ENTRY, false).unwrap();
    std::fs::write(&archive, files.zip().unwrap()).unwrap();
    let mut session = Session::new(Package::new("Empty"));
    file_cmds::open_file(&mut session, archive.to_str().unwrap()).unwrap();

    let destination = directory.path().join("shared.sbs");
    let saved = execute(&mut session, "file.saveAs", &json!({"path": destination})).unwrap();
    let archive_copy = execute(&mut session, "file.saveCopyAs", &json!({"path": directory.path().join("copy.mcraft")})).unwrap();
    let mut reopened = Session::new(Package::new("Empty"));
    file_cmds::open_file(&mut reopened, destination.to_str().unwrap()).unwrap();

    assert!(reopened.pkg.dependencies.values().any(|package| package.graphs.iter().any(|graph| graph.name == "Leaf")));
    assert!(
        saved["warnings"]
            .as_array()
            .is_some_and(|warnings| warnings.iter().any(|warning| warning.as_str().unwrap_or_default().contains("built-in stroke font")))
    );
    assert!(archive_copy.get("warnings").is_none());
}

#[test]
fn sbs_saves_skip_fonts_in_dependencies_that_are_not_written() {
    use materialcraft_engine::core::{Graph, GraphInstance, Value};
    use std::sync::Arc;

    let mut leaf = Package::new("Leaf");
    let mut graph = Graph::new("Leaf");
    let text = graph.add_node("text", [0.0; 2]);
    graph.node_mut(text).unwrap().params.insert("fontdata".into(), Value::Text("materialcraft://font/stroke".into()));
    leaf.graphs.push(graph);
    let leaf = Arc::new(leaf);
    let mut root = Package::new("Root");
    let mut graph = Graph::new("Root");
    let instance = graph.add_node("graph_instance", [0.0; 2]);
    graph.node_mut(instance).unwrap().instance = Some(GraphInstance {
        label: String::new(),
        package: "sbs://external.sbs".into(),
        graph: "Leaf".into(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        defaults: Default::default(),
    });
    root.graphs.push(graph);
    root.dependencies.insert("sbs://external.sbs".into(), Arc::clone(&leaf));
    root.dependencies.insert("mcraft://unused!/leaf.sbs".into(), leaf);
    let mut session = Session::new(root);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("shared.sbs");

    let saved = execute(&mut session, "file.saveAs", &json!({"path": path})).unwrap();

    assert!(saved.get("warnings").is_none());
    assert!(!directory.path().join("resources/packages").exists());
}

#[test]
fn metadata_resource_packages_follow_sbs_save_as_to_another_directory() {
    use materialcraft_engine::core::{Graph, GraphPortMetadata, MetadataEntry, MetadataKind, Resource, ResourceBytes};
    use std::sync::Arc;

    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    let destination = directory.path().join("destination");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&destination).unwrap();
    let bytes = ResourceBytes::new(br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#.to_vec());
    let asset = Resource::new("Preview", "preview.svg", bytes.clone());
    let resource_path = asset.sbs_path();
    let mut assets = Package::new("Assets");
    assets.resources.push(asset);
    let files = formats::project::ProjectFiles::build(&assets, "assets.sbs", false).unwrap();
    formats::project::write_files(&source.join("assets.sbs"), &files).unwrap();

    let mut root = Package::new("Root");
    let mut graph = Graph::new("Material");
    let node = graph.add_node("output", [0.0; 2]);
    graph.node_mut(node).unwrap().port_metadata = Some(Arc::new(GraphPortMetadata {
        entries: vec![MetadataEntry { key: "preview".into(), kind: MetadataKind::Url, value: resource_path.clone(), package: "assets.sbs".into() }],
        ..Default::default()
    }));
    root.graphs.push(graph);
    let source_file = source.join("root.sbs");
    std::fs::write(&source_file, formats::sbs::write_sbs(&root).unwrap()).unwrap();
    let mut session = Session::new(Package::new("Empty"));
    file_cmds::open_file(&mut session, source_file.to_str().unwrap()).unwrap();

    let assert_resource = |session: &Session| {
        let metadata = &session.pkg.graphs[0].nodes[0].port_metadata.as_ref().unwrap().entries[0];
        let dependency = session.pkg.dependencies.get(&metadata.package).expect("the metadata's external package is resolved");

        assert!(dependency.resources.iter().any(|resource| resource.sbs_path() == resource_path && resource.bytes == bytes));
    };
    assert_resource(&session);

    let shared = destination.join("shared.sbs");
    execute(&mut session, "file.saveAs", &json!({"path": shared})).unwrap();
    let mut reopened = Session::new(Package::new("Empty"));
    file_cmds::open_file(&mut reopened, shared.to_str().unwrap()).unwrap();

    assert_resource(&reopened);
}
