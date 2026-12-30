use super::*;
use crate::explorer::invoke;
use crate::menus;
use crate::{MaterialCraftApp, UiState};
use serde_json::json;

#[test]
fn explorer_menus_enable_and_dispatch_by_target() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.run("folder.create", json!({"name": "Tools"})).unwrap();
    app.run("folder.create", json!({"parent": "Tools", "name": "Math"})).unwrap();
    app.run("folder.create", json!({"parent": "Resources", "name": "Masks"})).unwrap();
    app.run("file.new", json!({"folder": "Tools/Math", "kind": "function", "name": "Helper"})).unwrap();
    app.run("file.new", json!({"folder": "Tools", "template": "empty", "name": "Surface"})).unwrap();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2"/></svg>"#;
    let mask = materialcraft_engine::file_cmds::add_resource(&mut app.session, "Mask.svg", svg.to_vec(), None).unwrap();

    let document = app.session.document_id;
    let ctx = egui::Context::default();
    let graph = |app: &MaterialCraftApp, name: &str| app.session.pkg.graphs.iter().position(|graph| graph.name.ends_with(name)).unwrap();
    let folder = |path: &str| ExplorerTarget::Folder { document, path: path.into() };
    let helper = ExplorerTarget::Graph { document, index: graph(&app, "Helper") };
    let surface = ExplorerTarget::Graph { document, index: graph(&app, "Surface") };
    let package = ExplorerTarget::Package { document };
    let resource = ExplorerTarget::Resource { document, name: mask };

    // Resource folders have different creation rules from graph folders
    let new_rows = ["ui.newGraph", "ui.newFunctionGraph", "folder.create"];
    for target in [&package, &folder("Tools")] {
        for id in new_rows {
            assert!(offers(target, id), "{target:?} offers {id}");
        }
    }
    for target in [&folder("Resources"), &folder("Resources/Masks")] {
        assert!(offers(target, "folder.create"), "{target:?}");
        assert!(offers(target, "file.importBitmap") && offers(target, "file.importVector"), "{target:?}");
        for id in ["ui.newGraph", "ui.newFunctionGraph", "explorer.paste", "explorer.copy"] {
            assert!(!offers(target, id), "{target:?} must not offer {id}");
        }
    }
    for id in ["folder.rename", "folder.remove"] {
        assert!(!offers(&folder("Resources"), id), "the Resources root has no {id}");
        assert!(offers(&folder("Resources/Masks"), id));
        assert!(offers(&folder("Tools"), id));
        assert!(!offers(&package, id));
    }
    for target in [&helper, &surface] {
        for id in ["graph.open", "graph.rename", "graph.delete", "explorer.copy", "explorer.paste", menus::EXPLORER_COMPUTE] {
            assert!(offers(target, id), "{target:?} offers {id}");
        }
        assert!(!offers(target, "folder.create") && !offers(target, "package.close"));
    }
    assert!(offers(&package, "package.close") && offers(&package, "file.save"));
    assert!(offers(&resource, "graph.resource.add") && !offers(&resource, menus::EXPLORER_COMPUTE));
    assert!(!offers(&ExplorerTarget::Node { document, graph: 0, node: materialcraft_engine::core::NodeId(1) }, "graph.open"));
    assert!(!offers(&package, "") && !offers(&package, "no.such.command"));

    // The browser has no folders to show and no package files to open
    assert_eq!(offers(&package, menus::EXPLORER_SHOW_IN_FOLDER), !cfg!(target_arch = "wasm32"));
    assert_eq!(offers(&package, menus::EXPLORER_OPEN_DEPENDENCIES), !cfg!(target_arch = "wasm32"));

    invoke(&mut app, &ctx, resource.clone(), "graph.resource.add").unwrap();

    assert!(app.session.graph().unwrap().nodes.iter().any(|node| node.def == "svg"));

    invoke(&mut app, &ctx, helper.clone(), "explorer.copy").unwrap();
    invoke(&mut app, &ctx, folder("Tools"), "explorer.paste").unwrap();

    assert!(app.session.pkg.graph_by_name("Tools/Helper").is_some());

    let math = folder("Tools/Math");
    invoke(&mut app, &ctx, math.clone(), "ui.newFunctionGraph").unwrap();

    assert!(app.session.graph().unwrap().function.is_some());
    assert_eq!(app.session.graph().unwrap().folder, "Tools/Math");

    invoke(&mut app, &ctx, math.clone(), "ui.newGraph").unwrap();

    assert!(app.session.pkg.graph_by_name("Tools/Math/Untitled_Graph_1").is_some());

    invoke(&mut app, &ctx, math.clone(), "folder.create").unwrap();
    invoke(&mut app, &ctx, math, "folder.create").unwrap();

    assert!(app.session.pkg.folder_paths().contains("Tools/Math/Untitled_Folder_1"));
    assert!(app.session.pkg.folder_paths().contains("Tools/Math/Untitled_Folder_2"));
    assert!(!app.ui.windows.new_graph, "the New rows create without a prompt");

    // Reject unsupported actions before they can change the package
    let count = app.session.pkg.graphs.len();

    assert!(invoke(&mut app, &ctx, folder("Resources"), "ui.newGraph").is_err());
    assert!(invoke(&mut app, &ctx, resource, menus::EXPLORER_COMPUTE).is_err());
    assert_eq!(app.session.pkg.graphs.len(), count);
}
