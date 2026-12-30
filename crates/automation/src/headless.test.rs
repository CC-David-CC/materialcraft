#[cfg(test)]
mod end_merge_tests {
    use crate::headless::{Filesystem, Headless, RenderOptions};
    use serde_json::json;

    #[test]
    fn selected_materialx_exports_protect_the_full_document_in_both_command_routes() {
        for confined in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let folder = root.path().join("maps");
            let mut session = materialcraft_engine::new_session();
            session.pkg.graphs[0] = materialcraft_engine::samples::template("pbr", "Oak", 4).unwrap();
            let workspace = crate::AuthorizedWorkspace::new(None, Some(root.path())).unwrap();
            let mut headless = Headless::confined(session, workspace);
            let mut params = json!({"dir":if confined { "maps" } else { folder.to_str().unwrap() }, "profile":"materialx"});
            let mut run = |p: &_| {
                if confined {
                    headless.export(p).map_err(|error| error.to_string())
                } else {
                    materialcraft_engine::execute(&mut headless.session, "file.export", p).map_err(|error| error.to_string())
                }
            };
            run(&params).unwrap();
            let document = folder.join("material.mtlx");
            let full = std::fs::read(&document).unwrap();
            params["outputs"] = json!(["basecolor"]);
            params["size"] = json!(32);
            let count = || std::fs::read_dir(&folder).unwrap().count();
            let before = count();
            let error = run(&params).unwrap_err();

            assert!(error.contains("material.mtlx"), "{error}");
            assert_eq!(std::fs::read(&document).unwrap(), full);
            assert_eq!(count(), before, "refused selection left new textures or staging files");

            std::fs::remove_file(&document).unwrap();
            run(&params).unwrap();

            assert_ne!(std::fs::read(&document).unwrap(), full);
            params["outputs"] = serde_json::Value::Null;
            params["size"] = serde_json::Value::Null;
            run(&params).unwrap();

            assert_eq!(std::fs::read(&document).unwrap(), full);
        }
    }

    #[test]
    fn selected_materialx_publish_does_not_replace_a_document_after_cli_preflight() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = materialcraft_engine::new_session();
        session.pkg.graphs[0] = materialcraft_engine::samples::template("pbr", "Oak", 4).unwrap();
        let mut headless = Headless::new(session, Filesystem::TrustedLocal);
        let mut params = json!({"dir":dir.path(), "profile":"materialx", "outputs":["basecolor"]});
        let document = dir.path().join("material.mtlx");
        let prior = b"complete document published by another export";
        std::fs::write(&document, prior).unwrap();

        // Call the publisher directly, bypassing the CLI's early existence check
        let error = headless.export(&params).unwrap_err();
        assert!(error.to_string().contains("material.mtlx"), "{error}");
        assert_eq!(std::fs::read(&document).unwrap(), prior);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "a known conflict must not publish textures");

        // A document can also appear after the batch check. Its textures can have the same hashed names
        let texture = dir.path().join("basecolor-shared.png");
        std::fs::write(&texture, b"shared").unwrap();
        let staged = materialcraft_engine::formats::StagedFile::write(&document, b"selection").unwrap();
        let error = crate::headless::publish_selected_document(staged, &[texture.display().to_string()]).unwrap_err();

        assert!(error.to_string().contains("basecolor-shared.png"), "{error}");
        assert_eq!(std::fs::read(&texture).unwrap(), b"shared");
        assert_eq!(std::fs::read(&document).unwrap(), prior);

        params["outputs"] = serde_json::Value::Null;
        headless.export(&params).unwrap();

        assert!(std::fs::read_to_string(document).unwrap().contains("<open_pbr_surface"));
    }

    #[test]
    fn ordinary_import_warnings_survive_session_handoff() {
        let directory = tempfile::tempdir().unwrap();
        let path = "caller.sbs";
        let mut session = materialcraft_engine::new_session();
        std::fs::write(directory.path().join(path), materialcraft_engine::formats::sbs::write_sbs(&session.pkg).unwrap()).unwrap();
        session.path = Some(path.into());
        session.load_warnings.push("ordinary warning".into());
        let mut trusted = Headless::new(session, Filesystem::TrustedLocal);
        let trusted_warnings = trusted.inspect()["package"]["warnings"].clone();

        assert_eq!(trusted_warnings, json!(["ordinary warning"]));

        let workspace = crate::AuthorizedWorkspace::new(Some(directory.path()), None).unwrap();
        let mut agent = Headless::confined(trusted.into_session(), workspace);
        let report = agent.open(path).unwrap();

        assert_eq!(report["package"]["warnings"], trusted_warnings);

        let mut denied = Headless::new(agent.into_session(), Filesystem::Denied);
        assert_eq!(denied.inspect()["package"]["warnings"], json!(["ordinary warning"]));
    }

    #[test]
    fn confined_single_package_discard_preserves_open_documents() {
        let mut session = materialcraft_engine::new_session();
        let original = session.document_id;
        materialcraft_engine::execute(&mut session, "file.newPackage", &json!({"name": "Second"})).unwrap();
        let second = session.document_id;
        session.modified = true;
        let directory = tempfile::tempdir().unwrap();
        let workspace = crate::AuthorizedWorkspace::new(Some(directory.path()), None).unwrap();
        let mut agent = Headless::confined(session, workspace);
        let before = agent.session.inspect_documents();

        let error = agent.command_run("package.close", json!({"document": second, "discard": true})).unwrap_err();

        assert!(error.to_string().contains("discarding a single package"));
        assert_eq!(agent.session.inspect_documents(), before);

        agent.command_run("package.close", json!({"document": original})).unwrap();
        assert_eq!(agent.session.document_id, second);
        assert!(agent.session.modified);

        let mut trusted = Headless::new(agent.into_session(), Filesystem::TrustedLocal);
        trusted.command_run("package.close", json!({"discard": true})).unwrap();
        assert!(!trusted.session.has_package());
    }

    #[test]
    fn saving_a_link_updates_only_its_callers_after_a_successful_headless_write() {
        use materialcraft_engine::{file_cmds, formats::sbs};

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("source.sbs");
        let schema = sbs::output_format_version(None);
        for confined in [false, true] {
            let mut session = materialcraft_engine::new_session();
            let xml = String::from_utf8(sbs::write_sbs(&session.pkg).unwrap()).unwrap().replacen(schema, "0.1.3", 1);
            std::fs::write(&file, xml).unwrap();
            let key = file.canonicalize().unwrap().to_string_lossy().into_owned();
            session.load_warnings.push("unrelated import error".into());
            file_cmds::open_file(&mut session, &key).unwrap();
            let mut denied = Headless::new(session, Filesystem::Denied);

            assert!(denied.save(None).is_err());
            assert_eq!(denied.session.pkg.format_version.as_deref(), Some("0.1.3"));

            let mut writer = if confined {
                let workspace = crate::AuthorizedWorkspace::new(Some(dir.path()), Some(dir.path())).unwrap();
                Headless::confined(denied.into_session(), workspace)
            } else {
                Headless::new(denied.into_session(), Filesystem::TrustedLocal)
            };
            writer.save(confined.then_some("source.sbs")).unwrap();
            let mut saved = writer.into_session();

            assert_eq!(saved.pkg.format_version.as_deref(), Some(schema));
            saved.activate_document(0).unwrap();
            assert_eq!(saved.load_warnings, ["unrelated import error"]);
            assert_eq!(saved.pkg.dependencies[&key].format_version.as_deref(), Some(schema));
        }
    }

    #[test]
    fn confined_save_replaces_a_closed_links_contents_alongside_its_header() {
        use materialcraft_engine::{core::Package, execute, file_cmds, formats::sbs};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.sbs");
        let mut old = Package::new("Old");
        old.format_version = Some("0.1.3".into());
        old.graphs.push(materialcraft_engine::samples::template("pbr", "Old", 4).unwrap());
        let bytes = String::from_utf8(sbs::write_sbs(&old).unwrap()).unwrap().replacen(sbs::output_format_version(None), "0.1.3", 1);
        std::fs::write(&path, bytes).unwrap();
        let key = path.canonicalize().unwrap().to_string_lossy().into_owned();
        let mut session = materialcraft_engine::new_session();
        file_cmds::open_file(&mut session, &key).unwrap();
        let linked = session.document_id;
        session.activate_document(0).unwrap();
        execute(&mut session, "graph.instance.add", &json!({"document":linked, "graph":"Old"})).unwrap();
        execute(&mut session, "package.close", &json!({"document":linked})).unwrap();
        session.modified = false;
        let mut replacement = Package::new("New");
        replacement.graphs.push(materialcraft_engine::samples::template("pbr", "Replacement", 4).unwrap());
        file_cmds::open_bytes(&mut session, &sbs::write_sbs(&replacement).unwrap(), None).unwrap();

        let workspace = crate::AuthorizedWorkspace::new(None, Some(dir.path())).unwrap();
        let mut writer = Headless::confined(session, workspace);
        writer.save(Some("source.sbs")).unwrap();
        let mut saved = writer.into_session();
        let cached = &saved.package(0).unwrap().dependencies[&key];

        assert_eq!(cached.graphs[0].name, "Replacement");
        assert_eq!(cached.format_version.as_deref(), Some(sbs::output_format_version(None)));
        saved.activate_document(0).unwrap();
        assert!(saved.modified);
        assert!(saved.load_warnings.is_empty());
    }

    fn check_saved_sbs_sidecars(confined: bool, filename: &str) {
        use materialcraft_engine::{
            Session,
            core::{Graph, NodeId, OutputFormat, Package, ResourceBytes, Value},
            execute, file_cmds, formats,
        };

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().canonicalize().unwrap();
        let archive = root.join("origin.mcraft");
        let destination = root.join(filename);
        let caller = root.join("caller.sbs");
        let initial = [0.25, 0.5, 0.75, 1.0];
        let replacement = [0.75, 0.25, 0.5, 1.0];
        let color_package = |name: &str, color| {
            let mut package = Package::new(name);
            let mut graph = Graph::new(name);
            graph.size = [4; 2];
            graph.format = OutputFormat::F32;
            let uniform = graph.add_node("uniform", [0.0; 2]);
            graph.node_mut(uniform).unwrap().params.insert("color".into(), Value::Color(color));
            let output = graph.add_node("output", [200.0, 0.0]);
            graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text("color".into()));
            graph.connect(uniform, "output", output, "input").unwrap();
            package.graphs.push(graph);
            package
        };
        let mut setup = Session::new(color_package("Leaf", initial));
        execute(&mut setup, "file.save", &json!({"path":root.join("leaf.sbs")})).unwrap();
        for (name, file) in [("Middle", root.join("middle.sbs")), ("Paint", archive.clone())] {
            let source = setup.document_id;
            let source_name = setup.pkg.graphs[0].name.clone();
            execute(&mut setup, "file.new", &json!({"name":name,"template":"empty","size":16,"newPackage":true})).unwrap();
            setup.graph_mut().unwrap().format = OutputFormat::F32;
            let instance = execute(&mut setup, "graph.instance.add", &json!({"document":source,"graph":source_name})).unwrap()["id"].clone();
            execute(&mut setup, "graph.node.add", &json!({"def":"output","params":{"identifier":"color"},"connectFrom":{"node":instance,"port":"color"}}))
                .unwrap();
            execute(&mut setup, "file.save", &json!({"path":file})).unwrap();
        }

        // Give the source the old private package layout so saving it must publish both sidecars
        let mut legacy = setup.pkg.clone();
        let middle = legacy.graphs[0].instances().next().unwrap().package.clone();
        let mut dependency = legacy.dependencies[&middle].as_ref().clone();
        let leaf = dependency.graphs[0].instances().next().unwrap().package.clone();
        let private_middle = "mcraft://legacy!/middle.sbs".to_owned();
        let private_leaf = "mcraft://legacy!/leaf.sbs".to_owned();
        formats::project::remap_package_references(&mut dependency, &[(leaf.clone(), private_leaf.clone())].into());
        formats::project::remap_package_references(&mut legacy, &[(middle, private_middle.clone())].into());
        legacy.dependencies.insert(private_middle, std::sync::Arc::new(dependency));
        legacy.dependencies.insert(private_leaf, setup.pkg.dependencies[&leaf].clone());
        let old = formats::project::ProjectFiles::build(&legacy, formats::project::SBS_ENTRY, false).unwrap();
        std::fs::write(&archive, old.zip().unwrap()).unwrap();

        let previous = color_package("Paint", replacement);
        if file_cmds::is_mcraft(filename) {
            formats::project::ProjectFiles::build(&previous, filename, true).unwrap().write_archive(&destination).unwrap();
        } else {
            std::fs::write(&destination, formats::sbs::write_sbs(&previous).unwrap()).unwrap();
        }

        let mut session = Session::new(Package::new("Initial"));
        file_cmds::open_file(&mut session, destination.to_str().unwrap()).unwrap();
        let closed = session.document_id;
        execute(&mut session, "file.new", &json!({"name":"Result","template":"empty","size":16,"newPackage":true})).unwrap();
        session.graph_mut().unwrap().format = OutputFormat::F32;
        let instance = NodeId(execute(&mut session, "graph.instance.add", &json!({"document":closed,"graph":"Paint"})).unwrap()["id"].as_u64().unwrap());
        let caller_id = session.document_id;
        execute(&mut session, "file.save", &json!({"path":caller})).unwrap();
        execute(&mut session, "package.close", &json!({"document":closed})).unwrap();
        file_cmds::open_file(&mut session, archive.to_str().unwrap()).unwrap();
        let mut writer = if confined {
            Headless::confined(session, crate::AuthorizedWorkspace::new(None, Some(&root)).unwrap())
        } else {
            Headless::new(session, Filesystem::TrustedLocal)
        };
        let save_path = if confined { filename } else { destination.to_str().unwrap() };
        let saved_key = destination.to_str().unwrap();
        let prior_bytes = std::fs::read(&destination).unwrap();
        let prior_link = std::sync::Arc::clone(&writer.session.pkg.dependencies[saved_key]);
        let prior_reference = writer.session.pkg.graphs[0].instances().next().unwrap().package.clone();
        let files = file_cmds::save_files_at(&writer.session, saved_key).unwrap();
        let sidecar = files.files.keys().chain(files.sidecars.keys()).find(|name| *name != &files.entry && name.ends_with(".sbs")).unwrap();
        let conflict = root.join(sidecar);
        std::fs::create_dir_all(conflict.parent().unwrap()).unwrap();
        std::fs::write(&conflict, b"different sidecar").unwrap();
        drop(files);

        assert!(writer.save(Some(save_path)).is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), prior_bytes);
        assert!(std::sync::Arc::ptr_eq(&writer.session.pkg.dependencies[saved_key], &prior_link));
        assert_eq!(writer.session.pkg.graphs[0].instances().next().unwrap().package, prior_reference);

        std::fs::remove_file(conflict).unwrap();
        drop(prior_link);

        writer.save(Some(save_path)).unwrap();
        let committed = std::fs::read(&destination).unwrap();
        if file_cmds::is_mcraft(filename) {
            let project = formats::project::unpack(&committed).unwrap();
            assert_eq!(project.files.len(), 1, "the project must point to the committed packages on disk");
        }
        let dependency_count = writer.session.pkg.dependencies.len();
        writer.save(None).unwrap();

        assert_eq!(std::fs::read(&destination).unwrap(), committed);
        assert_eq!(writer.session.pkg.dependencies.len(), dependency_count);

        let saved_document = writer.session.document_id;
        let mut session = writer.into_session();
        execute(&mut session, "package.close", &json!({"document":saved_document})).unwrap();
        session.activate_document(caller_id).unwrap();
        let cooked_color = |session: &mut Session, node| session.cook().image(node, 0).unwrap().get(0, 0, false);
        assert_eq!(cooked_color(&mut session, instance), initial);
        execute(&mut session, "file.save", &json!({})).unwrap();

        let mut files = formats::project::unpack(&std::fs::read(&archive).unwrap()).unwrap();
        let original = formats::project::read_files(&files, archive.to_str().unwrap(), None, &|_| None).unwrap();
        let leaf = original.pkg.dependencies.iter().find(|(_, package)| package.name == "Leaf").unwrap().0;
        let prefix = formats::project::dependency_prefix(archive.to_str().unwrap());
        let member = leaf.strip_prefix(&prefix).unwrap();
        files.files.insert(member.to_owned(), ResourceBytes::new(formats::sbs::write_sbs(&color_package("Leaf", replacement)).unwrap()));
        std::fs::write(&archive, files.zip().unwrap()).unwrap();
        file_cmds::open_file(&mut session, archive.to_str().unwrap()).unwrap();
        session.activate_document(caller_id).unwrap();

        assert_eq!(cooked_color(&mut session, instance), initial, "the live caller must follow the saved SBS sidecars");
        assert!(!session.modified);

        let mut reopened = Session::new(Package::new("Initial"));
        file_cmds::open_file(&mut reopened, caller.to_str().unwrap()).unwrap();

        assert!(reopened.load_warnings.is_empty(), "{:?}", reopened.load_warnings);
        let reopened_instance = reopened.graph().unwrap().nodes[0].id;
        assert_eq!(cooked_color(&mut reopened, reopened_instance), initial);
        let saved = destination.to_str().unwrap();
        let middle = &session.pkg.dependencies[saved].graphs[0].instances().next().unwrap().package;
        let leaf = &session.pkg.dependencies[middle].graphs[0].instances().next().unwrap().package;
        assert!(std::path::Path::new(middle).is_file());
        assert!(std::path::Path::new(leaf).is_file());
        assert_eq!(middle, &reopened.pkg.dependencies[saved].graphs[0].instances().next().unwrap().package);
        assert_eq!(leaf, &reopened.pkg.dependencies[middle].graphs[0].instances().next().unwrap().package);

        let middle_snapshot = std::sync::Arc::downgrade(&session.pkg.dependencies[middle]);
        let leaf_snapshot = std::sync::Arc::downgrade(&session.pkg.dependencies[leaf]);
        execute(&mut session, "package.closeAll", &json!({"discard":true})).unwrap();

        assert!(middle_snapshot.upgrade().is_none());
        assert!(leaf_snapshot.upgrade().is_none());
    }

    #[test]
    fn confined_sbs_save_uses_committed_sidecars() {
        check_saved_sbs_sidecars(true, "saved.sbs");
    }

    #[test]
    fn trusted_sbs_save_uses_committed_sidecars() {
        check_saved_sbs_sidecars(false, "saved.sbs");
    }

    #[test]
    fn confined_mcraft_save_migrates_private_packages() {
        check_saved_sbs_sidecars(true, "saved.mcraft");
    }

    #[test]
    fn trusted_mcraft_save_migrates_private_packages() {
        check_saved_sbs_sidecars(false, "saved.mcraft");
    }

    #[test]
    fn headless_png_renders_the_material_assigned_to_a_mesh_group() {
        let session = materialcraft_engine::new_session();
        let mut headless = Headless::new(session, Filesystem::Denied);
        let options = RenderOptions { width: Some(48), height: Some(48), ..RenderOptions::default() };
        headless.command_run("view.3d", json!({"scene": "cube"})).unwrap();
        let baseline = headless.render_png(&options).unwrap().png;

        let added = headless.command_run("view.3d.material.add", json!({"name": "Paint"})).unwrap();
        headless
            .command_run(
                "view.3d",
                json!({"materialIndex": added["materialIndex"], "parts": ["Cube"], "shader": "unlit", "material": {"baseColor": [1.0, 0.0, 0.0]}}),
            )
            .unwrap();
        let painted = headless.render_png(&options).unwrap().png;

        assert_ne!(painted, baseline, "the added material must reach the headless render");
    }

    #[test]
    fn vertex_color_diagnostic_displays_the_imported_obj_colors() {
        let mut headless = Headless::new(materialcraft_engine::new_session(), Filesystem::Denied);
        let options = RenderOptions { width: Some(48), height: Some(48), ..RenderOptions::default() };
        headless.command_run("view.3d", json!({"diagnosticMode": "vertexColors"})).unwrap();
        let mut render = |rgb: &str| {
            let obj = format!("v -1 -1 0 {rgb}\nv 1 -1 0 {rgb}\nv 0 1 0 {rgb}\nf 1 2 3\n");
            headless.session.load_mesh_bytes("color.obj", obj.as_bytes()).unwrap();
            headless.render_png(&options).unwrap().png
        };

        let red = render("1 0 0");
        let blue = render("0 0 1");

        assert!(red != blue, "the diagnostic must distinguish the two vertex colors");
    }

    #[test]
    fn linked_material_source_opens_as_sbs_with_a_mcraft_name() {
        use materialcraft_engine::{Session, core::Package, file_cmds};

        let dir = tempfile::tempdir().unwrap();
        let mut source = Headless::new(Session::new(Package::new("Linked source")), Filesystem::TrustedLocal);
        source.command_run("file.new", json!({"template": "empty"})).unwrap();
        source.command_run("graph.node.add", json!({"def": "uniform"})).unwrap();
        let xml = file_cmds::save_bytes(&source.session).unwrap();
        let archive = file_cmds::save_files_at(&source.session, "archive.mcraft").unwrap().zip().unwrap();

        for (name, bytes) in [("source.sbs", &xml), ("source.mcraft", &xml), ("archive.mcraft", &archive)] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let mut opened = Headless::new(Headless::default_session(), Filesystem::TrustedLocal);
            opened.load(path.to_str().unwrap()).unwrap_or_else(|error| panic!("{name}: {error}"));
            let graph = opened.session.graph().unwrap();
            assert_eq!(graph.nodes.len(), 1, "{name}");
            assert_eq!(graph.nodes[0].def, "uniform", "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn trusted_reads_are_bounded_and_regular_files_only() {
        let dir = std::env::temp_dir().join(format!("materialcraft-read-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = dir.join("small.txt");
        std::fs::write(&small, b"ok").unwrap();
        assert_eq!(crate::headless::read_file(&Filesystem::TrustedLocal, small.to_str().unwrap()).unwrap(), b"ok");

        let directory = dir.join("directory");
        std::fs::create_dir(&directory).unwrap();
        let err = crate::headless::read_file(&Filesystem::TrustedLocal, directory.to_str().unwrap()).unwrap_err().to_string();
        assert!(err.contains("not a regular file"), "{err}");

        let huge = dir.join("huge.bin");
        std::fs::File::create(&huge).unwrap().set_len(crate::workspace::MAX_READ_BYTES + 1).unwrap();
        let err = crate::headless::read_file(&Filesystem::TrustedLocal, huge.to_str().unwrap()).unwrap_err().to_string();
        assert!(err.contains("too large"), "{err}");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn two_param_requests_are_two_undo_steps() {
        let mut h = Headless::new(Headless::default_session(), Filesystem::TrustedLocal);
        h.command_run("file.new", json!({"template": "empty"})).unwrap();
        let id = h.command_run("graph.node.add", json!({"def": "levels"})).unwrap()["id"].as_u64().unwrap();
        let sets = |h: &Headless| h.session.history().iter().filter(|l| *l == "Set parameter").count();
        h.command_run("graph.node.param", json!({"id": id, "param": "in_low", "value": [0.3, 0.3, 0.3, 0.3]})).unwrap();
        h.command_run("graph.node.param", json!({"id": id, "param": "in_low", "value": [0.4, 0.4, 0.4, 0.4]})).unwrap();
        assert_eq!(sets(&h), 2, "separate requests must not merge");
    }

    #[test]
    fn same_name_custom_mesh_reload_rebuilds_the_headless_scene() {
        let mut headless = Headless::new(materialcraft_engine::new_session(), Filesystem::Denied);
        let first_mesh = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        let second_mesh = b"v 0 0 0\nv 2 0 0\nv 0 1 0\nf 1 2 3\n";
        let options = RenderOptions { width: Some(16), height: Some(16), ..RenderOptions::default() };

        headless.session.load_mesh_bytes("same.obj", first_mesh).unwrap();
        headless.render_3d(&options, 16);
        let first_positions = headless.scene.as_ref().unwrap().1.mesh.positions.clone();
        let previous_mesh = std::sync::Arc::downgrade(&headless.scene.as_ref().unwrap().1.mesh);

        headless.session.load_mesh_bytes("same.obj", second_mesh).unwrap();
        headless.render_3d(&options, 16);

        assert_ne!(headless.scene.as_ref().unwrap().1.mesh.positions, first_positions);
        assert!(previous_mesh.upgrade().is_none(), "the previous headless scene must be released");
    }
}

#[test]
fn workspace_saves_check_the_resolved_destination_before_creating_files() {
    use crate::{AuthorizedWorkspace, Headless};

    let assets = std::env::current_exe().unwrap().with_file_name("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let bundled = tempfile::tempdir_in(assets).unwrap();
    let workspace = AuthorizedWorkspace::new(None, Some(bundled.path())).unwrap();
    let mut app = Headless::confined(materialcraft_engine::new_session(), workspace);
    app.command_run("graph.rename", serde_json::json!({"name": "Edited"})).unwrap();

    let error = app.save(Some("nested/copy.sbs")).unwrap_err();

    assert!(error.to_string().contains("read-only"), "{error}");
    assert!(!bundled.path().join("nested").exists());
    assert!(app.session.modified);
    assert!(app.session.path.is_none());
}

#[cfg(unix)]
#[test]
fn workspace_save_preserves_a_bundled_package_symlink() {
    use crate::{AuthorizedWorkspace, Headless};

    let assets = std::env::current_exe().unwrap().with_file_name("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let bundled = tempfile::tempdir_in(assets).unwrap();
    let user_library = tempfile::tempdir().unwrap();
    let original = user_library.path().join("source.mcraft");
    std::fs::write(&original, b"user package").unwrap();
    let installed_link = bundled.path().join("source.mcraft");
    std::os::unix::fs::symlink(&original, &installed_link).unwrap();
    let workspace = AuthorizedWorkspace::new(None, Some(bundled.path())).unwrap();
    let mut app = Headless::confined(materialcraft_engine::new_session(), workspace);
    app.command_run("graph.rename", serde_json::json!({"name": "Edited"})).unwrap();

    let error = app.save(Some("source.mcraft")).unwrap_err();

    assert!(error.to_string().contains("read-only"), "{error}");
    assert_eq!(std::fs::read_link(installed_link).unwrap(), original);
    assert_eq!(std::fs::read(original).unwrap(), b"user package");
    assert!(app.session.modified);
    assert!(app.session.path.is_none());
}
