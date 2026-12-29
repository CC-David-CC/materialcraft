use super::*;
use materialcraft_engine::core::NodeId;
use serde_json::json;

/// Create a headless material editor for library interactions.
fn app() -> MaterialCraftApp {
    MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default())
}

/// Collect labels visible under the current library filter.
fn labels(app: &mut MaterialCraftApp) -> Vec<String> {
    let entries = app.session.library_entries();
    let target = LibraryTarget::of(app);
    visible(app, &entries, &target).order.iter().map(|&index| entries[index].label.clone()).collect()
}

#[test]
fn catalog_hits_share_entries_and_replaced_packages_release_them() {
    let mut app = app();
    let path = "sbs://test/replaced.sbs";

    for name in ["First", "Second", "Third"] {
        let catalog = entries(&mut app);
        assert!(Arc::ptr_eq(&catalog, &entries(&mut app)));
        let target = LibraryTarget::of(&app);
        let rows = visible(&mut app, &catalog, &target);
        assert!(Arc::ptr_eq(&rows, &visible(&mut app, &catalog, &target)));
        let previous = Arc::downgrade(&catalog);
        drop(catalog);

        // Through the engine's replace path, as a reload does: it is what tells the cache the sources changed
        let mut package = app.session.pkg.clone();
        package.dependencies.insert(path.into(), Arc::new(materialcraft_engine::core::Package::new(name)));
        materialcraft_engine::file_cmds::replace_package(&mut app.session, package, None);
        let replacement = entries(&mut app);

        assert!(previous.upgrade().is_none());
        assert!(!replacement.is_empty());
    }

    let last = Arc::downgrade(&entries(&mut app));
    drop(app);

    assert!(last.upgrade().is_none());
}

/// Open project graphs remain separate from reusable library entries.
#[test]
fn open_package_graphs_are_explorer_resources_not_library_entries() {
    let mut app = app();
    let mut graph = materialcraft_engine::core::Graph::new("Reusable source");
    graph.add_node("output", [0.0; 2]);
    app.session.pkg.graphs.push(graph);
    app.ui.library_search = "Reusable source".into();
    assert!(labels(&mut app).is_empty());
    app.ui.library_search.clear();
    app.ui.library_category = "@package".into();
    assert!(labels(&mut app).is_empty(), "an unknown category lists nothing");
    app.ui.library_category.clear();
    assert!(labels(&mut app).iter().any(|label| label == "Uniform color"));
}

/// Category filtering includes descendants and favorite toggles update membership.
#[test]
fn categories_include_their_sub_categories_and_favorites_follow_the_star() {
    let mut app = app();
    app.ui.library_category = "Functions".into();
    let functions = labels(&mut app);
    app.ui.library_category = "Functions/Constant".into();
    let constants = labels(&mut app);
    assert!(!constants.is_empty() && constants.len() < functions.len());
    assert!(constants.iter().all(|label| functions.contains(label)));

    app.ui.library_category = FAVORITES.into();
    assert!(labels(&mut app).is_empty());
    toggle_favorite(&mut app, "node:blur");
    toggle_favorite(&mut app, "sbs://functions.sbs#Functions/Math/Pi");
    assert_eq!(labels(&mut app), ["Blur", "Pi"]);
    toggle_favorite(&mut app, "node:blur");
    assert_eq!(labels(&mut app), ["Pi"]);
}

/// Tiles and list rows stay alphabetical across categories, favorites and search.
#[test]
fn library_previews_are_alphabetical_in_every_view() {
    let mut app = app();
    for (category, search) in [("", ""), ("Graph items", ""), ("Atomic nodes", ""), ("Functions", ""), ("", "uniform")] {
        app.ui.library_category = category.into();
        app.ui.library_search = search.into();
        let found = labels(&mut app);
        assert!(found.len() > 1);
        let keys: Vec<_> = found.iter().map(|label| tr(label).to_lowercase()).collect();
        assert!(keys.windows(2).all(|pair| pair[0] <= pair[1]), "{category}/{search}: {found:?}");
    }

    app.ui.library_show_missing = false;
    app.ui.library_show_other = false;
    let entries = app.session.library_entries();
    let target = LibraryTarget::of(&app);
    assert!(visible(&mut app, &entries, &target).order.iter().all(|&index| target.takes(&entries[index])));
}

/// Dot belongs to Graph items only, even where processors or FX-Maps have a routing operation.
#[test]
fn dot_is_only_listed_as_a_graph_item() {
    let mut app = app();
    for category in ["FX-Map nodes", "Function nodes/Control"] {
        app.ui.library_category = category.into();
        let found = labels(&mut app);
        assert!(!found.is_empty(), "{category} has entries");
        assert!(!found.iter().any(|label| label.to_lowercase().contains("dot")), "{category}: {found:?}");
    }
}

/// Both processor canvases accept samplers and keep material operations separate.
#[test]
fn processor_functions_take_operations_their_canvas_allows() {
    for definition in ["pixel_processor", "value_processor"] {
        let mut app = app();
        let owner = NodeId(app.run("graph.node.add", json!({"def": definition})).unwrap()["id"].as_u64().unwrap());
        app.function_editor =
            Some(crate::function::FunctionEditor::new(app.session.graph, owner, crate::function::FunctionTarget::Parameter("function".into())));
        let target = LibraryTarget::of(&app);
        let entries = app.session.library_entries();
        let find = |id: &str| entries.iter().find(|entry| entry.id == id).unwrap();

        for id in ["function:add", "function:samplelum", "function:samplecol", "sbs://functions.sbs#Functions/Math/Pi"] {
            assert!(target.takes(find(id)), "{definition}: {id}");
        }
        assert!(!target.takes(find("node:blur")));
        assert!(target.refusal(find("node:blur")).is_some());
    }
}

/// The shared Graph items remain available when hiding entries for other canvas types.
#[test]
fn graph_items_are_available_and_insertable_in_every_editor() {
    for kind in ["material", "function", "pixel_processor", "value_processor", "fx_map"] {
        let mut app = app();
        if kind == "function" {
            app.run("file.new", json!({"kind": "function"})).unwrap();
            app.function_editor = Some(crate::function::FunctionEditor::standalone(app.session.graph));
        } else if kind != "material" {
            let owner = NodeId(app.run("graph.node.add", json!({"def": kind})).unwrap()["id"].as_u64().unwrap());
            if kind == "fx_map" {
                app.pattern_editor = Some(crate::pattern::PatternEditor::new(app.session.graph, owner));
            } else {
                app.function_editor =
                    Some(crate::function::FunctionEditor::new(app.session.graph, owner, crate::function::FunctionTarget::Parameter("function".into())));
            }
        }
        app.ui.library_category = "Graph items".into();
        app.ui.library_show_other = false;
        assert_eq!(labels(&mut app), ["Comment", "Dot node", "Frame", "Pin"], "{kind}");
        let entries = app.session.library_entries();
        let target = LibraryTarget::of(&app);
        for entry in entries.iter().filter(|entry| entry.category == "Graph items") {
            assert!(target.takes(entry), "{kind}: {}", entry.label);
            add_entry(&mut app, entry);
        }
        let items = crate::annotation::target(&app).items(&app.session).unwrap();
        assert_eq!((items.comments.len(), items.frames.len(), items.pins.len()), (1, 1, 1), "{kind}");
    }
}

/// A drag from the library carries a node for the material canvases and an operation for the function canvas, each
/// only where the open graph takes it.
#[test]
fn drag_payloads_follow_the_canvas() {
    let mut app = app();
    let entries = app.session.library_entries();
    let find = |id: &str| entries.iter().find(|entry| entry.id == id).expect(id).clone();
    let (blur, add) = (find("node:blur"), find("function:add"));
    let material = LibraryTarget::of(&app);
    assert!(library_payload(&material, &blur).is_some());
    assert!(library_payload(&material, &add).is_none(), "an operation is no material drag");
    assert!(function_payload(&material, &add).is_none(), "the material graph takes no operation");

    let owner = NodeId(app.run("graph.node.add", json!({"def": "pixel_processor"})).unwrap()["id"].as_u64().unwrap());
    app.function_editor = Some(crate::function::FunctionEditor::new(app.session.graph, owner, crate::function::FunctionTarget::Parameter("function".into())));
    let function = LibraryTarget::of(&app);
    assert!(matches!(function_payload(&function, &add), Some(FunctionLibraryDrag::Operation(_))));
    assert!(function_payload(&function, &blur).is_none());
    assert!(library_payload(&function, &blur).is_none());
    let pi = find("sbs://functions.sbs#Functions/Math/Pi");
    assert!(matches!(function_payload(&function, &pi), Some(FunctionLibraryDrag::Instance { .. })));
}

mod panel {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{By, Queryable};

    use super::*;

    fn harness() -> Harness<'static, MaterialCraftApp> {
        let app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        let mut harness = Harness::builder().with_size(egui::vec2(1600.0, 960.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
            app
        });
        harness.run_steps(4);
        harness
    }

    fn click(h: &mut Harness<'static, MaterialCraftApp>, role: egui::accesskit::Role, label: &str) {
        h.get(By::new().role(role).label(label)).click();
        h.run_steps(3);
    }

    #[test]
    fn the_category_highlight_fills_the_same_row_as_hover_without_moving_it() {
        use egui::accesskit::Role;
        use egui_kittest::kittest::NodeT as _;

        fn highlight(shape: &egui::Shape, row: Rect) -> bool {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| highlight(shape, row)),
                egui::Shape::PaintChunk(shapes) => shapes.iter().any(|part| highlight(&part.shape, row)),
                egui::Shape::Rect(r) => {
                    r.fill == rgba_color(crate::appearance::graphite::ACCENT) && r.rect == row && r.corner_radius == egui::CornerRadius::ZERO
                }
                _ => false,
            }
        }

        let mut h = harness();
        let category = By::new().role(Role::TreeItem).label("Graph items");
        let bounds = h.get(category.clone()).rect();
        for (label, selected) in [("Graph items", true), ("Atomic nodes", false)] {
            click(&mut h, Role::TreeItem, label);
            let item = h.get(category.clone());
            assert_eq!(item.rect(), bounds);
            assert_eq!(item.accesskit_node().is_selected(), Some(selected));
            assert_eq!(h.output().shapes.iter().any(|part| highlight(&part.shape, bounds)), selected);
        }
    }

    /// The category tree selects a category on click, opens a closed group, and lists an open group's
    /// sub-categories.
    #[test]
    fn the_category_tree_selects_and_opens_groups() {
        fn branch_ink(shape: &egui::Shape, row: Rect) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Vec(items) => items.iter().find_map(|item| branch_ink(item, row)),
                egui::Shape::PaintChunk(items) => items.iter().find_map(|item| branch_ink(&item.shape, row)),
                egui::Shape::LineSegment { points: [a, b], stroke } if a.y == row.center().y && b.y == a.y && row.contains(*a) && b.x < row.center().x => {
                    Some(stroke.color)
                }
                _ => None,
            }
        }

        let mut h = harness();
        assert!(h.query_by_label("Blurs").is_none(), "a closed group hides its sub-categories");
        click(&mut h, egui::accesskit::Role::TreeItem, "Filters");
        assert_eq!(h.state().ui.library_category, "Filters");
        assert!(h.state().ui.library_expanded.contains("Filters"), "a click opens a closed group");

        let row = h.get(By::new().role(egui::accesskit::Role::TreeItem).label("Blurs")).rect();
        let ink = |h: &Harness<'static, MaterialCraftApp>| h.output().shapes.iter().find_map(|part| branch_ink(&part.shape, row));
        let env = Env::of_root(&h.ctx);
        assert_eq!(ink(&h), Some(rgba_color(env.tokens.color.line.control_edge)));
        click(&mut h, egui::accesskit::Role::TreeItem, "Blurs");
        assert_eq!(h.state().ui.library_category, "Filters/Blurs");
        assert_eq!(ink(&h), Some(rgba_color(env.tokens.color.text.on_selected)));

        click(&mut h, egui::accesskit::Role::TreeItem, "Filters");
        click(&mut h, egui::accesskit::Role::TreeItem, "Filters");
        assert!(!h.state().ui.library_expanded.contains("Filters"), "a click on the selected group closes it");
    }

    #[test]
    fn asset_hover_and_selection_fade_across_the_entire_cell_in_every_view() {
        use LibraryIcons::{Large, Medium, Small, Tiny};
        use egui::accesskit::Role;
        use egui_kittest::kittest::NodeT as _;

        fn fill(shape: &egui::Shape, cell: Rect) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Vec(items) => items.iter().find_map(|part| fill(part, cell)),
                egui::Shape::PaintChunk(items) => items.iter().find_map(|part| fill(&part.shape, cell)),
                egui::Shape::Rect(r) if r.rect == cell && r.fill.a() > 0 => Some(r.fill),
                _ => None,
            }
        }

        let mut h = harness();
        // Kittest starts with reduced motion. Here we want to observe the intermediate fills.
        h.ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
        h.state_mut().ui.library_search = "2 Pi".into();
        let item = By::new().role(Role::ListItem).label("2 Pi");
        let selected = rgba_color(Env::of_root(&h.ctx).tokens.color.state.selected);
        for (icons, list) in [(Large, false), (Medium, false), (Small, false), (Tiny, false), (Tiny, true)] {
            let prefs = &mut h.state_mut().ui.prefs;
            prefs.library_icons = icons;
            prefs.library_list = list;
            prefs.library_labels = true;
            h.run_steps(4);
            let cell = h.get(item.clone()).rect();
            let ink = |h: &Harness<'static, MaterialCraftApp>| {
                h.output().shapes.iter().find_map(|part| fill(&part.shape, cell)).unwrap_or(egui::Color32::TRANSPARENT)
            };
            let sample = |h: &mut Harness<'static, MaterialCraftApp>, phase: &str| {
                let start = ink(h);
                let mut intermediate = Vec::new();
                for _ in 0..9 {
                    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 0.05);
                    h.step();
                    intermediate.push(ink(h));
                }
                let end = ink(h);
                assert_ne!(start, end, "{phase} left fill unchanged in {icons:?}, list {list}");
                assert!(
                    intermediate.iter().any(|&color| color != start && color != end),
                    "instant {phase} in {icons:?}, list {list}: {start:?} -> {intermediate:?}"
                );
                end
            };
            let idle = ink(&h);
            h.get(item.clone()).hover();
            let hover = sample(&mut h, "hover");
            assert_eq!(hover, rgba_color(Env::of_root(&h.ctx).tokens.color.state.hover), "match the navigation hover in {icons:?}");
            assert_ne!(hover, selected);
            h.input_mut().events.extend([true, false].map(|pressed| egui::Event::PointerButton {
                pos: cell.center(),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }));
            assert_eq!(sample(&mut h, "selection"), selected);
            assert_eq!(h.get(item.clone()).accesskit_node().is_selected(), Some(true));
            h.event(egui::Event::PointerGone);
            h.state_mut().ui.library_selected = None;
            assert_eq!(sample(&mut h, "exit"), idle);
        }
    }

    /// Even a function the material graph cannot take keeps its caption legible on hover.
    #[test]
    fn entry_names_keep_primary_ink_before_during_and_after_hover_in_every_view() {
        use LibraryIcons::{Large, Medium, Small, Tiny};
        use egui::accesskit::Role;
        use egui_kittest::kittest::NodeT as _;

        fn caption(shape: &egui::Shape, row: Rect) -> Option<(egui::Color32, egui::FontFamily)> {
            match shape {
                egui::Shape::Vec(items) => items.iter().find_map(|item| caption(item, row)),
                egui::Shape::PaintChunk(items) => items.iter().find_map(|item| caption(&item.shape, row)),
                egui::Shape::Text(text) if text.galley.text() == "2 Pi" && row.contains(text.pos + text.galley.size() * 0.5) => {
                    let format = &text.galley.job.sections.first()?.format;
                    let color = if format.color == egui::Color32::PLACEHOLDER { text.fallback_color } else { format.color };
                    Some((text.override_text_color.unwrap_or(color), format.font_id.family.clone()))
                }
                _ => None,
            }
        }

        let mut h = harness();
        h.state_mut().ui.library_search = "2 Pi".into();
        let item = By::new().role(Role::ListItem).label("2 Pi");
        let env = Env::of_root(&h.ctx);
        let ink = rgba_color(env.tokens.color.text.normal);
        let regular = Some((ink, egui::FontFamily::Proportional));
        for (icons, list) in [(Large, false), (Medium, false), (Small, false), (Tiny, false), (Tiny, true)] {
            h.state_mut().ui.library_selected = None;
            let prefs = &mut h.state_mut().ui.prefs;
            prefs.library_icons = icons;
            prefs.library_list = list;
            prefs.library_labels = true;
            h.run_steps(4);
            let row = h.get(item.clone()).rect();
            let style = |h: &Harness<'static, MaterialCraftApp>| h.output().shapes.iter().find_map(|part| caption(&part.shape, row));
            assert_eq!(style(&h), regular, "view {icons:?}, list {list}");
            h.get(item.clone()).hover();
            h.run_steps(3);
            assert_eq!(style(&h), regular, "hover changed the label in view {icons:?}, list {list}");
            h.get(item.clone()).click();
            h.run_steps(4);
            assert_eq!(style(&h), regular, "selection in view {icons:?}, list {list}");
            assert_eq!(h.get(item.clone()).accesskit_node().is_selected(), Some(true));
            h.event(egui::Event::PointerGone);
            h.run_steps(4);
            assert_eq!(h.get(item.clone()).accesskit_node().is_selected(), Some(true));
            assert_eq!(style(&h), regular, "view {icons:?}, list {list}");
        }
    }

    #[test]
    fn selecting_a_wrapped_asset_keeps_each_line_centered_under_its_thumbnail() {
        use egui::accesskit::Role;
        use egui_kittest::kittest::NodeT as _;

        const ASSET: &str = "3D linear gradient";
        fn caption(shape: &egui::Shape, tile: Rect) -> Option<&egui::epaint::TextShape> {
            match shape {
                egui::Shape::Vec(items) => items.iter().find_map(|part| caption(part, tile)),
                egui::Shape::PaintChunk(items) => items.iter().find_map(|part| caption(&part.shape, tile)),
                egui::Shape::Text(text) if text.galley.text() == ASSET && tile.contains(text.pos) => Some(text),
                _ => None,
            }
        }

        let mut h = harness();
        h.state_mut().ui.library_search = "3D linear".into();
        let item = By::new().role(Role::ListItem).label(ASSET);
        for icons in [LibraryIcons::Medium, LibraryIcons::Large] {
            h.state_mut().ui.library_selected = None;
            let prefs = &mut h.state_mut().ui.prefs;
            prefs.library_list = false;
            prefs.library_labels = true;
            prefs.library_icons = icons;
            h.run_steps(4);

            let tile = h.get(item.clone()).rect();
            let lines = |h: &Harness<'static, MaterialCraftApp>| {
                let text = h.output().shapes.iter().find_map(|part| caption(&part.shape, tile)).expect("asset label");
                text.galley.rows.iter().map(|row| Rect::from_min_size(text.pos + row.pos.to_vec2(), row.size)).collect::<Vec<_>>()
            };
            let idle = lines(&h);
            h.get(item.clone()).click();
            h.run_steps(4);

            assert_eq!(h.get(item.clone()).accesskit_node().is_selected(), Some(true));
            assert!(idle.len() > 1);
            assert!(idle.iter().all(|line| (line.center().x - tile.center().x).abs() < 1.0));
            assert_eq!(lines(&h), idle, "selection moved a line in {icons:?}");
        }
    }

    /// The list view selects a row, stars it with the star button, adds it from its context menu, and the icon view
    /// marks the favourite.
    #[test]
    fn the_list_view_selects_stars_and_adds() {
        let mut h = harness();
        h.state_mut().ui.library_search = "blur".into();

        click(&mut h, egui::accesskit::Role::Button, "View modes");
        click(&mut h, egui::accesskit::Role::MenuItemRadio, "List Icons");

        assert!(h.state().ui.prefs.library_list);

        click(&mut h, egui::accesskit::Role::ListItem, "Blur");

        assert_eq!(h.state().ui.library_selected.as_deref(), Some("node:blur"));

        click(&mut h, egui::accesskit::Role::Button, "Add to favorites");

        assert!(h.state().ui.library_favorites.iter().any(|id| id == "node:blur"));
        assert!(h.query_all(By::new().label("Favorite")).next().is_some(), "the list view marks the favourite");

        let nodes = h.state().session.graph().expect("graph").nodes.len();
        h.get(By::new().role(egui::accesskit::Role::ListItem).label("Blur")).click_secondary();
        h.run_steps(3);
        click(&mut h, egui::accesskit::Role::MenuItem, "Add to graph");

        assert_eq!(h.state().session.graph().expect("graph").nodes.len(), nodes + 1);

        click(&mut h, egui::accesskit::Role::Button, "View modes");
        click(&mut h, egui::accesskit::Role::MenuItemRadio, "Large Icons");

        assert!(!h.state().ui.prefs.library_list);
        assert!(h.query_by_label("Blur, Favorite").is_some(), "the icon view badges the favourite");
    }
}

#[test]
fn each_view_is_smaller_than_the_one_before() {
    for large_points in [40.0, 68.0, 83.25] {
        for labels in [false, true] {
            let sides =
                [LibraryIcons::Large, LibraryIcons::Medium, LibraryIcons::Small, LibraryIcons::Tiny].map(|icons| picture_size(icons, labels, large_points).y);

            assert!(sides.windows(2).all(|pair| pair[0] > pair[1]), "Large, Medium, Small and Tiny shrink in turn: {sides:?}");
        }
        assert!(
            picture_size(LibraryIcons::Small, true, large_points).x > picture_size(LibraryIcons::Small, false, large_points).x,
            "a labelled Small cell holds its name beside the picture"
        );
    }
}

#[test]
fn large_library_tiles_follow_the_thumbnail_token() {
    use craft_ui::runtime::frame::{self, FrameInput};

    let ctx = egui::Context::default();
    MaterialCraftApp::install_headless_runtime(&ctx, None).expect("runtime");
    let measure = |large_points| {
        let mut root = crate::appearance::root_env(&crate::state::Prefs::default());
        let sizes = format!(r#"{{"all": {{"size.thumb.lg": {large_points}}}}}"#);
        root.sizes = Arc::new(craft_theme::AppSizes::parse(sizes.as_bytes()).expect("thumbnail size override"));
        frame::set_input(&ctx, FrameInput::new(root));
        let mut widths = [0.0; 2];

        let mut output = ctx.run_ui(Default::default(), |ui| {
            widths = [LibraryIcons::Large, LibraryIcons::Medium].map(|icons| pane_minimums(ui, icons, false).1);
        });
        output.textures_delta.clear();
        widths
    };

    let [large, medium] = measure(68.0);
    let [larger, same_medium] = measure(83.25);
    let [clamped_large, low_medium] = measure(40.0);

    assert!(larger > large && large > clamped_large, "only Large follows the token");
    assert_eq!(larger - large, 83.25 - 68.0, "the column widens by the same amount as the token");
    assert_eq!(medium, same_medium);
    assert!(clamped_large > low_medium, "a low override must keep Large wider than Medium");
}

#[test]
fn user_filters_keep_what_passes_every_rule_from_the_whole_library() {
    let mut app = app();
    let folder = app.ui.library_user.add_folder("Folder").expect("folder");
    let filter = app.ui.library_user.add_filter(&folder, "Filter").expect("filter");
    app.ui.library_category = filter.clone();

    assert!(labels(&mut app).len() > 100, "one empty rule keeps every entry");

    if let Some(rules) = app.ui.library_user.rules_mut(&filter) {
        rules[0].value = "BLUR".into();
        rules.push(FilterRule { scope: RuleScope::AtomicNode, ..FilterRule::default() });
    }

    let kept = labels(&mut app);

    assert!(kept.iter().any(|label| label == "Blur"), "case is ignored: {kept:?}");
    assert!(kept.iter().all(|label| label.to_lowercase().contains("blur")), "{kept:?}");

    app.ui.library_category = folder;

    assert!(labels(&mut app).is_empty(), "a folder shows nothing of its own");
}

#[test]
fn folders_and_filters_take_free_names_rename_and_go_with_what_they_hold() {
    let mut items = LibraryUserItems::default();
    let first = items.add_folder("Folder").expect("folder");
    let second = items.add_folder("Folder").expect("folder");
    let filter = items.add_filter(&first, "Filter").expect("filter");
    let other = items.add_filter(&first, "Filter").expect("filter");

    let name = |items: &LibraryUserItems, key: &str| items.get(key).map(|item| item.name.clone()).unwrap_or_default();
    assert_eq!((name(&items, &first), name(&items, &second)), ("Folder 1".into(), "Folder 2".into()));
    assert_eq!((name(&items, &filter), name(&items, &other)), ("Filter".into(), "Filter 2".into()));

    assert!(items.rename(&filter, "  Blurs  "));
    assert!(!items.rename(&filter, "   "), "an empty name changes nothing");
    assert_eq!(name(&items, &filter), "Blurs");

    assert!(items.remove(&first));
    assert!(items.get(&filter).is_none() && items.get(&other).is_none(), "a folder goes with its filters");
    assert!(items.get(&second).is_some());
}

#[test]
fn an_exhausted_saved_id_counter_keeps_folder_and_filter_keys_distinct() {
    let mut items: LibraryUserItems = serde_json::from_value(serde_json::json!({ "nextId": u32::MAX })).expect("saved library state");
    let first = items.add_folder("Folder").expect("first folder");

    let second = items.add_folder("Folder").expect("second folder");
    let filter = items.add_filter(&second, "Filter").expect("child filter");

    assert_ne!(first, second);
    assert_ne!(first, filter);
    assert_ne!(second, filter);
    assert_eq!(items.get(&filter).expect("filter by key").parent, second);

    assert!(items.remove(&second));
    assert!(items.get(&first).is_some());
    assert!(items.get(&filter).is_none());
}

#[test]
fn rules_compare_fields_without_case() {
    let entries = app().session.library_entries();
    let blur = entries.iter().find(|entry| entry.id == "node:blur").expect("blur");
    let rule = |field, matching, value: &str| FilterRule { field, matching, value: value.into(), ..FilterRule::default() };

    assert!(rule(RuleField::BaseName, RuleMatch::Equal, "BLUR").passes(blur, false));
    assert!(rule(RuleField::Label, RuleMatch::StartsWith, "bl").passes(blur, false));
    assert!(rule(RuleField::Url, RuleMatch::DoesNotContain, "sbs://").passes(blur, false));
    assert!(!rule(RuleField::Category, RuleMatch::NotEqual, &blur.category).passes(blur, false));
    assert!(!FilterRule { scope: RuleScope::Favorites, ..FilterRule::default() }.passes(blur, false), "Favorites takes starred entries only");
    assert!(FilterRule { scope: RuleScope::Favorites, ..FilterRule::default() }.passes(blur, true));
}

#[test]
fn base_name_rules_keep_every_placement_of_a_tagged_function() {
    use materialcraft_engine::core::{FunctionGraph, Graph, Package};

    let mut app = app();
    let name = "Tagged";
    let mut graph = Graph::new(name);
    graph.folder = "Functions/Math".into();
    graph.function = Some(FunctionGraph::default());
    graph.attributes.tags = "Comparison; Easing".into();
    let mut source = Package::new("Tagged functions");
    source.graphs.push(graph);
    app.session.pkg.dependencies.insert("sbs://tagged-functions.sbs".into(), Arc::new(source));
    let entries = app.session.library_entries();
    let placements: Vec<_> = entries.iter().filter(|entry| entry.label == name).collect();
    assert_eq!(placements.len(), 2);
    assert!(placements.iter().any(|entry| entry.id.contains("@Functions/Easings")));

    set_base_name_filter(&mut app, name);

    assert_eq!(labels(&mut app), [name, name]);
}

#[test]
fn base_name_rules_preserve_punctuation_in_graph_names() {
    use materialcraft_engine::core::{Graph, Package};

    let mut app = app();
    let name = "Material@v2:#end";
    let mut graph = Graph::new(name);
    graph.folder = "Materials/Metal".into();
    graph.attributes.label = "Polished Metal".into();
    graph.add_node("output", [0.0; 2]);
    let mut source = Package::new("Materials");
    source.graphs.push(graph);
    app.session.pkg.dependencies.insert("sbs://materials.sbs".into(), Arc::new(source));

    set_base_name_filter(&mut app, name);

    assert_eq!(labels(&mut app), ["Polished Metal"]);
}

fn set_base_name_filter(app: &mut MaterialCraftApp, name: &str) {
    let folder = app.ui.library_user.add_folder("Folder").expect("folder");
    let category = app.ui.library_user.add_filter(&folder, "Matching names").expect("filter");
    app.ui.library_user.rules_mut(&category).expect("rules")[0] =
        FilterRule { field: RuleField::BaseName, matching: RuleMatch::Equal, value: name.into(), ..FilterRule::default() };
    app.ui.library_category = category;
}

#[test]
fn filter_by_type_keeps_the_checked_graph_types_only() {
    let mut app = app();
    app.ui.library_types.functions = true;
    let entries = app.session.library_entries();
    let target = LibraryTarget::of(&app);
    let order = visible(&mut app, &entries, &target).order.clone();

    assert!(!order.is_empty());
    assert!(order.iter().all(|&index| entries[index].canvas == LibraryCanvas::Function), "only function entries stay");
}

#[test]
fn removing_a_folder_whose_saved_parents_loop_still_ends() {
    let mut items = LibraryUserItems::default();
    let first = items.add_folder("Folder").expect("folder");
    let second = items.add_folder("Folder").expect("folder");

    // A hand-edited window state that files each folder under the other
    items.items[0].parent = second.clone();
    items.items[1].parent = first.clone();

    assert!(items.remove(&first));
    assert!(items.items.is_empty());
}

#[test]
fn extension_rules_use_the_package_suffix_for_material_and_function_graphs() {
    let rule = FilterRule { field: RuleField::Extension, matching: RuleMatch::Equal, value: "sbs".into(), ..FilterRule::default() };
    let package = "sbs://library.v2/functions.sbs";
    let graph = "Functions/Math/Pi.v2";

    for item in
        [LibraryItem::Instance { package: package.into(), graph: graph.into() }, LibraryItem::FunctionInstance { package: package.into(), graph: graph.into() }]
    {
        let entry = LibraryEntry {
            id: format!("{package}#{graph}"),
            label: graph.into(),
            category: String::new(),
            description: String::new(),
            canvas: item.canvas(),
            item,
            missing: None,
            warning: None,
        };

        assert!(rule.passes(&entry, false));
    }
}
