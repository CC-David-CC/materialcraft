//! File ▸ New ▸ Graph: template cards, the size of the graph and the package it goes in

use egui::accesskit::{Action, Role};
use egui::emath::GuiRounding as _;
use egui::{Key, Pos2, vec2};
use egui_kittest::kittest::{By, NodeT as _, Queryable};
use egui_kittest::{Harness, HarnessBuilder};
use materialcraft_ui_egui::{MaterialCraftApp, UiState, menus};

fn harness() -> Harness<'static, MaterialCraftApp> {
    build(Harness::builder())
}

fn build(builder: HarnessBuilder<MaterialCraftApp>) -> Harness<'static, MaterialCraftApp> {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
    app.ui.windows.home = false;
    let mut harness = builder
        .with_size(vec2(1600.0, 960.0))
        .with_pixels_per_point(1.0)
        .with_context_setup(|ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).expect("runtime");
        })
        .build_ui_state(
            |ui, app: &mut MaterialCraftApp| {
                app.step(&ui.ctx().clone());
                app.draw(ui);
            },
            app,
        );
    harness.run_steps(6);
    harness
}

fn open(harness: &mut Harness<'static, MaterialCraftApp>, id: &str) {
    let context = harness.ctx.clone();
    menus::invoke(harness.state_mut(), &context, id);
    harness.run_steps(4);
}

#[test]
fn a_card_and_an_unlinked_size_make_the_graph_in_the_active_package() {
    let mut harness = harness();
    let packages = harness.state().session.open_packages().len();
    open(&mut harness, "ui.newGraph");

    let selected = harness.query_all(By::new().role(Role::ListItem)).filter(|card| card.accesskit_node().is_selected() == Some(true)).count();
    assert_eq!(selected, 1, "one template is selected before choosing another");
    assert_eq!(harness.state().ui.new_graph_package, None);
    harness.state_mut().ui.new_graph_package = Some(harness.state().session.document_id);
    // Different surface families can offer the same title.
    harness.get(By::new().role(Role::ListItem).label_contains("Subsurface – OpenPBR")).click();
    harness.run_steps(2);
    // The link toggle between the two side lists, under the name the app gives it
    harness.get(By::new().role(Role::Button).label("Keep the width and height the same")).click();
    harness.run_steps(2);
    harness.state_mut().ui.new_graph_size = 512;
    harness.state_mut().ui.new_graph_height = 2048;
    harness.get(By::new().role(Role::Button).label("Create")).click();
    harness.run_steps(6);

    let session = &harness.state().session;
    assert!(!harness.state().ui.windows.new_graph);
    assert_eq!(session.open_packages().len(), packages);
    assert_eq!(session.graph().unwrap().size, [9, 11]);
    let sample = materialcraft_engine::samples::template("layered_scatter", "Fixture", 9).unwrap();
    assert_eq!(session.graph().unwrap().nodes, sample.nodes);
}

#[test]
fn a_function_graph_can_go_in_a_new_package() {
    let mut harness = harness();
    let packages = harness.state().session.open_packages().len();
    open(&mut harness, "ui.newFunctionGraph");
    let dialog = harness.get_by_role_and_label(Role::Dialog, "New Function Graph");
    assert!(dialog.query_by_label("Graph name help").is_none());
    assert!(harness.query_by_label("Size").is_none(), "a function graph has no size");

    harness.state_mut().ui.new_graph_package = None;
    harness.get(By::new().role(Role::Button).label("Create")).click();
    harness.run_steps(6);

    let session = &harness.state().session;
    assert_eq!(session.open_packages().len(), packages + 1);
    assert!(session.graph().unwrap().function.is_some());
    for label in ["Tools", "Reset"] {
        assert!(harness.query_by_role_and_label(Role::Button, label).is_none());
    }
}

#[test]
fn switching_views_keeps_the_panorama_and_escape_restores_accepted_dimensions() {
    let mut harness = harness();
    let original = harness.state().ui.new_graph_template.clone();
    let height = harness.state().ui.new_graph_height;
    open(&mut harness, "ui.newGraph");
    harness.state_mut().ui.new_graph_category = Some("Environments".into());
    harness.run_steps(4);

    // A category switch hides the original card, so Enter must not create it
    assert!(harness.get_by_role_and_label(Role::Button, "Create").accesskit_node().is_disabled());
    harness.get(By::new().role(Role::ListItem).label_contains("Studio – HDRi")).click();
    harness.run_steps(3);
    harness.state_mut().ui.new_graph_list = true;
    harness.run_steps(3);

    let item = harness.get(By::new().role(Role::ListItem).label_contains("Studio – HDRi"));
    assert_eq!(item.accesskit_node().is_selected(), Some(true));
    assert_eq!(harness.state().ui.new_graph_size, 2 * harness.state().ui.new_graph_height);
    let link = By::new().role(Role::Button).label("Keep a 2:1 aspect ratio");
    harness.get(link).click();
    harness.run_steps(2);
    harness.state_mut().ui.new_graph_height = 32;
    harness.get_by_role_and_label(Role::Button, "Keep a 2:1 aspect ratio").click();
    harness.run_steps(3);
    assert_eq!(harness.state().ui.new_graph_size, 2 * harness.state().ui.new_graph_height);

    harness.get_by_role_and_label(Role::Button, "Cancel").focus();
    harness.run_steps(2);
    assert!(harness.get_by_role_and_label(Role::Button, "Cancel").is_focused());
    harness.key_press(egui::Key::Escape);
    harness.run_steps(4);
    assert!(!harness.state().ui.windows.new_graph);
    assert_eq!(harness.state().ui.new_graph_template, original);
    assert_eq!(harness.state().ui.new_graph_height, height);
}

#[test]
fn closing_the_destination_does_not_retarget_the_creation_form() {
    let mut harness = harness();
    let previous = harness.state().session.document_id;
    harness.state_mut().run("file.newPackage", serde_json::json!({"empty":true})).unwrap();
    let destination = harness.state().session.document_id;
    open(&mut harness, "ui.newGraph");
    assert_eq!(harness.state().ui.new_graph_package, None);
    harness.state_mut().ui.new_graph_package = Some(destination);
    harness.run_steps(3);
    assert_eq!(harness.state().ui.new_graph_package, Some(destination));

    harness.state_mut().run("package.close", serde_json::json!({"discard":true})).unwrap();
    harness.run_steps(4);

    assert_eq!(harness.state().session.document_id, previous);
    assert!(harness.get_by_role_and_label(Role::Button, "Create").accesskit_node().is_disabled());
    assert!(harness.query_all_by_label_contains("The selected package is closed").next().is_some());
    harness.state_mut().ui.new_graph_package = None;
    harness.run_steps(3);
    assert!(!harness.get_by_role_and_label(Role::Button, "Create").accesskit_node().is_disabled());
}

fn painted_rect(h: &Harness<'_, MaterialCraftApp>, matches: impl Fn(&egui::epaint::RectShape) -> bool) -> Option<egui::epaint::RectShape> {
    fn find(shape: &egui::Shape, matches: &impl Fn(&egui::epaint::RectShape) -> bool) -> Option<egui::epaint::RectShape> {
        match shape {
            egui::Shape::Vec(items) => items.iter().rev().find_map(|part| find(part, matches)),
            egui::Shape::PaintChunk(items) => items.iter().rev().find_map(|part| find(&part.shape, matches)),
            egui::Shape::Rect(r) if matches(r) => Some(r.clone()),
            _ => None,
        }
    }
    h.output().shapes.iter().rev().find_map(|part| find(&part.shape, &matches))
}

fn painted_fill(h: &Harness<'_, MaterialCraftApp>, matches: impl Fn(egui::Rect) -> bool) -> Option<egui::Color32> {
    painted_rect(h, |r| matches(r.rect) && r.fill.a() > 0).map(|r| r.fill)
}

#[test]
fn template_headings_use_library_rows_and_toggle_across_the_full_width() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
    app.ui.windows.home = false;
    let mut h = Harness::builder().with_size(vec2(1600.0, 960.0)).with_step_dt(1.0 / 120.0).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    // Kittest disables motion by default, which would hide an animated heading.
    h.ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
    h.run_steps(6);
    let library = h.get_by_role_and_label(Role::TreeItem, "Favorites").rect();
    h.hover_at(library.center());
    h.run_steps(1);
    let library_hover = painted_fill(&h, |rect| rect == library).expect("Library categories highlight immediately");
    open(&mut h, "ui.newGraph");
    // Let the window finish opening before measuring the first frame of row feedback.
    h.run_steps(36);
    let pane = h.get_by_role_and_label(Role::List, "Project templates").rect();
    let heading = h.get_by_role_and_label(Role::Button, "OpenPBR").rect();
    assert_eq!(heading.height(), library.height());
    assert_eq!(heading.left(), pane.left());
    let rest = painted_fill(&h, |rect| rect == heading);
    h.hover_at(heading.right_center() - vec2(2.0, 0.0));
    h.run_steps(1);
    let hover = painted_fill(&h, |rect| rect == heading);
    assert_eq!(hover, Some(library_hover));
    assert_ne!(hover, rest);
    h.run_steps(18);
    let bar = painted_rect(&h, |r| r.rect == heading && r.fill.a() > 0).expect("the whole category is highlighted");
    assert_eq!(bar.corner_radius, egui::CornerRadius::ZERO);
    assert!(bar.stroke.is_empty());
    assert_eq!(Some(bar.fill), hover, "the category highlight should not fade in");
    h.hover_at(heading.center_top() - vec2(0.0, heading.height()));
    h.run_steps(1);
    assert_eq!(painted_fill(&h, |rect| rect == heading), rest, "the highlight clears as soon as the pointer leaves");
    h.get_by_role_and_label(Role::Button, "OpenPBR").click();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::ListItem, "Base – OpenPBR").is_none());
    h.get_by_role_and_label(Role::Button, "OpenPBR").focus();
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::ListItem, "Base – OpenPBR").is_some());
}

#[test]
fn template_tiles_match_the_library_size_hover_and_selection() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
    app.ui.windows.home = false;
    app.ui.library_search = "2 Pi".into();
    app.ui.prefs.library_icons = materialcraft_ui_egui::state::LibraryIcons::Large;
    app.ui.prefs.library_labels = true;
    app.ui.prefs.library_list = false;
    let mut h = Harness::builder().with_size(vec2(1600.0, 960.0)).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    h.run_steps(6);

    let states = |h: &mut Harness<'static, MaterialCraftApp>, name: &str| {
        let cell = h.get_by_role_and_label(Role::ListItem, name).rect();
        let background = |h: &Harness<'static, MaterialCraftApp>| painted_fill(h, |rect| rect == cell);
        let idle = background(h);
        h.get_by_role_and_label(Role::ListItem, name).hover();
        h.run_steps(18);
        let hover = background(h).unwrap_or_else(|| panic!("hover should fill {name} at {cell:?}"));
        h.get_by_role_and_label(Role::ListItem, name).click();
        h.run_steps(18);
        let selected = background(h).unwrap_or_else(|| panic!("selection should fill {name} at {cell:?}"));
        assert_ne!(idle, Some(hover));
        assert_ne!(hover, selected);
        (cell.size(), idle, hover, selected)
    };
    let (size, idle, hover, selected) = states(&mut h, "2 Pi");
    assert!(idle.is_none(), "Library tiles rest on the canvas");
    open(&mut h, "ui.newGraph");
    let (template_size, rest, hovered, picked) = states(&mut h, "Subsurface – OpenPBR");
    assert!(rest.is_some_and(|fill| fill.is_opaque()), "the resting template fills its entire cell including the caption");
    assert_eq!((template_size, hovered, picked), (size, hover, selected));
}

#[test]
fn gallery_geometry_and_form_stay_visible_together() {
    let destination = std::env::var_os("MC_SNAPSHOT_DIR").map(std::path::PathBuf::from);
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.ui.prefs.appearance.mode = Some(craft_theme::ModeChoice::Dark);
    let builder = Harness::builder().with_size(vec2(1440.0, 960.0)).with_pixels_per_point(1.0);
    let builder = if destination.is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    h.run_steps(6);
    open(&mut h, "ui.newGraph");
    let tile = |title: &str| h.get(By::new().role(Role::ListItem).label_contains(title)).rect();
    let first = tile("Base – OpenPBR");
    let fourth = tile("Subsurface – OpenPBR");
    let fifth = tile("Fuzz – OpenPBR");
    assert!(first.width() > 0.0 && first.bottom() > fourth.top() && first.right() < fourth.left());
    assert!(first.bottom() < fifth.top() && fifth.left() < first.right());
    assert!(fourth.right() < h.get_by_role_and_label(Role::Label, "Graph name").rect().left());
    assert!(h.get_by_role_and_label(Role::Button, "Create").rect().top() > first.bottom());
    let pane = h.get_by_role_and_label(Role::List, "Project templates").rect();
    let canvas = painted_fill(&h, |r| r == pane).expect("template canvas");
    let top = painted_fill(&h, |r| r.bottom() == pane.top() && r.x_range() == pane.x_range()).expect("divider below the toolbar");
    let side = painted_fill(&h, |r| r.left() == pane.right() && r.top() < pane.top() && r.bottom() >= pane.bottom()).expect("divider beside the form");
    assert_ne!(top, canvas);
    assert_eq!(top, side);
    if destination.is_some() {
        capture(&mut h, "new-graph");
        h.get_by_role_and_label(Role::Button, "OpenPBR").hover();
        h.run_steps(18);
        capture(&mut h, "new-graph-category-hover");
        h.get_by_role_and_label(Role::ListItem, "Anisotropy – OpenPBR").hover();
        h.run_steps(18);
        capture(&mut h, "new-graph-tile-hover");
        h.get_by_role_and_label(Role::Label, "About Subsurface – OpenPBR").hover();
        h.run_steps(5);
        capture(&mut h, "new-graph-info-hover");
        h.hover_at(Pos2::ZERO);
        h.run_steps(3);
        h.get_by_role_and_label(Role::ListItem, "Sheen – Metallic Roughness").focus();
        h.run_steps(18);
        capture(&mut h, "new-graph-standard");
        h.get_by_role_and_label(Role::ListItem, "Generic Filter – TextureCraft").focus();
        h.run_steps(18);
        h.get_by_role_and_label(Role::ListItem, "Generic Filter – TextureCraft").hover();
        h.run_steps(18);
        capture(&mut h, "new-graph-filters");
        h.get_by_label("Project filter").click();
        h.run_steps(4);
        capture(&mut h, "new-graph-project-menu");
        h.get_by_label("All projects").click();
        h.run_steps(4);
        h.get_by_label("Template view").click();
        h.run_steps(4);
        capture(&mut h, "new-graph-view-menu");
        h.get_by_label("Compact list").click();
        h.run_steps(4);
        capture(&mut h, "new-graph-list");
        h.get_by_role_and_label(Role::ComboBox, "Category").click();
        h.run_steps(4);
        capture(&mut h, "new-graph-category-menu");
    }
}

fn capture(h: &mut Harness<'static, MaterialCraftApp>, name: &str) {
    use std::time::{Duration, Instant};
    let Some(directory) = std::env::var_os("MC_SNAPSHOT_DIR").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    let start = Instant::now();
    while h.state().ui.new_graph_previews_pending > 0 && start.elapsed() < Duration::from_secs(90) {
        std::thread::sleep(Duration::from_millis(50));
        h.run_steps(2);
    }
    super::spacing::record(h, &directory, name);
    h.render().unwrap().save(directory.join(format!("{name}.png"))).unwrap();
    std::fs::write(directory.join(format!("{name}-accessibility.txt")), format!("{:#?}", h.root())).unwrap();
    assert_eq!(h.state().ui.new_graph_previews_pending, 0, "missing pictures in {name}");
}

#[test]
fn smaller_scaled_gallery_keeps_actions_and_popups_inside_the_window() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.ui.prefs.appearance.mode = Some(craft_theme::ModeChoice::Dark);
    let builder = Harness::builder().with_size(vec2(680.0, 460.0)).with_pixels_per_point(1.5);
    let builder = if std::env::var_os("MC_SNAPSHOT_DIR").is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    h.run_steps(6);
    open(&mut h, "ui.newGraph");

    let room = h.ctx.content_rect();
    let form = h.get_by_role_and_label(Role::TextInput, "Graph name");
    assert!(form.is_focused());
    let left = form.rect().left();
    for (role, title) in [(Role::Button, "Create"), (Role::Button, "Cancel"), (Role::Label, "Graph name"), (Role::Button, "Template view")] {
        let action = h.get_by_role_and_label(role, title).rect();
        assert!(room.contains_rect(action), "{title} {action:?} outside {room:?}");
    }
    let tile = h.get_by_role_and_label(Role::ListItem, "Base – OpenPBR").rect();
    assert!(tile.right() < left && room.contains_rect(tile));
    capture(&mut h, "new-graph-compact");

    h.get_by_role_and_label(Role::Label, "Graph name").hover();
    h.run_steps(5);
    assert!(h.get_by_role_and_label(Role::TextInput, "Graph name").is_focused());
    assert!(h.query_by_label("Graph name help").is_none());
    assert!(h.query_by_role_and_label(Role::Button, "Learn more").is_none());
    h.get_by_role_and_label(Role::Label, "Graph name").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Leave the name empty").is_none());
    assert!(h.query_by_role_and_label(Role::Button, "Learn more").is_none());

    // Scroll a row into view at the bottom edge and open its details there
    h.get_by_role_and_label(Role::ListItem, "Sheen – Metallic Roughness").focus();
    h.run_steps(18);
    h.get_by_role_and_label(Role::Label, "About Sheen – Metallic Roughness").hover();
    h.run_steps(6);
    capture(&mut h, "new-graph-template-info");
    let outputs = h.get(By::new().role(Role::Label).label_contains("Outputs ·"));
    assert!(room.contains_rect(outputs.rect()));
    h.get_by_role_and_label(Role::Button, "Template view").click();
    h.run_steps(5);
    capture(&mut h, "new-graph-compact-menu");
    assert!(room.contains_rect(h.get_by_label("Directories").rect()));
}

#[test]
fn project_and_view_menus_find_a_package_template_and_show_its_dependencies() {
    let mut h = harness();
    h.state_mut()
        .run(
            "graph.attributes",
            serde_json::json!({
                "label":"Personal relief", "template":{"enabled":true, "category":"Tools","description":"Surface from this package"}
            }),
        )
        .unwrap();
    open(&mut h, "ui.newGraph");
    h.get_by_label("Project filter").click();
    h.run_steps(3);
    h.get_by_label("Personal projects").click();
    h.run_steps(3);
    assert!(h.query(By::new().role(Role::ListItem).label_contains("Base – OpenPBR")).is_none());
    h.get(By::new().role(Role::ListItem).label_contains("Personal relief")).click();
    h.run_steps(3);
    for view in ["Compact list", "Packages", "Directories", "Thumbnails"] {
        h.get_by_label("Template view").click();
        h.run_steps(3);
        h.get_by_label(view).click();
        h.run_steps(4);
        let selected = h.get(By::new().role(Role::ListItem).label_contains("Personal relief"));
        assert_eq!(selected.accesskit_node().is_selected(), Some(true), "{view}");
        if view == "Compact list" {
            let pane = h.get_by_role_and_label(Role::List, "Project templates").rect();
            assert!((selected.rect().left() - pane.left()).abs() <= 1.0, "the selected row includes the tree guide");
        }
    }
    let source = h.state().session.document_id;
    h.get_by_role_and_label(Role::Button, "Create").click();
    h.run_steps(5);
    assert_ne!(source, h.state().session.document_id);
    let copy = h.state().session.graph().unwrap();
    assert!(!copy.template.enabled);
    assert_eq!(copy.nodes, h.state().session.package(source).unwrap().graphs[0].nodes);
}

#[test]
fn graph_name_is_a_plain_caption_and_card_info_still_shows_real_outputs() {
    let mut h = harness();
    open(&mut h, "ui.newGraph");
    let caption = h.get_by_role_and_label(Role::Label, "Graph name");
    assert!(!caption.accesskit_node().data().supports_action(Action::Click));
    assert!(!caption.accesskit_node().data().supports_action(Action::Focus));
    caption.hover();
    h.run_steps(5);
    assert!(h.get_by_role_and_label(Role::TextInput, "Graph name").is_focused());
    assert!(h.query_by_label("Graph name help").is_none());
    assert!(h.query_by_label_contains("Leave the name empty").is_none());
    h.key_press(Key::Tab);
    h.run_steps(3);
    assert!(!h.get_by_role_and_label(Role::Label, "Graph name").is_focused());
    assert!(h.query_by_role_and_label(Role::Button, "Learn more").is_none());

    h.get_by_role_and_label(Role::Label, "About Base – OpenPBR").focus();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::Label, "About Base – OpenPBR").is_focused());
    assert!(h.query_by_role_and_label(Role::Button, "Learn more").is_none());
    assert!(h.query_by_label_contains("Outputs ·").is_some());
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(
        h.query_all_by_label_contains("Outputs")
            .any(|node| { node.accesskit_node().label().is_some_and(|label| label.contains("base_color") && label.contains("ambient_occlusion")) })
    );
    assert!(h.state().ui.windows.new_graph);

    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label_contains("Outputs ·").is_none());
    assert!(h.state().ui.windows.new_graph);
}

#[test]
fn hovering_info_leaves_the_template_alone_even_on_double_click() {
    for list in [false, true] {
        // Two pointer clicks need to fit inside the double click interval
        let mut h = build(Harness::builder().with_step_dt(1.0 / 60.0));
        open(&mut h, "ui.newGraph");
        h.state_mut().ui.new_graph_list = list;
        h.run_steps(4);
        let original = h.state().ui.new_graph_template.clone();
        let card = h.get_by_role_and_label(Role::ListItem, "Subsurface – OpenPBR");
        assert_eq!(card.accesskit_node().is_selected(), Some(false));
        let name = "About Subsurface – OpenPBR";
        let marker = h.get_by_role_and_label(Role::Label, name);
        assert!(!marker.accesskit_node().data().supports_action(Action::Click));
        assert!(card.rect().contains(marker.rect().center()));

        marker.hover();
        h.run_steps(3);
        assert!(h.query_by_label_contains("Outputs ·").is_some());
        for _ in 0..2 {
            h.get_by_role_and_label(Role::Label, name).click();
            h.run_steps(2);
            assert!(h.state().ui.windows.new_graph);
            assert_eq!(h.state().ui.new_graph_template, original);
            assert!(h.query_by_label_contains("Outputs ·").is_some());
        }

        h.hover_at(Pos2::ZERO);
        h.run_steps(5);
        assert!(h.query_by_label_contains("Outputs ·").is_none());
    }
}

#[test]
fn new_graph_remembers_the_template_view_after_cancel_and_create() {
    let mut h = harness();
    open(&mut h, "ui.newGraph");
    h.get_by_role_and_label(Role::Button, "Template view").click();
    h.run_steps(3);

    for (view, action) in [("Compact list", "Cancel"), ("Packages", "Create"), ("Directories", "Cancel"), ("Thumbnails", "Cancel")] {
        h.get_by_label(view).click();
        h.run_steps(4);
        h.get_by_role_and_label(Role::Button, action).click();
        h.run_steps(6);
        assert!(!h.state().ui.windows.new_graph);

        open(&mut h, "ui.newGraph");
        h.get_by_role_and_label(Role::Button, "Template view").click();
        h.run_steps(3);
        assert_eq!(h.get_by_label(view).accesskit_node().data().toggled(), Some(egui::accesskit::Toggled::True), "{view} after {action}");
    }
}

#[test]
fn search_and_input_edges_change_on_focus_and_stay_idle_on_hover() {
    fn edge(h: &Harness<'_, MaterialCraftApp>, field: egui::Rect) -> egui::Color32 {
        let rect = field.round_to_pixels(h.ctx.pixels_per_point());
        painted_rect(h, |r| r.rect == rect && !r.stroke.is_empty()).expect("field edge").stroke.color
    }
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
    app.ui.windows.home = false;
    let mut h = Harness::builder().with_size(vec2(1600.0, 960.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    h.run_steps(6);
    for name in ["Search the library", "Search in the graph", "Graph name"] {
        if name == "Graph name" {
            open(&mut h, "ui.newGraph");
        }
        h.get_by_role_and_label(Role::TextInput, name).focus();
        h.run_steps(4);
        let bounds = h.get_by_role_and_label(Role::TextInput, name).rect();
        let active = edge(&h, bounds);
        h.key_press(Key::Tab);
        h.hover_at(Pos2::ZERO);
        h.run_steps(4);
        let rest = edge(&h, bounds);
        assert_ne!(active, rest, "{name}");
        for pos in [bounds.left_center() + vec2(4.0, 0.0), bounds.center()] {
            h.hover_at(pos);
            h.run_steps(4);
            assert!(!h.get_by_role_and_label(Role::TextInput, name).is_focused());
            assert_eq!(edge(&h, bounds), rest, "{name} at {pos:?}");
        }
    }
}
