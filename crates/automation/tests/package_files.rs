use materialcraft_automation::{AuthorizedWorkspace, Filesystem, Headless};
use materialcraft_engine::{Session, core::Package};
use serde_json::json;

fn check_save_as_collision(fs: Filesystem, first: &str, file: &std::path::Path, destination: &str, command: Option<&str>) {
    let mut app = Headless::new(Session::new(Package::new("First")), fs);
    app.save(Some(first)).unwrap();
    let bytes = std::fs::read(file).unwrap();
    app.command_run("file.newPackage", json!({"name": "Second"})).unwrap();
    app.command_run("folder.create", json!({"name": "Unsaved"})).unwrap();
    let active = app.session.document_id;
    let documents =
        |session: &Session| session.open_packages().into_iter().map(|(id, _, path, modified)| (id, path.map(str::to_owned), modified)).collect::<Vec<_>>();
    let before = documents(&app.session);

    let result = match command {
        Some(command) => app.command_run(command, json!({"path": destination})),
        None => app.save(Some(destination)),
    };

    assert!(std::fs::read(file).unwrap() == bytes, "Save As replaced another open package");
    assert_eq!(app.session.document_id, active);
    assert_eq!(documents(&app.session), before);
    let error = result.unwrap_err().to_string();
    assert!(error.contains("open"), "{error}");
}

#[test]
fn workspace_save_as_checks_the_implicit_extension() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = AuthorizedWorkspace::new(None, Some(dir.path())).unwrap();
    check_save_as_collision(Filesystem::Workspace(workspace), "first.mcraft", &dir.path().join("first.mcraft"), "first", None);
}

#[cfg(unix)]
#[test]
fn workspace_save_as_rejects_an_open_package_through_a_directory_alias() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("projects")).unwrap();
    std::os::unix::fs::symlink("projects", dir.path().join("alias")).unwrap();
    let workspace = AuthorizedWorkspace::new(Some(dir.path()), Some(dir.path())).unwrap();
    check_save_as_collision(Filesystem::Workspace(workspace), "alias/first.mcraft", &dir.path().join("projects/first.mcraft"), "projects/first.mcraft", None);
}

#[test]
fn trusted_save_as_rejects_an_open_package_with_a_relative_path() {
    check_trusted_save_as_collision(None);
}

#[test]
fn trusted_save_as_copy_rejects_an_open_package_with_a_relative_path() {
    check_trusted_save_as_collision(Some("file.saveCopyAs"));
}

fn check_trusted_save_as_collision(command: Option<&str>) {
    // Exercise a relative CLI path without changing the working directory of other tests
    let dir = tempfile::tempdir_in(".").unwrap();
    let first = std::path::Path::new(dir.path().file_name().unwrap()).join("first.mcraft");
    let absolute = dir.path().canonicalize().unwrap().join("first.mcraft");
    check_save_as_collision(Filesystem::TrustedLocal, first.to_str().unwrap(), &absolute, absolute.to_str().unwrap(), command);
}

#[test]
fn workspace_save_as_distinguishes_the_same_name_under_different_roots() {
    let input = tempfile::tempdir().unwrap();
    let output = tempfile::tempdir().unwrap();
    let file = "same.sbs";
    let source = materialcraft_engine::formats::sbs::write_sbs(&Package::new("Input")).unwrap();
    std::fs::write(input.path().join(file), &source).unwrap();
    let workspace = AuthorizedWorkspace::new(Some(input.path()), Some(output.path())).unwrap();
    let mut app = Headless::confined(Session::new(Package::new("Output")), workspace);
    let writer = app.session.document_id;
    app.load(file).unwrap();
    let reader = app.session.document_id;

    app.command_run("package.activate", json!({"document": writer})).unwrap();
    app.save(Some(file)).unwrap();
    let published = std::fs::read(output.path().join(file)).unwrap();
    app.load(file).unwrap();

    assert_eq!(app.session.document_id, reader);
    assert!(app.save(None).is_err(), "the other document owns the output path");
    assert_eq!(std::fs::read(output.path().join(file)).unwrap(), published);
    assert_eq!(std::fs::read(input.path().join(file)).unwrap(), source);

    // Moving the writer to another destination releases its old filename
    app.command_run("package.activate", json!({"document": writer})).unwrap();
    app.save(Some("moved.sbs")).unwrap();
    app.command_run("package.activate", json!({"document": reader})).unwrap();
    app.save(None).unwrap();
}

#[test]
fn reopening_relative_paths_activates_the_existing_document_and_preserves_edits() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().to_path_buf();
    std::fs::create_dir_all(&root).unwrap();

    for extension in ["sbs", "mcraft"] {
        let workspace = AuthorizedWorkspace::new(Some(&root), Some(&root)).unwrap();
        let mut app = Headless::new(Session::new(Package::new("Source")), Filesystem::Workspace(workspace.clone()));
        let filename = format!("package.{extension}");
        app.save(Some(&filename)).unwrap();
        let mut reopened = Headless::new(Session::new(Package::new("Empty")), Filesystem::Workspace(workspace));
        reopened.open(&filename).unwrap();
        let document = reopened.session.document_id;
        reopened.command_run("folder.create", json!({"name": "Unsaved"})).unwrap();
        let history = reopened.session.history();

        reopened.open(&filename).unwrap();

        assert_eq!(reopened.session.document_id, document);
        assert_eq!(reopened.session.open_packages().len(), 2);
        assert_eq!(reopened.session.path.as_deref(), Some(filename.as_str()));
        assert!(reopened.session.modified);
        assert!(reopened.session.pkg.folder_paths().contains("Unsaved"));
        assert_eq!(reopened.session.history(), history);

        reopened.command_run("file.newPackage", json!({"name": "Other"})).unwrap();
        reopened.open(&filename).unwrap();

        assert_eq!(reopened.session.document_id, document);
        assert_eq!(reopened.session.open_packages().len(), 3);
        assert!(reopened.session.modified);
        assert!(reopened.session.pkg.folder_paths().contains("Unsaved"));
        assert_eq!(reopened.session.history(), history);

        reopened.save(None).unwrap();

        assert!(!reopened.session.modified);
        assert!(root.join(&filename).is_file());
        assert_eq!(reopened.session.path.as_deref(), Some(filename.as_str()));
    }
}

#[test]
fn both_formats_save_and_reopen_using_separate_workspace_capabilities() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().to_path_buf();
    let input = root.join("input");
    let output = root.join("output");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::create_dir_all(&output).unwrap();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2"/></svg>"#;
    std::fs::write(input.join("shape.svg"), svg).unwrap();
    let workspace = AuthorizedWorkspace::new(Some(&input), Some(&output)).unwrap();
    let mut app = Headless::new(Session::new(Package::new("Package")), Filesystem::Workspace(workspace));
    app.import_bitmap("shape.svg", None).unwrap();
    for extension in ["mcraft", "sbs"] {
        let filename = format!("package.{extension}");
        app.save(Some(&filename)).unwrap();
        app.save(None).unwrap();

        assert!(output.join(&filename).is_file());

        if extension == "mcraft" {
            assert_eq!(std::fs::read_dir(&output).unwrap().count(), 1);
        }
        let workspace = AuthorizedWorkspace::new(Some(&output), Some(&output)).unwrap();
        let mut reopened = Headless::new(Session::new(Package::new("Empty")), Filesystem::Workspace(workspace));
        reopened.open(&filename).unwrap();

        assert_eq!(reopened.session.pkg.resources[0].bytes.as_slice(), svg);

        reopened.save(None).unwrap();
    }

    assert_eq!(std::fs::read_dir(&input).unwrap().count(), 1);
    assert!(app.save(Some("../escape.sbs")).is_err());
    assert!(!root.join("escape.sbs").exists());

    // Release workspace directory handles before Windows removes the test tree
    drop(app);
}

#[test]
fn scoped_publication_resolves_linked_graphs_and_images_using_the_granted_read_root() {
    use materialcraft_engine::core::{Graph, GraphInstance, GraphPort, Resource, ResourceBytes, Value};
    use materialcraft_engine::{formats, image};

    let directory = tempfile::tempdir().unwrap();
    let dir = directory.path();
    let input = dir.join("input");
    let output = dir.join("published");
    std::fs::create_dir_all(input.join("parts")).unwrap();
    std::fs::create_dir_all(&output).unwrap();

    let image = image::Image::filled(2, 2, image::Kind::Color, [0.25, 0.5, 0.75, 1.0]);
    let pixels = formats::encode(&image, "png", formats::Depth::U8, false).unwrap();
    let mut helpers = Package::new("Helpers");
    helpers.resources.push(Resource::new("finish", "finish.png", ResourceBytes::new(pixels.clone())));
    let mut finish = Graph::new("Finish");
    let bitmap = finish.add_node("bitmap", [0.0; 2]);
    finish.node_mut(bitmap).unwrap().params.insert("resource".into(), Value::Text("finish".into()));
    let finish_output = finish.add_node("output", [0.0; 2]);
    finish.node_mut(finish_output).unwrap().params.insert("identifier".into(), Value::Text("basecolor".into()));
    finish.connect(bitmap, "output", finish_output, "input").unwrap();
    helpers.graphs.push(finish);
    let helper = formats::project::ProjectFiles::build(&helpers, "finish.sbs", false).unwrap();
    formats::project::write_files(&input.join("parts/finish.sbs"), &helper).unwrap();
    std::fs::write(dir.join("outside.sbs"), helper.xml().unwrap()).unwrap();

    for (project, dependency) in [("surface.sbs", "parts/finish.sbs"), ("missing.sbs", "../outside.sbs")] {
        let mut graph = Graph::new("Oak");
        let call = graph.add_node("graph_instance", [0.; 2]);
        graph.node_mut(call).unwrap().instance = Some(GraphInstance {
            package: dependency.into(),
            graph: "Finish".into(),
            inputs: vec![],
            outputs: vec![GraphPort { identifier: "basecolor".into(), type_code: 2 }],
            defaults: Default::default(),
            label: String::new(),
        });
        let node = graph.add_node("output", [200., 0.]);
        graph.node_mut(node).unwrap().params.extend([("identifier".into(), Value::Text("color".into())), ("usage".into(), Value::Enum(0))]);
        graph.connect(call, "basecolor", node, "input").unwrap();
        let mut package = Package::new("Surface");
        package.graphs.push(graph);
        std::fs::write(input.join(project), formats::sbs::write_sbs(&package).unwrap()).unwrap();
        let fs = AuthorizedWorkspace::new(Some(&input), Some(&output)).unwrap();
        let mut app = Headless::new(Session::new(Package::new("Empty")), Filesystem::Workspace(fs));
        app.load(project).unwrap();
        let result = app.export_material(&json!({"path":format!("{project}.mcmat")}));
        if project == "surface.sbs" {
            assert!(result.is_ok(), "{result:?}");
            let (pkg, entry) = formats::material::read_material(&std::fs::read(output.join("surface.sbs.mcmat")).unwrap()).unwrap();
            let entry = pkg.graph(entry).unwrap();
            assert_eq!(entry.name, "Oak");
            assert_eq!(pkg.graphs.len(), 2);
            let instance = entry.instances().next().unwrap();
            assert!(instance.package.is_empty());
            assert_eq!(entry.instances().count(), 1);
            assert_eq!(pkg.graph_by_name(&instance.graph).unwrap().1.name, "Finish");
            assert_eq!(pkg.resources.len(), 1);
            assert_eq!(pkg.resources[0].bytes.as_slice(), pixels);

            // Rebase links from the actual destination under the granted write root
            app.save(Some("saved.sbs")).unwrap();
            let xml = std::fs::read_to_string(output.join("saved.sbs")).unwrap();
            assert!(xml.contains("../input/parts/finish.sbs"), "{xml}");
            assert_eq!(app.session.path.as_deref(), Some("saved.sbs"));
            let workspace = AuthorizedWorkspace::new(Some(dir), Some(&output)).unwrap();
            let mut reopened = Headless::new(Session::new(Package::new("Empty")), Filesystem::Workspace(workspace));
            reopened.load("published/saved.sbs").unwrap();
            let helper_path = input.join("parts/finish.sbs").canonicalize().unwrap().to_string_lossy().into_owned();
            assert!(reopened.session.pkg.dependencies.contains_key(&helper_path));
            assert!(reopened.session.pkg.dependencies.values().any(|dependency| dependency.name == "Helpers"));
            app.save(Some("new/sub/saved.sbs")).unwrap();
            let xml = std::fs::read_to_string(output.join("new/sub/saved.sbs")).unwrap();
            assert!(xml.contains("../../../input/parts/finish.sbs"), "{xml}");
            reopened.load("published/new/sub/saved.sbs").unwrap();
            assert!(reopened.session.pkg.dependencies.contains_key(&helper_path));
            #[cfg(unix)]
            {
                std::fs::create_dir_all(output.join("nested/deep")).unwrap();
                std::os::unix::fs::symlink("nested/deep", output.join("alias")).unwrap();
                app.save(Some("alias/new/linked.sbs")).unwrap();
                let xml = std::fs::read_to_string(output.join("nested/deep/new/linked.sbs")).unwrap();
                assert!(xml.contains("../../../../input/parts/finish.sbs"), "{xml}");
                reopened.load("published/nested/deep/new/linked.sbs").unwrap();
                assert!(reopened.session.pkg.dependencies.values().any(|dependency| dependency.name == "Helpers"));
            }
        } else {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("the instanced graph does not exist"), "{error}");
            let outside = dir.join("outside.sbs").canonicalize().unwrap().to_string_lossy().into_owned();
            assert!(!app.session.pkg.dependencies.contains_key(&outside));
            assert!(!app.session.pkg.dependencies.values().any(|dependency| dependency.name == "Helpers"));
            assert!(!output.join("missing.sbs.mcmat").exists());
        }
    }
}

mod gpu_pixel_processor {
    use super::*;

    use materialcraft_engine::{
        NodeLibrary, commands,
        core::{OutputFormat, SizeMode},
        formats::project,
    };
    use std::sync::Arc;

    #[test]
    #[ignore = "requires a hardware compute adapter"]
    fn smart_auto_tile_edge_mask_matches_cpu_after_a_gpu_parameter_edit() {
        let source = include_bytes!("../../../assets/sbs/smart_auto_tile.mcraft");
        let mut pkg = project::read(source, "smart_auto_tile.mcraft").unwrap().pkg;
        let graph = pkg.graphs.first_mut().unwrap();

        // Isolate the procedural mask from downstream bitmap reads
        let id = graph.nodes.iter().find(|node| node.def == "pixel_processor" && graph.connections.iter().all(|edge| edge.to != node.id)).unwrap().id;
        graph.retain_nodes(|node| node == id);
        let base = &mut graph.node_mut(id).unwrap().base;
        base.size_mode = SizeMode::Absolute;
        base.size = [12, 11];
        base.format = OutputFormat::U16;

        let empty = Arc::new(NodeLibrary::default());
        let mut cpu = Session::with_library(pkg.clone(), Arc::clone(&empty));
        let mut gpu = Headless::new(Session::with_library(pkg, empty), Filesystem::Denied);
        let mut previous: Option<Vec<f32>> = None;

        for offset in [0.0, 0.1875] {
            let parameters = json!({"id": "edge_cut_offset", "value": [offset, 0.0]});
            commands::execute_request(&mut cpu, "graph.exposed.set", &parameters).unwrap();
            gpu.command_run("graph.exposed.set", parameters).unwrap();

            let reference = cpu.cook().image(id, 0).unwrap();
            let reply = gpu.command_run("graph.cook", json!({})).unwrap();
            let result = &reply["nodes"][0];
            assert_eq!(result["backend"], "gpu", "{reply}");
            assert_eq!(reply["gpuOperations"]["pixel_processor"], 1);
            assert_eq!(reply["gpuTransfers"]["inputUploadBytes"], 0);
            let got = gpu.session.cooked.image(id, 0).unwrap();

            assert_eq!((got.width(), got.height()), (4096, 2048));
            assert!(got.integer_sampling());
            assert_eq!(got.data(), reference.data());
            assert_ne!(got.get_gray(0, 0, false), got.get_gray(4095, 0, false), "the mask has a visible edge");
            if let Some(first) = previous.as_ref() {
                assert_ne!(got.data(), first.as_slice(), "changing the offset must move the edge");
            }

            previous = Some(got.data().to_vec());
        }
    }
}

#[test]
#[ignore = "requires a hardware compute adapter"]
fn clouds_2_draws_all_three_fx_maps_on_gpu() {
    check_clouds_2_gpu("sbs://noise_clouds_2_v2.sbs", true);
}

#[test]
#[ignore = "requires a hardware compute adapter"]
fn legacy_clouds_2_draws_all_three_fx_maps_on_gpu() {
    check_clouds_2_gpu("sbs://clouds_2.sbs", false);
}

fn check_clouds_2_gpu(path: &str, connected: bool) {
    use materialcraft_engine::{NodeLibrary, file_cmds};
    use std::sync::Arc;

    let mut cpu = Session::with_library(Package::new("Clouds 2"), Arc::new(NodeLibrary::default()));
    file_cmds::open_file(&mut cpu, path).unwrap();
    cpu.graph_mut().unwrap().size = [12; 2];
    let ids: Vec<_> =
        cpu.graph().unwrap().nodes.iter().filter(|node| node.def == "fx_map" || node.def == "output").map(|node| (node.id, node.def == "output")).collect();
    let mut gpu = Headless::new(Session::with_library(cpu.pkg.clone(), Arc::new(NodeLibrary::default())), Filesystem::Denied);

    for seed in [0, 1] {
        cpu.graph_mut().unwrap().seed = seed;
        gpu.session.graph_mut().unwrap().seed = seed;
        let start = std::time::Instant::now();
        cpu.cook();
        let cpu_time = start.elapsed();
        let start = std::time::Instant::now();
        let reply = gpu.command_run("graph.cook", json!({})).unwrap();
        let gpu_time = start.elapsed();
        eprintln!("{path} seed {seed}: CPU {cpu_time:?}, GPU {gpu_time:?}, {reply}");
        assert_eq!(reply["gpuOperations"]["fx_map"], 3, "{reply}");
        if connected {
            let reused = reply["nodes"].as_array().unwrap().iter().filter(|n| n["gpu"]["reusedInputBytes"].as_u64().is_some_and(|bytes| bytes > 0));
            assert_eq!(reused.count(), 2, "{reply}");
        }
        for (id, output) in &ids {
            let expected = cpu.cooked.image(*id, 0).unwrap();
            let actual = gpu.session.cooked.image(*id, 0).unwrap();
            assert_eq!(actual.data().len(), expected.data().len());
            let code = |sample: f32| (sample * 65535.0).round() as u32;
            let maximum = actual
                .data()
                .iter()
                .zip(expected.data())
                .map(|(&actual, &expected)| {
                    assert!(actual.is_finite() && expected.is_finite());
                    code(actual).abs_diff(code(expected))
                })
                .max()
                .unwrap_or_default();
            eprintln!("{id:?} maximum difference {maximum} U16 codes");

            // The legacy output combines all three maps through Blend and Levels
            let tolerance = if *output && !connected { 4 } else { 2 };
            assert!(maximum <= tolerance, "node {id:?}: max sample error {maximum} U16 codes");
        }
    }
}
