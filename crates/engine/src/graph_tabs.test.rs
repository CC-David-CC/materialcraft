use crate::{GraphTarget, Session, execute, new_session};
use serde_json::{Value, json};

fn run(session: &mut Session, id: &str, parameters: Value) -> Value {
    execute(session, id, &parameters).unwrap_or_else(|error| panic!("{id}: {error}"))
}

/// A package of four graphs with only the first one's tab open.
fn four_graphs() -> Session {
    let mut session = new_session();
    for _ in 0..3 {
        run(&mut session, "graph.duplicate", json!({"graph": 0}));
    }
    run(&mut session, "graph.open", json!({"graph": 0}));
    for tab in session.graph_tabs().into_iter().filter(|tab| tab.graph != 0) {
        run(&mut session, "graph.tab.close", json!({"graph": tab.graph}));
    }

    assert_eq!(session.graph_tabs().len(), 1);
    session
}

fn tab_names(session: &Session) -> Vec<String> {
    session.graph_tabs().into_iter().map(|tab| session.package(tab.document).unwrap().graphs[tab.graph].sbs_path()).collect()
}

#[test]
fn closing_the_open_graphs_tab_opens_its_neighbour_and_the_last_tab_stays_open() {
    let mut session = four_graphs();
    for graph in 1..3 {
        run(&mut session, "graph.open", json!({"graph": graph}));
    }

    assert_eq!(session.graph_tabs().iter().map(|tab| tab.graph).collect::<Vec<_>>(), [0, 1, 2]);

    run(&mut session, "graph.open", json!({"graph": 1}));
    run(&mut session, "graph.tab.close", json!({}));
    assert_eq!(session.graph, 2, "the tab after the closed one opens");
    run(&mut session, "graph.tab.close", json!({}));
    assert_eq!(session.graph, 0, "without a tab after it, the one before opens");

    assert!(execute(&mut session, "graph.tab.close", &json!({})).is_err(), "the last tab does not close");
    assert_eq!(session.graph_tabs(), [GraphTarget { document: session.document_id, graph: 0 }]);
}

#[test]
fn tabs_follow_their_graphs_through_removal_undo_and_rename() {
    let mut session = four_graphs();
    run(&mut session, "graph.open", json!({"graph": 2}));
    run(&mut session, "graph.open", json!({"graph": 3}));
    run(&mut session, "graph.tab.close", json!({"graph": 0}));
    let names = tab_names(&session);

    run(&mut session, "graph.delete", json!({"graph": 0}));
    assert_eq!(tab_names(&session), names, "removing an earlier graph moves the tabs with their graphs");
    run(&mut session, "edit.undo", json!({}));
    assert_eq!(tab_names(&session), names, "undo puts the graph back before the tabs' graphs");

    run(&mut session, "graph.rename", json!({"graph": 3, "name": "Renamed"}));
    assert_eq!(session.graph_tabs().len(), 2, "a renamed graph keeps its tab");
    assert!(tab_names(&session).iter().any(|name| name.ends_with("Renamed")));

    run(&mut session, "graph.delete", json!({}));
    assert_eq!(session.graph_tabs().len(), 1, "a removed graph's tab closes");
    assert_eq!(tab_names(&session), names[..1], "the open graph's tab closing with it opens its neighbour");
}

#[test]
fn tabs_span_packages_and_step_through_them() {
    let mut session = four_graphs();
    let first = session.document_id;
    run(&mut session, "file.newPackage", json!({"name": "Second"}));
    run(&mut session, "file.new", json!({"template": "empty", "name": "Other"}));
    let second = session.document_id;
    assert_ne!(first, second);
    let tabs = session.graph_tabs();
    assert_eq!(tabs[0].document, first);
    assert!(tabs.len() > 1 && tabs[1..].iter().all(|tab| tab.document == second), "the new package's graphs get tabs after the first package's");

    run(&mut session, "graph.tab.next", json!({}));
    assert_eq!(session.document_id, first, "the next tab wraps to the first and opens its package");
    run(&mut session, "graph.tab.previous", json!({}));
    assert_eq!(session.document_id, second);

    run(&mut session, "graph.open", json!({"document": first, "graph": 1}));
    assert_eq!((session.document_id, session.graph), (first, 1));
    assert_eq!(session.graph_tabs().len(), tabs.len() + 1);

    run(&mut session, "package.close", json!({"document": second, "discard": true}));
    assert!(session.graph_tabs().iter().all(|tab| tab.document == first), "a closed package's tabs close");
}

#[test]
fn a_command_that_passes_through_a_package_does_not_reopen_its_closed_tab() {
    let mut session = four_graphs();
    let first = session.document_id;
    run(&mut session, "file.newPackage", json!({"name": "Second"}));
    run(&mut session, "graph.tab.close", json!({"document": first, "graph": 0}));
    assert!(session.graph_tabs().iter().all(|tab| tab.document != first));

    run(&mut session, "file.new", json!({"template": "empty", "name": "Added", "document": first}));
    let reopened: Vec<_> = session.graph_tabs().into_iter().filter(|tab| tab.document == first).collect();
    assert_eq!(reopened, [GraphTarget { document: first, graph: session.graph }], "only the new graph gets a tab in that package");
}

#[test]
fn removing_the_open_graph_keeps_its_package_active() {
    let mut session = four_graphs();
    let first = session.document_id;
    run(&mut session, "graph.open", json!({"graph": 1}));
    run(&mut session, "file.newPackage", json!({"name": "Second"}));
    run(&mut session, "graph.open", json!({"document": first, "graph": 2}));
    run(&mut session, "graph.tab.close", json!({"graph": 1}));

    // Tabs: the first package's graph 0, the second package's graph, then the first package's graph 2 (open)
    assert_eq!(session.graph_tabs().iter().map(|tab| tab.document == first).collect::<Vec<_>>(), [true, false, true]);
    let neighbour = session.package(first).unwrap().graphs[0].sbs_path();

    run(&mut session, "graph.delete", json!({}));
    assert_eq!(session.document_id, first, "the removed graph's package stays active, so undo acts on it");
    assert_eq!(session.graph().unwrap().sbs_path(), neighbour, "the nearest tab of the same package opens");
}

#[test]
fn removing_the_open_graph_opens_its_neighbour_tab_even_when_another_tab_takes_its_index() {
    let mut session = four_graphs();
    run(&mut session, "graph.open", json!({"graph": 3}));
    run(&mut session, "graph.tab.close", json!({"graph": 0}));
    run(&mut session, "graph.open", json!({"graph": 0}));
    run(&mut session, "graph.open", json!({"graph": 2}));
    assert_eq!(session.graph_tabs().iter().map(|tab| tab.graph).collect::<Vec<_>>(), [3, 0, 2]);
    let neighbour = session.pkg.graphs[0].sbs_path();

    run(&mut session, "graph.delete", json!({}));
    assert_eq!(session.pkg.graphs[session.graph].sbs_path(), neighbour, "the tab beside the removed one opens, not the graph moved into its index");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn reloading_the_same_number_of_graphs_follows_paths_and_drops_removed_tabs() {
    let mut session = four_graphs();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("replacement.mcraft");
    let mut replacement = four_graphs();
    replacement.pkg.graphs.swap(1, 2);
    replacement.pkg.graphs[3].name = "Different".into();
    run(&mut replacement, "file.saveAs", json!({"path": path}));
    run(&mut session, "graph.open", json!({"graph": 1}));
    run(&mut session, "graph.open", json!({"graph": 3}));
    run(&mut session, "graph.open", json!({"graph": 0}));
    let names = tab_names(&session);
    session.path = Some(path.display().to_string());

    run(&mut session, "file.reload", json!({"discard": true}));

    assert_eq!(tab_names(&session), names[..2]);
    assert_eq!(session.graph_tabs()[1].graph, 2);
}
