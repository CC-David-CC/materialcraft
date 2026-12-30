use materialcraft_engine::{
    Session,
    core::{FunctionGraph, Graph, Package, Resource, ResourceBytes, Value},
    execute, file_cmds,
    formats::sbs,
};
use serde_json::json;

const TILE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2" fill="red"/></svg>"#;

#[test]
fn bundled_voronoi_bitmaps_load_the_shared_resource_and_survive_portable_saving() {
    let path = "sbs://noise_voronoi.sbs";
    let bytes = sbs::library::read(path).unwrap();
    let read = materialcraft_engine::formats::project::read(&bytes, path).unwrap();

    assert!(!read.warnings.iter().any(|warning| warning.contains("resource")), "{:?}", read.warnings);

    let bitmaps: Vec<_> = read.pkg.graphs.iter().flat_map(|graph| &graph.nodes).filter(|node| node.def == "bitmap").cloned().collect();

    assert_eq!(bitmaps.len(), 4);

    let expected = sbs::library::read("sbs://resources/perm.png").unwrap();
    for bitmap in &bitmaps {
        let Value::Text(name) = &bitmap.params["resource"] else { panic!("missing resource") };
        let resource = read.pkg.resource(name).unwrap();

        assert_eq!(resource.bytes.as_slice(), expected);
        assert_eq!(resource.source, "sbs://resources/perm.png");
    }

    // Exercise the repaired bitmaps independently of remaining Voronoi function limitations
    let mut package = Package::new("Resource regression");
    package.resources = read.pkg.resources;
    let mut graph = Graph::new("Bitmaps");
    for mut bitmap in bitmaps {
        bitmap.id = graph.add_node("bitmap", [0.0; 2]);
        *graph.nodes.last_mut().unwrap() = bitmap;
    }
    package.graphs.push(graph);
    let mut session = Session::with_library(package, std::sync::Arc::new(Default::default()));
    session.graph_mut().unwrap().size = [6; 2];
    let cooked = session.cook().clone();
    for node in &session.pkg.graphs[0].nodes {
        assert!(cooked.nodes[&node.id].error.is_none());

        let image = cooked.image(node.id, 0).unwrap();
        let low = image.data().iter().copied().fold(f32::INFINITY, f32::min);
        let high = image.data().iter().copied().fold(f32::NEG_INFINITY, f32::max);

        assert!(low.is_finite() && high.is_finite() && high > low);
    }

    let saved = file_cmds::save_bytes(&session).unwrap();
    let reopened = sbs::read_sbs(&saved, "relocated.sbs", &|_| None).unwrap();

    assert!(reopened.warnings.is_empty(), "{:?}", reopened.warnings);
    assert_eq!(reopened.pkg.resources[0].bytes.as_slice(), expected);
}

fn resource_package(source: &str) -> Package {
    let mut package = Package::new("Resource resolution");
    let mut graph = Graph::new("Constant");
    graph.function = Some(FunctionGraph::constant(Value::Float(0.5)));
    package.graphs.push(graph);
    let mut resource = Resource::new("Tile", "tile.svg", ResourceBytes::new(Vec::new()));
    resource.source = source.into();
    package.resources.push(resource);
    package
}

#[test]
fn moved_resource_uses_the_authorized_sibling_and_updates_its_source() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let package = sbs::write_sbs(&resource_package("old/tile.svg")).unwrap();
    let mut session = Session::new(Package::new("Initial"));
    let sibling = root.join("tile.svg");
    file_cmds::open_bytes_scoped(&mut session, &package, root.join("caller.sbs").to_str().unwrap(), &|file| {
        (std::path::Path::new(file) == sibling).then(|| TILE.to_vec())
    })
    .unwrap();

    assert!(session.load_warnings.is_empty(), "{:?}", session.load_warnings);

    let resource = session.pkg.resource("Tile").unwrap();
    assert_eq!(resource.bytes.as_slice(), TILE);
    assert_eq!(std::path::Path::new(&resource.source), sibling);
}

#[test]
fn library_resources_resolve_next_to_their_package() {
    with_library_files("library_resources_resolve_next_to_their_package", verify_library_resources);
}

fn with_library_files(test: &str, verify: fn(&std::path::Path)) {
    const CHILD_ROOT: &str = "MC_LINKED_RESOURCES_TEST_ROOT";
    if let Ok(root) = std::env::var(CHILD_ROOT) {
        verify(std::path::Path::new(&root));
        return;
    }

    // A child process isolates the library root without mutating the test runner's environment
    let root = std::env::temp_dir().join(format!("materialcraft-linked-resources-{}-{test}", std::process::id()));
    std::fs::create_dir_all(root.join("assets/sbs/resources")).unwrap();
    std::fs::create_dir_all(root.join("assets/sbs/nested/resources")).unwrap();
    std::fs::write(root.join("assets/sbs/resources/tile.svg"), TILE).unwrap();
    std::fs::write(root.join("assets/sbs/nested/resources/tile.svg"), TILE).unwrap();
    let package = sbs::write_sbs(&resource_package("resources/tile.svg")).unwrap();
    std::fs::write(root.join("assets/sbs/functions.sbs"), &package).unwrap();
    std::fs::write(root.join("assets/sbs/nested/source.sbs"), &package).unwrap();
    std::fs::write(
        root.join("assets/sbs/nested/caller.sbs"),
        r#"<package><dependencies>
        <dependency><filename v="source.sbs"/><uid v="7"/></dependency></dependencies><content>
        <function><identifier v="Caller"/><type v="256"/><paramValue><dynamicValue><rootnode v="1"/><paramNodes>
        <paramNode><uid v="1"/><function v="instance"/><type v="256"/><funcDatas><funcData><name v="instance"/>
        <constantValueString v="pkg:///Constant?dependency=7"/></funcData></funcDatas></paramNode>
        </paramNodes></dynamicValue></paramValue></function></content></package>"#,
    )
    .unwrap();

    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("linked_resources::{test}"), "--nocapture"])
        .env(CHILD_ROOT, &root)
        .env("MATERIALCRAFT_SBS_DIR", root.join("assets/sbs"))
        .status()
        .unwrap();
    std::fs::remove_dir_all(root).unwrap();

    assert!(status.success());
}

#[test]
fn saving_a_catalog_source_updates_open_callers() {
    with_library_files("saving_a_catalog_source_updates_open_callers", |root| {
        use materialcraft_engine::NodeLibrary;
        use std::sync::Arc;

        let alias = "sbs://nested/source.sbs";
        let source = root.join("assets/sbs/nested/source.sbs");
        let caller = root.join("caller.sbs");
        let original = std::fs::read_to_string(root.join("assets/sbs/nested/caller.sbs")).unwrap();
        std::fs::write(&caller, original.replace("source.sbs", alias)).unwrap();
        let check = |project, library, edited, expected| {
            let mut session = Session::with_library(project, library);
            file_cmds::open_file(&mut session, caller.to_str().unwrap()).unwrap();
            let document = session.document_id;
            file_cmds::open_file(&mut session, source.to_str().unwrap()).unwrap();
            let body = FunctionGraph::constant(Value::Float(edited));
            execute(&mut session, "graph.function.set", &json!({"function": body})).unwrap();
            execute(&mut session, "file.save", &json!({})).unwrap();
            session.activate_document(document).unwrap();
            let linked = &session.pkg.dependencies[alias].graphs[0];
            assert_eq!(linked.function.as_ref().unwrap().nodes[0].value, Some(Value::Float(expected)));
            assert_eq!(session.graph().unwrap().instances().next().unwrap().package, alias);
        };
        check(Package::new("Installed"), NodeLibrary::shared(), 0.375, 0.375);
        check(Package::new("Loaded by caller"), Arc::default(), 0.625, 0.625);
        let mut project = Package::new("Explicit override");
        project.dependencies.insert(alias.into(), Arc::new(resource_package("resources/tile.svg")));
        check(project, NodeLibrary::shared(), 0.75, 0.5);
    });
}

fn verify_library_resources(root: &std::path::Path) {
    let library =
        materialcraft_engine::NodeLibrary::load(&["sbs://nested/caller.sbs".into(), "sbs://nested/source.sbs".into(), "sbs://nested/source.sbs".into()]);
    assert!(library.warnings.is_empty(), "{:?}", library.warnings);
    assert_eq!(library.packages.len(), 2);
    assert!(library.packages.values().all(|package| package.dependencies.is_empty()), "shared sources must not be retained again inside each package");
    let mut session = Session::new(Package::new("Caller"));
    let library = session.pkg.dependencies.get("sbs://functions.sbs").unwrap();
    assert_eq!(library.resources[0].bytes.as_slice(), TILE);

    file_cmds::open_file(&mut session, "sbs://nested/source.sbs").unwrap();
    assert!(session.load_warnings.is_empty(), "{:?}", session.load_warnings);
    assert_eq!(session.pkg.resources[0].bytes.as_slice(), TILE);
    execute(&mut session, "file.reload", &json!({})).unwrap();
    assert_eq!(session.pkg.resources[0].bytes.as_slice(), TILE);

    let read = file_cmds::linked_files("sbs://nested/source.sbs");
    assert_eq!(read("resources/tile.svg").unwrap(), TILE);
    assert_eq!(read("sbs://resources/tile.svg").unwrap(), TILE);
    assert_eq!(read("../resources/tile.svg").unwrap(), TILE);
    assert!(read("../../private.svg").is_none());
    assert!(read("resources/absent.svg").is_none());

    // Native filesystem opens use the same shared root as alias opens, including nested packages
    let native = root.join("assets/sbs/nested/source.sbs");
    let native_read = file_cmds::linked_files(native.to_str().unwrap());
    assert_eq!(native_read("../resources/tile.svg").unwrap(), TILE);
    assert!(native_read("../../../outside.svg").is_none());
    let destination = root.join("assets/sbs/nested/saved.sbs");
    let linked = file_cmds::save_files_at(&session, destination.to_str().unwrap()).unwrap();
    assert_eq!(linked.files.len(), 1, "a library save retains links instead of copying resource bytes");
    let xml = linked.xml().unwrap();
    assert!(!std::str::from_utf8(xml).unwrap().contains("sbs://"));
    let links = sbs::read_sbs(xml, destination.to_str().unwrap(), &|_| None).unwrap();
    assert_eq!(links.pkg.resources[0].source, "resources/tile.svg", "library saves must use a relative resource path on every platform");
    let restored = sbs::read_sbs(xml, destination.to_str().unwrap(), &file_cmds::linked_files(destination.to_str().unwrap())).unwrap();
    assert!(restored.warnings.is_empty(), "{:?}", restored.warnings);
    assert_eq!(restored.pkg.resources[0].bytes.as_slice(), TILE);

    // Saving embeds loaded resources so a relocated package remains self-contained
    let saved = file_cmds::save_bytes(&session).unwrap();
    let reopened = sbs::read_sbs(&saved, "elsewhere/copy.sbs", &|_| None).unwrap();
    assert!(reopened.warnings.is_empty(), "{:?}", reopened.warnings);
    assert_eq!(reopened.pkg.resources[0].bytes.as_slice(), TILE);

    let source_document = session.document_id;
    execute(&mut session, "file.newPackage", &json!({})).unwrap();
    execute(&mut session, "file.new", &json!({"kind": "function"})).unwrap();
    execute(&mut session, "graph.instance.add", &json!({"document": source_document, "graph": "Constant"})).unwrap();
    let caller = file_cmds::save_bytes(&session).unwrap();
    let mut dependent = Session::new(Package::new("Dependent"));
    file_cmds::open_bytes(&mut dependent, &caller, Some(root.join("dependent.sbs").to_string_lossy().into_owned())).unwrap();
    assert_eq!(dependent.pkg.dependencies["sbs://nested/source.sbs"].resources[0].bytes.as_slice(), TILE);

    let missing = sbs::write_sbs(&resource_package("resources/absent.svg")).unwrap();
    file_cmds::open_bytes_linked(&mut session, &missing, Some("sbs://nested/missing.sbs".into()), &read).unwrap();
    assert!(session.pkg.resources[0].bytes.is_empty());
    assert_eq!(session.pkg.resources[0].source, "sbs://nested/resources/absent.svg");
    assert!(!session.load_warnings.is_empty());

    let local = root.join("caller.sbs");
    std::fs::write(&local, sbs::write_sbs(&resource_package("sbs://resources/tile.svg")).unwrap()).unwrap();
    file_cmds::open_file(&mut session, local.to_str().unwrap()).unwrap();
    assert_eq!(session.pkg.resources[0].bytes.as_slice(), TILE);
}

#[test]
fn reload_reuses_unchanged_packages_and_rechecks_missing_and_changed_sidecars() {
    with_library_files("reload_reuses_unchanged_packages_and_rechecks_missing_and_changed_sidecars", |root| {
        use materialcraft_engine::NodeLibrary;
        use std::sync::Arc;
        let old = NodeLibrary::shared();
        let key = "sbs://nested/source.sbs";
        let other = "sbs://functions.sbs";
        let unchanged = NodeLibrary::reload();
        assert!(Arc::ptr_eq(&old.packages[key], &unchanged.packages[key]));

        let tile = root.join("assets/sbs/nested/resources/tile.svg");
        std::fs::remove_file(&tile).unwrap();
        let missing = NodeLibrary::reload();
        assert!(!Arc::ptr_eq(&old.packages[key], &missing.packages[key]));
        let changed = std::str::from_utf8(TILE).unwrap().replace("red", "tan");
        assert_ne!(changed.as_bytes(), TILE);
        std::fs::write(&tile, &changed).unwrap();
        let restored = NodeLibrary::reload();
        assert_eq!(restored.packages[key].resources[0].bytes.as_slice(), changed.as_bytes());
        assert!(Arc::ptr_eq(&old.packages[other], &restored.packages[other]));

        let mut changed_source = resource_package("resources/tile.svg");
        changed_source.graphs[0].name = "Revised".into();
        std::fs::write(root.join("assets/sbs/nested/source.sbs"), sbs::write_sbs(&changed_source).unwrap()).unwrap();
        let revised = NodeLibrary::reload();
        assert!(revised.packages[key].graph_by_name("Revised").is_some());
        assert!(Arc::ptr_eq(&restored.packages[other], &revised.packages[other]));
    });
}

#[test]
fn a_nested_sbs_link_prefers_the_archive_and_falls_back_to_xml() {
    with_library_files("a_nested_sbs_link_prefers_the_archive_and_falls_back_to_xml", |root| {
        use materialcraft_engine::{NodeLibrary, formats::project::ProjectFiles};

        let uri = "sbs://nested/source.sbs";
        let archive = root.join("assets/sbs/nested/source.McRaFt");
        let mut package = resource_package("");
        package.graphs[0].name = "Archived".into();
        package.resources[0].bytes = ResourceBytes::new(TILE.to_vec());
        ProjectFiles::build(&package, "source.mcraft", true).unwrap().write_archive(&archive).unwrap();

        let library = NodeLibrary::shared();
        assert_eq!(sbs::library::files().iter().map(String::as_str).filter(|path| path.contains("nested/source.")).collect::<Vec<_>>(), [uri]);
        assert!(library.packages[uri].graph_by_name("Archived").is_some());
        assert_eq!(library.packages[uri].resources[0].bytes.as_slice(), TILE);

        let mut session = materialcraft_engine::new_session();
        file_cmds::open_file(&mut session, uri).unwrap();
        assert_eq!(session.path.as_deref(), Some(uri));
        assert_eq!(session.graph().unwrap().name, "Archived");

        let copy = root.join("assets/sbs/nested/copy.sbs");
        execute(&mut session, "file.saveCopyAs", &json!({"path": copy})).unwrap();
        std::fs::remove_file(archive).unwrap();
        let mut reopened = Session::with_library(Package::new("Reopened"), Default::default());
        file_cmds::open_file(&mut reopened, copy.to_str().unwrap()).unwrap();

        assert!(reopened.load_warnings.is_empty(), "{:?}", reopened.load_warnings);
        assert_eq!(reopened.pkg.resources[0].bytes.as_slice(), TILE);

        execute(&mut session, "file.reload", &json!({})).unwrap();

        assert_eq!(session.graph().unwrap().name, "Constant");
        assert_eq!(session.path.as_deref(), Some(uri));
    });
}

#[test]
fn saving_catalog_archives_releases_replaced_private_members() {
    with_library_files("saving_catalog_archives_releases_replaced_private_members", |root| {
        use materialcraft_engine::{NodeLibrary, core::GraphInstance, formats::project::ProjectFiles};
        use std::sync::Arc;

        let alias = "sbs://nested/source.sbs";
        let archive = root.join("assets/sbs/nested/source.mcraft");
        let project = |name: &str| {
            let mut child = Package::new("Private");
            child.graphs.push(Graph::new(name));
            let mut graph = Graph::new("Archive");
            let node = graph.add_node("graph_instance", [0.0; 2]);
            graph.node_mut(node).unwrap().instance = Some(GraphInstance {
                label: name.into(),
                package: "mcraft://legacy!/private.sbs".into(),
                graph: name.into(),
                inputs: Vec::new(),
                outputs: Vec::new(),
                defaults: Default::default(),
            });
            let mut package = Package::new("Archive");
            package.graphs.push(graph);
            package.dependencies.insert("mcraft://legacy!/private.sbs".into(), Arc::new(child));
            package
        };
        ProjectFiles::build(&project("First"), "package.sbs", false).unwrap().write_archive(&archive).unwrap();
        let mut session = Session::with_library(project("Second"), NodeLibrary::shared());
        let dependency = |session: &Session| session.pkg.dependencies[alias].graphs[0].instances().next().unwrap().package.clone();
        let first_member = dependency(&session);

        execute(&mut session, "file.saveAs", &json!({"path": archive})).unwrap();

        assert!(!session.pkg.dependencies.contains_key(&first_member));
        let second_member = dependency(&session);
        assert!(session.pkg.dependencies[&second_member].graph_by_name("Second").is_some());
        let previous_member = Arc::downgrade(&session.pkg.dependencies[&second_member]);

        let third = project("Third");
        session.pkg.graphs = third.graphs;
        session.pkg.dependencies.extend(third.dependencies);
        execute(&mut session, "file.save", &json!({})).unwrap();

        assert!(!session.pkg.dependencies.contains_key(&second_member));
        assert!(previous_member.upgrade().is_none());
        assert!(session.pkg.dependencies[&dependency(&session)].graph_by_name("Third").is_some());
    });
}
