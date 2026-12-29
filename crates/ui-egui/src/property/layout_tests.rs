//! Opening resource pickers from node properties.

use std::sync::Arc;

use crate::{MaterialCraftApp, UiState};
use craft_host::{PickKind, Picked, ScriptedFiles};
use craft_ui::runtime::env::Env;
use craft_ui::style::rgba_color;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable};
use serde_json::json;

/// The panel's width, as narrow as a docked Properties panel usually is.
const WIDTH: f32 = 320.0;

/// The Properties panel showing what `app` inspects. Set `MC_SNAPSHOT_DIR` to also render it to `<dir>/properties-<name>.png`.
fn panel(app: MaterialCraftApp, name: &str) -> Harness<'static, MaterialCraftApp> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(WIDTH, 1600.0))
        .with_pixels_per_point(1.0)
        .with_context_setup(super::input::install_decimal_point_runtime)
        .build_ui_state(|ui, app: &mut MaterialCraftApp| super::show(app, ui), app);

    harness.run();
    snapshot(&mut harness, name);
    harness
}

fn snapshot(harness: &mut Harness<'_, MaterialCraftApp>, name: &str) {
    if let Some(dir) = std::env::var_os("MC_SNAPSHOT_DIR") {
        let tree = harness
            .query_all(By::new())
            .map(|n| {
                let a = n.accesskit_node();
                format!("{:?} {:?} {:?} {:?} {:?}", a.role(), a.label(), n.value(), a.data().toggled(), a.data().bounds())
            })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(std::path::Path::new(&dir).join(format!("properties-{name}.txt")), tree).unwrap();
        let image = harness.render().expect("render");
        image.save(std::path::Path::new(&dir).join(format!("properties-{name}.png"))).expect("save");
    }
}

#[test]
fn the_active_graph_inspector_reflects_command_edits_and_undo_without_pointer_input() {
    let mut h = panel(MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default()), "graph-seed");
    let seed = |h: &Harness<'_, MaterialCraftApp>| h.get_by_role_and_label(Role::Slider, "Random seed").accesskit_node().numeric_value().unwrap();
    h.run_steps(3);
    let original = seed(&h);
    let changed = original + 73.0;
    h.state_mut().run("graph.seed", json!({"seed": changed as i64})).unwrap();
    h.run_steps(2);
    assert_eq!(seed(&h), changed);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(seed(&h), original);
}

fn verify_resource_picker(node_definition: &str, import_label: &str, other_label: &str, expected_extension: &str, other_extension: &str) {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.host = Arc::new(app.host.with_files(files.clone()));
    let id = app.run("graph.node.add", json!({"def": node_definition})).unwrap()["id"].as_u64().unwrap();
    app.run("graph.select", json!({"ids": [id]})).unwrap();
    let mut harness = panel(app, node_definition);
    let button = |label| By::new().role(Role::Button).label(crate::i18n::tr(label));

    harness.get(button(import_label)).focus();
    harness.run();
    assert!(harness.get(button(import_label)).is_focused());
    assert!(harness.query(button(other_label)).is_none());

    harness.key_press(egui::Key::Enter);
    harness.run();

    let requests = files.requests();
    let [request] = requests.as_slice() else { panic!("expected one file picker, got {requests:?}") };

    let mut extensions = request.filters.iter().flat_map(|filter| &filter.extensions);
    assert_eq!(request.kind, PickKind::Open);
    assert!(extensions.clone().any(|extension| extension == expected_extension), "{request:?}");
    assert!(!extensions.any(|extension| extension == other_extension), "{request:?}");

    assert!(files.answer(Picked::Cancelled).is_some());
    crate::native_dialogs::poll(harness.state_mut());
    assert!(!crate::native_dialogs::pending(harness.state()));
}

#[test]
fn svg_resource_picker_opens_an_svg_file_dialog() {
    verify_resource_picker("svg", "Import SVG...", "Import bitmap...", "svg", "png");
}

#[test]
fn bitmap_resource_picker_opens_a_bitmap_file_dialog() {
    verify_resource_picker("bitmap", "Import bitmap...", "Import SVG...", "png", "svg");
}

/// The Properties panel for a node of `def` in a material graph.
fn node_of(def: &str) -> Harness<'static, MaterialCraftApp> {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let id = app.run("graph.node.add", json!({"def": def})).unwrap()["id"].as_u64().unwrap();
    app.run("graph.select", json!({"ids": [id]})).unwrap();
    panel(app, def)
}

#[test]
fn subgraph_editors_align_with_material_parameter_fields() {
    use materialcraft_engine::core::{FunctionGraph, NodeId, PatternGraph, PatternNodeKind, Value};

    let material = node_of("blur");
    let reference = material.get_by_role_and_label(Role::ComboBox, "Output format").rect();

    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.run("file.new", json!({"kind":"function"})).unwrap();
    let mut graph = FunctionGraph::default();
    let source = graph.add_constant(Value::Float4([0.5; 4]));
    let id = graph.add("swizzle4", &[source], Some(Value::Int4([0, 1, 2, 3])));
    app.run("graph.function.set", json!({"function":graph})).unwrap();
    let mut editor = crate::function::FunctionEditor::standalone(app.session.graph);
    editor.selection = vec![id];
    app.function_editor = Some(editor);
    let function = panel(app, "swizzle");
    assert!(function.query(By::new().role(Role::Label).label_contains(&format!("#{source}"))).is_none());
    let axes = ["X", "Y", "Z", "W"].map(|name| function.get_by_role_and_label(Role::ComboBox, name).rect());
    for axis in axes {
        assert_eq!(axis.x_range(), reference.x_range());
    }
    for pair in axes.windows(2) {
        assert!(pair[1].top() - pair[0].bottom() > pair[0].height(), "leave room for the next caption and divider");
    }

    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let owner = NodeId(app.run("graph.node.add", json!({"def":"fx_map"})).unwrap()["id"].as_u64().unwrap());
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let child = pattern.add(PatternNodeKind::Switch).unwrap();
    pattern.nodes[0].children[0] = Some(child);
    let mut editor = crate::pattern::PatternEditor::new(app.session.graph, owner);
    editor.selection = vec![pattern.nodes[0].id];
    app.run("graph.pattern.set", json!({"id":owner.0,"pattern":pattern})).unwrap();
    app.pattern_editor = Some(editor);
    let fx = panel(app, "quadrant");
    assert!(fx.query(By::new().role(Role::Label).label_contains(&format!("#{child}"))).is_none());
    assert!(fx.query_by_role_and_label(Role::Label, "Root node").is_none());
    assert!(fx.query(By::new().role(Role::Label).label_contains("Unconnected")).is_none());
    let field = fx.get_by_role_and_label(Role::ComboBox, "Pattern").rect();
    assert_eq!(field.x_range(), reference.x_range());
}

/// The real dock shares pointer handling among its controls. A standalone panel misses the
/// brief popup on the first pressed frame, as does checking only after the button comes up.
#[test]
fn inherited_dropdowns_stay_closed_on_press_and_allow_picks_once_absolute() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
    app.ui.windows.home = false;
    app.ui.library_category = crate::library::FAVORITES.into();
    app.ui.library_editor = true;
    let id = app.run("graph.node.add", json!({"def":"bitmap"})).unwrap()["id"].as_u64().unwrap();
    app.run("graph.select", json!({"ids": [id]})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1440.0)).build_eframe(move |cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    h.run_steps(6);
    // The first three are inherited. The bitmap's Stretch resize mode disables the entire Alignment row.
    // Field is the read-only Library filter, outside the Properties panel's disabled row.
    for label in ["Output format", "Pixel ratio", "Tiling mode", "Alignment", "Field"] {
        let field = h.get_by_role_and_label(Role::ComboBox, label);
        assert!(field.accesskit_node().is_disabled(), "{label} should be disabled");
        let bounds = field.rect();
        let pos = bounds.center();
        h.event(egui::Event::PointerMoved(pos));
        h.run_steps(6);
        let accent = rgba_color(Env::of_root(&h.ctx).tokens.color.line.focus);
        assert!(!painted_rects(&h, bounds).iter().any(|r| !r.stroke.is_empty() && r.stroke.color == accent), "{label} lit up while disabled");
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.step();
            assert!(h.query_by_role_and_label(Role::ListBox, label).is_none(), "{label} opened while disabled");
        }
    }

    h.get_by_role_and_label(Role::Button, "Tiling mode inheritance: Relative to parent").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::MenuItemRadio, "Absolute").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ComboBox, "Tiling mode").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "No tiling").click();
    h.run_steps(3);
    assert_eq!(h.state().session.graph().unwrap().node(materialcraft_engine::core::NodeId(id)).unwrap().base.tiling, [false, false]);
}

#[test]
fn section_bands_keep_titles_and_disclosures_readable_in_each_theme() {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::layout_components::Stack;

    let ctx = egui::Context::default();
    MaterialCraftApp::install_headless_runtime(&ctx, None).unwrap();
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    for (pair, mode) in crate::appearance::brightness_choices() {
        app.ui.prefs.appearance.theme = Some(pair);
        app.ui.prefs.appearance.mode = Some(mode);
        eframe::App::raw_input_hook(&mut app, &ctx, &mut egui::RawInput::default());
        let mut ratios = None;
        // The token check has no renderer to consume the font atlas upload.
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let themes = crate::appearance::inspector_themes(ui, &app.ui.prefs);
            Stack::new().theme(themes.header).show(ui, |ui, _| {
                let env = Env::of(ui);
                let colors = &env.tokens.color;
                let contrast = |ink| craft_theme::contrast_ratio(ink, colors.surface.background);
                let dock = craft_theme::contrast_ratio(crate::appearance::dock_title_ink(&env, true), crate::appearance::dock_title_fill(&env));
                ratios = Some((dock, contrast(colors.text.normal), contrast(colors.text.muted)));
            });
        })
        .textures_delta
        .clear();
        let (dock, title, disclosure) = ratios.unwrap();
        assert!(dock >= 4.5 && title >= 4.5 && disclosure >= 3.0, "{mode:?} dock {dock}, title {title}, disclosure {disclosure}");
    }
}

fn divider_rows(h: &Harness<'_, MaterialCraftApp>, bounds: egui::Rect) -> Vec<f32> {
    fn rules(shape: &egui::Shape, width: f32, rows: &mut Vec<f32>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| rules(shape, width, rows)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|part| rules(&part.shape, width, rows)),
            egui::Shape::LineSegment { points: [a, b], .. } if a.y == b.y && (a.x - b.x).abs() > width * 0.8 => rows.push(a.y),
            _ => {}
        }
    }

    let mut rows = Vec::new();
    for part in &h.output().shapes {
        rules(&part.shape, bounds.width(), &mut rows);
    }
    rows.retain(|y| bounds.y_range().contains(*y));
    rows
}

fn graphite_node(def: &str) -> Harness<'static, MaterialCraftApp> {
    graphite_node_with_accent(def, crate::theme::Accent::Theme)
}

fn graphite_node_with_accent(def: &str, accent: crate::theme::Accent) -> Harness<'static, MaterialCraftApp> {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.run("graph.node.add", json!({"def": def})).unwrap();
    app.ui.prefs.accent = accent;
    let prefs = app.ui.prefs.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(WIDTH, 1200.0))
        .with_context_setup(move |ctx| {
            MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            craft_ui::shell::embed::before_input(ctx, |_| craft_ui::runtime::frame::FrameInput::new(crate::appearance::root_env(&prefs)));
        })
        .build_ui_state(|ui, app: &mut MaterialCraftApp| super::show(app, ui), app);
    h.run();
    h
}

#[test]
fn inline_input_modes_stack_beside_the_channels_and_keep_the_stored_value() {
    #[cfg(not(target_arch = "wasm32"))]
    let _guard = std::env::var_os("MC_SNAPSHOT_DIR").map(|_| crate::native_adapter_guard());
    for (def, channel) in [("input_grayscale", "Grayscale"), ("input_color", "Alpha")] {
        let mut h = graphite_node(def);
        let id = h.state().session.selection[0];
        let params = |app: &MaterialCraftApp| app.session.graph().unwrap().node(id).unwrap().params.clone();
        let before = params(h.state());
        for width in [245.0, 480.0] {
            h.set_size(egui::vec2(width, 1900.0));
            h.run();
            snapshot(&mut h, &format!("{def}-{width}"));

            let [srgb, float] = ["sRGB", "Float"].map(|name| h.get_by_role_and_label(Role::CheckBox, name).rect());
            let slider = h.get_by_role_and_label(Role::Slider, channel).rect();
            assert_eq!(srgb.left(), float.left());
            assert!(srgb.bottom() < float.top(), "{def} at {width}: {srgb:?} and {float:?}");
            assert!(float.right() < slider.left() && h.ctx.content_rect().contains_rect(slider));
            let [metadata, inputs] = ["Add metadata", "Add value input"].map(|name| h.get_by_role_and_label(Role::Button, name).rect());
            assert_eq!(metadata.x_range(), inputs.x_range());
            assert_eq!(metadata.height(), inputs.height());

            let toggle = |h: &Harness<'_, MaterialCraftApp>| h.get_by_role_and_label(Role::CheckBox, "Float").accesskit_node().data().toggled();
            let checked = toggle(&h);
            h.get_by_role_and_label(Role::CheckBox, "Float").focus();
            h.run();
            h.key_press(egui::Key::Space);
            h.run();

            assert_ne!(toggle(&h), checked);
            assert_eq!(params(h.state()), before);
        }
    }
}

#[test]
fn input_sections_align_fields_and_remove_actions_with_the_other_properties() {
    #[cfg(not(target_arch = "wasm32"))]
    let _guard = std::env::var_os("MC_SNAPSHOT_DIR").map(|_| crate::native_adapter_guard());
    for def in ["input_grayscale", "pixel_processor"] {
        let mut h = graphite_node(def);
        let id = h.state().session.selection[0];
        h.set_size(egui::vec2(245.0, 2200.0));
        h.state_mut().run("graph.node.value_input", json!({"id":id,"name":"strength","type":"Float"})).unwrap();
        h.run();
        snapshot(&mut h, &format!("{def}-populated"));

        let name = h.get_by_role_and_label(Role::TextInput, "Input name").rect();
        let kind = h.get_by_role_and_label(Role::ComboBox, "Value type").rect();
        let remove = h.get_by_role_and_label(Role::Button, "Remove input").rect();
        let inputs = h.get_by_role_and_label(Role::Group, "Value inputs").rect();
        assert!(divider_rows(&h, inputs).iter().any(|&row| row > name.bottom() && row < kind.top()));
        assert_eq!(name.x_range(), kind.x_range());
        assert_eq!(remove.right(), name.right());
        if def == "input_grayscale" {
            let placement = |section: &str, label: &str| {
                let top = h.get_by_role_and_label(Role::Heading, section).rect().bottom();
                let caption = h.get_by_role_and_label(Role::Label, label).rect();
                let field = h.get_by_role_and_label(Role::TextInput, label).rect();
                (caption.left(), caption.top() - top, field.x_range(), field.top() - top)
            };
            let add = h.get_by_role_and_label(Role::Button, "Add item").rect();
            assert_eq!(placement("VALUE INPUTS", "Input name"), placement("ATTRIBUTES", "Identifier"));
            assert_eq!(remove.height(), add.height());
            assert_eq!(remove.right(), add.right());
        }

        h.get_by_role_and_label(Role::Button, "Remove input").focus();
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
        assert!(h.state().session.graph().unwrap().node(id).unwrap().input_values.is_empty());
    }
}

#[test]
fn image_slots_stay_on_the_graph_even_when_a_saved_node_declares_extra_inputs() {
    for def in ["pixel_processor", "value_processor", "fx_map"] {
        let mut h = graphite_node(def);
        let id = h.state().session.selection[0];
        h.set_size(egui::vec2(WIDTH, 2600.0));
        h.state_mut().run("graph.node.image_input", json!({"id":id,"index":12})).unwrap();
        h.run();
        let port = format!("{}12", materialcraft_engine::nodes::image_input_prefix(def).unwrap());
        assert!(h.state().session.input_ports(id).contains(&port));
        let values = h.get_by_role_and_label(Role::Group, "Value inputs").rect();
        assert!(h.query_by_role_and_label(Role::Group, "Image inputs").is_none());
        assert!(h.query_by_role_and_label(Role::Button, "Add image input").is_none());
        assert!(h.query_by_role_and_label(Role::Button, "Remove image input 12").is_none());
        h.state_mut().run("graph.node.image_input", json!({"id":id,"index":12,"remove":true})).unwrap();
        h.run();
        assert!(!h.state().session.input_ports(id).contains(&port));
        assert_eq!(h.get_by_role_and_label(Role::Group, "Value inputs").rect(), values);
        if def == "fx_map" {
            let app = h.state_mut();
            app.pattern_editor = Some(crate::pattern::PatternEditor::new(app.session.graph, id));
            h.run();
            assert!(h.query_by_role_and_label(Role::Label, "Select a node to edit its parameters").is_some());
            assert!(h.query_by_role_and_label(Role::Group, "Image inputs").is_none());
        }
    }
}

fn painted_rects(h: &Harness<'_, MaterialCraftApp>, bounds: egui::Rect) -> Vec<egui::epaint::RectShape> {
    fn collect(shape: &egui::Shape, bounds: egui::Rect, out: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|part| collect(part, bounds, out)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|part| collect(&part.shape, bounds, out)),
            egui::Shape::Rect(r) if bounds.contains(r.rect.center()) => {
                out.push(r.clone());
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for entry in &h.output().shapes {
        collect(&entry.shape, bounds, &mut out);
    }
    out
}

fn slider_marks(h: &Harness<'_, MaterialCraftApp>, bounds: egui::Rect) -> Vec<(egui::Rect, egui::Color32)> {
    painted_rects(h, bounds).into_iter().map(|r| (r.rect, r.fill)).filter(|(rect, _)| (rect.width() - rect.height()).abs() <= 1.0).collect()
}

#[test]
fn graph_function_actions_use_the_chosen_accent() {
    let mut h = graphite_node_with_accent("uniform", crate::theme::Accent::Copper);
    h.state_mut().run("graph.select", json!({"ids":[]})).unwrap();
    h.set_size(egui::vec2(WIDTH, 3000.0));
    h.run();
    h.get_by_role_and_label(Role::Button, "GRAPH BASE FUNCTIONS").click();
    h.run();

    let accent = rgba_color(Env::of_root(&h.ctx).tokens.color.accent.fill);
    let buttons = h.query_all(By::new().role(Role::Button).label("Create function from stored value")).collect::<Vec<_>>();
    assert_eq!(buttons.len(), 2);
    for button in buttons {
        let bounds = button.rect();
        assert!(painted_rects(&h, bounds).iter().any(|r| r.rect.contains(bounds.center()) && r.fill == accent));
    }
}

#[test]
fn checkbox_hover_only_shades_the_checked_fill() {
    let mut h = graphite_node_with_accent("input_color", crate::theme::Accent::Violet);
    if h.get_by_role_and_label(Role::CheckBox, "Float").accesskit_node().data().toggled() == Some(egui::accesskit::Toggled::True) {
        h.get_by_role_and_label(Role::CheckBox, "Float").click();
        h.run();
        h.hover_at(egui::Pos2::ZERO);
        h.run();
    }
    let square = h.get_by_role_and_label(Role::CheckBox, "Float").rect();
    let face = |h: &Harness<'_, MaterialCraftApp>| painted_rects(h, square).into_iter().find(|r| r.rect == square && r.fill.a() > 0).expect("checkbox backing");
    let env = Env::of_root(&h.ctx);
    let colors = &env.tokens.color;
    let empty = face(&h);
    h.hover_at(square.center());
    h.run();
    let over = face(&h);
    assert_eq!(over.fill, empty.fill);
    assert_eq!(over.stroke, empty.stroke);
    assert_eq!(over.stroke.color, rgba_color(colors.line.control_edge));

    h.get_by_role_and_label(Role::CheckBox, "Float").click();
    h.run();
    assert_eq!(face(&h).fill, rgba_color(colors.accent.fill_hover));
    h.hover_at(egui::Pos2::ZERO);
    h.run();
    assert_eq!(face(&h).fill, rgba_color(colors.accent.fill));
}

#[test]
fn grouped_choices_share_hit_boundaries_and_round_only_the_outer_corners() {
    let mut h = graphite_node("uniform");
    let check = |h: &Harness<'_, MaterialCraftApp>, labels: &[&str]| {
        let cells = labels.iter().map(|label| h.get_by_role_and_label(Role::RadioButton, label).rect()).collect::<Vec<_>>();
        for pair in cells.windows(2) {
            assert!((pair[0].right() - pair[1].left()).abs() < 0.01, "{labels:?} {cells:?}");
        }
        for (index, cell) in cells.iter().enumerate() {
            let face = painted_rects(h, *cell)
                .into_iter()
                .find(|r| r.rect.contains(cell.center()) && r.fill.a() > 0 && (r.rect.width() - cell.width()).abs() <= 1.0)
                .expect("segment face");
            let corners = face.corner_radius;
            assert_eq!([corners.nw > 0, corners.sw > 0], [index == 0; 2]);
            assert_eq!([corners.ne > 0, corners.se > 0], [index + 1 == cells.len(); 2]);
        }
    };
    check(&h, &["Color", "Grayscale"]);
    h.state_mut().run("graph.select", json!({"ids":[]})).unwrap();
    h.set_size(egui::vec2(WIDTH, 2400.0));
    h.run();
    check(&h, &["Parameters", "Preview", "Presets"]);
}

#[test]
fn hovering_a_section_brightens_only_its_header() {
    let mut h = graphite_node("normal");
    let base = h.get_by_role_and_label(Role::Heading, "BASE PARAMETERS").rect();
    let specific = h.get_by_role_and_label(Role::Heading, "SPECIFIC PARAMETERS").rect();
    let band = |h: &Harness<'_, MaterialCraftApp>, heading: egui::Rect| {
        painted_rects(h, heading).into_iter().find(|r| r.rect.contains_rect(heading)).expect("section band").fill
    };
    let rest = band(&h, base);
    h.hover_at(base.center());
    h.run();
    let over = band(&h, base);
    assert!(over.intensity() > rest.intensity());
    assert_eq!(band(&h, specific), rest);
    h.get_by_role_and_label(Role::Slider, "Intensity").hover();
    h.run();
    assert_eq!(band(&h, base), rest);
}

fn painted_text<'a>(h: &'a Harness<'_, MaterialCraftApp>, field: egui::Rect) -> &'a egui::epaint::TextShape {
    painted_matching_text(h, field, None)
}

fn painted_matching_text<'a>(h: &'a Harness<'_, MaterialCraftApp>, field: egui::Rect, label: Option<&str>) -> &'a egui::epaint::TextShape {
    fn readout<'a>(shape: &'a egui::Shape, field: egui::Rect, label: Option<&str>) -> Option<&'a egui::epaint::TextShape> {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|part| readout(part, field, label)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().find_map(|part| readout(&part.shape, field, label)),
            egui::Shape::Text(text)
                if field.contains(text.galley.rect.translate(text.pos.to_vec2()).center()) && label.is_none_or(|s| text.galley.text() == s) =>
            {
                Some(text)
            }
            _ => None,
        }
    }
    h.output().shapes.iter().find_map(|entry| readout(&entry.shape, field, label)).expect("painted text")
}

#[test]
fn grouped_choices_move_the_accent_and_keep_regular_labels_inside_each_hit_target() {
    use egui::accesskit::Toggled;

    let mut h = graphite_node("uniform");
    let heading = h.get_by_role_and_label(Role::Label, "Output size").rect();
    let regular = egui::FontId::proportional(painted_text(&h, heading).galley.job.sections[0].format.font_id.size);
    let accent = crate::theme::Tokens::get(&h.ctx).accent_strong;

    for pick in ["Grayscale", "Color"] {
        h.get_by_role_and_label(Role::RadioButton, pick).click();
        h.run_steps(4);
        let cell = h.get_by_role_and_label(Role::RadioButton, pick).rect();
        h.hover_at(cell.center());
        h.run_steps(2);
        assert!(
            painted_rects(&h, cell).iter().any(|r| r.rect.contains(cell.center()) && r.fill == accent),
            "{pick} stays at its selected color under the pointer"
        );
        h.hover_at(heading.center());
        h.run_steps(2);

        for label in ["Color", "Grayscale"] {
            let choice = h.get_by_role_and_label(Role::RadioButton, label);
            let cell = choice.rect();
            let selected = label == pick;
            assert_eq!(choice.accesskit_node().data().toggled(), Some(if selected { Toggled::True } else { Toggled::False }));
            let filled = painted_rects(&h, cell).iter().any(|r| r.rect.contains(cell.center()) && r.fill == accent);
            assert_eq!(filled, selected, "{label} after picking {pick}");

            let text = painted_text(&h, cell);
            assert_eq!(text.galley.job.text, label);
            assert_eq!(text.galley.job.sections[0].format.font_id, regular, "{label} after picking {pick}");
            assert!(cell.contains_rect(text.galley.rect.translate(text.pos.to_vec2())));
        }
    }
}

#[test]
fn grouped_choices_fade_hover_and_transfer_the_accent_without_delaying_selection() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.run("graph.node.add", json!({"def": "uniform"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1920.0, 1200.0)).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    h.ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
    h.run_steps(5);
    let face = |h: &Harness<'_, MaterialCraftApp>, label| {
        let cell = h.get_by_role_and_label(Role::RadioButton, label).rect();
        painted_rects(h, cell)
            .into_iter()
            .find(|r| r.fill.a() > 0 && r.rect.contains(cell.center()) && r.rect.width() <= cell.width() + 1.0)
            .expect("segment face")
            .fill
    };
    let accent = face(&h, "Color");
    let rest = face(&h, "Grayscale");
    h.get_by_role_and_label(Role::RadioButton, "Grayscale").hover();
    h.run_steps(2);
    assert_eq!(face(&h, "Grayscale"), rest, "a passing pointer skips the highlight");
    h.run_steps(5);
    let entering = face(&h, "Grayscale");
    h.run_steps(8);
    let hover = face(&h, "Grayscale");
    assert!(entering != rest && entering != hover && hover != rest, "the segment fades in on hover");

    h.get_by_role_and_label(Role::RadioButton, "Grayscale").click();
    h.run_steps(5);
    let picked = h.get_by_role_and_label(Role::RadioButton, "Grayscale");
    assert_eq!(picked.accesskit_node().data().toggled(), Some(egui::accesskit::Toggled::True));
    let old = face(&h, "Color");
    let new = face(&h, "Grayscale");
    assert!(old != accent && old != rest, "the old selection fades out");
    assert!(new != hover && new != accent, "the new selection fades in");
    h.run_steps(22);
    assert_eq!(face(&h, "Color"), rest);
    assert_eq!(face(&h, "Grayscale"), accent);
    let heading = h.get_by_role_and_label(Role::Label, "Output size").rect();
    h.hover_at(heading.center());
    h.run_steps(6);
    assert_eq!(face(&h, "Grayscale"), accent, "leaving the selected segment keeps its fill steady");
    h.run_steps(18);
    assert_eq!(face(&h, "Grayscale"), accent);
}

#[test]
fn a_quick_button_click_skips_the_held_fill_but_a_sustained_press_shows_it() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.run("graph.node.add", json!({"def": "uniform"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1920.0, 1200.0)).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    h.run_steps(5);
    let square = h.get_by_role_and_label(Role::CheckBox, "Stack").rect();
    let press = |pressed| egui::Event::PointerButton { pos: square.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let fill =
        |h: &Harness<'_, MaterialCraftApp>| painted_rects(h, square).into_iter().find(|r| r.rect == square && r.fill.a() > 0).expect("checkbox backing").fill;
    h.hover_at(square.center());
    h.run_steps(2);
    let original = fill(&h);
    h.event(press(true));
    h.step();
    assert_eq!(fill(&h), original);
    h.event(press(false));
    h.step();
    let changed = fill(&h);
    assert_ne!(changed, original);
    h.run_steps(2);
    assert_eq!(fill(&h), changed);

    h.event(press(true));
    h.run_steps(16);
    let held = fill(&h);
    assert_ne!(held, original);
    assert_ne!(held, changed);
    h.event(press(false));
    h.step();
    assert_eq!(fill(&h), original);

    // The unselected segment has a gray hover. Holding it must show the same
    // darker fill as the checkbox, before the choice is committed on release.
    let row = h.get_by_role_and_label(Role::RadioButton, "Grayscale").rect();
    let face = |h: &Harness<'_, MaterialCraftApp>| {
        painted_rects(h, row).into_iter().find(|r| r.fill.a() > 0 && r.rect.contains(row.center()) && r.rect.width() <= row.width() + 1.0).unwrap().fill
    };
    let pointer = |pressed| egui::Event::PointerButton { pos: row.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.hover_at(row.center());
    h.run_steps(2);
    let hover = face(&h);
    h.event(pointer(true));
    h.step();
    assert_eq!(face(&h), hover);
    h.run_steps(16);
    assert_eq!(face(&h), held);
    assert!(held.r() < hover.r() && held.g() < hover.g() && held.b() < hover.b());
    h.event(pointer(false));
    h.step();
    assert_ne!(face(&h), held);
}

#[test]
fn a_custom_accent_reaches_both_the_slider_and_its_thumb() {
    let h = graphite_node_with_accent("blur", crate::theme::Accent::Copper);
    let bounds = h.get_by_role_and_label(Role::Slider, "Width").rect();
    let fill = crate::theme::Tokens::get(&h.ctx).accent_strong;
    assert_ne!(fill, crate::theme::Tokens::default().accent_strong);
    assert!(painted_rects(&h, bounds).iter().any(|r| r.rect.width() > r.rect.height() * 2.0 && r.fill == fill));
    assert!(slider_marks(&h, bounds).iter().any(|(_, ink)| *ink == fill));
}

#[test]
fn a_slider_loses_its_accent_while_linked() {
    let mut h = graphite_node("blur");
    let height = h.get_by_role_and_label(Role::Slider, "Height");
    assert!(height.accesskit_node().is_disabled());
    let thumb =
        |h: &Harness<'_, MaterialCraftApp>, bounds| slider_marks(h, bounds).into_iter().map(|(_, ink)| ink).find(|ink| ink.a() == u8::MAX).expect("thumb");
    let linked = thumb(&h, height.rect());
    assert_eq!(linked, rgba_color(Env::of_root(&h.ctx).tokens.color.state.pressed));
    assert!(painted_rects(&h, height.rect()).iter().any(|r| r.rect.width() > r.rect.height() * 2.0 && r.fill == linked), "linked rail and thumb differ");
    h.get_by_role_and_label(Role::Button, "Link width and height").click();
    h.run();
    let height = h.get_by_role_and_label(Role::Slider, "Height");
    assert!(!height.accesskit_node().is_disabled());
    let unlocked = thumb(&h, height.rect());
    assert!(unlocked.b() > unlocked.r());
    assert!(linked.r().abs_diff(linked.b()) < unlocked.r().abs_diff(unlocked.b()) / 4);
}

#[test]
fn hovering_a_slider_changes_the_thumb_fill_without_adding_a_ring() {
    let mut h = graphite_node("blur");
    let slider = h.get_by_role_and_label(Role::Slider, "Intensity");
    let bounds = slider.rect();
    let idle = slider_marks(&h, bounds);
    slider.hover();
    h.run();
    let hovered = slider_marks(&h, bounds);
    let primary = rgba_color(Env::of_root(&h.ctx).tokens.color.text.normal);
    assert_eq!(idle.len(), hovered.len(), "hover added an extra mark");
    assert!(idle.iter().zip(&hovered).any(|((a, old), (b, new))| a == b && old != new && *new == primary));

    h.event(egui::Event::PointerButton { pos: bounds.center(), button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.step();
    let pressed = slider_marks(&h, bounds);
    assert_eq!(idle.len(), pressed.len());
    let gray = rgba_color(Env::of_root(&h.ctx).tokens.color.state.pressed);
    assert!(hovered.iter().zip(&pressed).any(|((a, old), (b, new))| a == b && *old == primary && *new == gray));

    h.event(egui::Event::PointerButton { pos: bounds.center(), button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.step();
    assert_eq!(slider_marks(&h, bounds), hovered, "release over the thumb immediately restores hover");
}

#[test]
fn focusing_a_slider_number_replaces_its_underline_without_moving_the_control() {
    let mut h = graphite_node("blur");
    let field = h.get_by_role_and_label(Role::SpinButton, "Intensity");
    let bounds = field.rect();
    let underline = bounds.with_min_y(bounds.center().y + bounds.height() / 4.0);
    assert!(!divider_rows(&h, underline).is_empty());

    let rest = painted_rects(&h, bounds);
    field.hover();
    h.run();
    assert_eq!(painted_rects(&h, bounds), rest);
    assert!(!divider_rows(&h, underline).is_empty());

    h.get_by_role_and_label(Role::SpinButton, "Intensity").focus();
    h.run();

    let focused = h.get_all(By::new().label("Intensity")).find(|node| matches!(node.accesskit_node().role(), Role::SpinButton | Role::TextInput)).unwrap();
    assert!(focused.is_focused());
    assert_eq!(focused.rect(), bounds);
    assert!(divider_rows(&h, underline).is_empty());
}

#[test]
fn graph_attributes_have_space_before_physical_size_and_no_variable_dividers() {
    let h = panel(MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default()), "attributes");
    let attributes = h.get_by_role_and_label(Role::Group, "Attributes").rect();
    let group = h.get_by_role_and_label(Role::TextInput, "Group").rect();
    let physical = h.get_by_role_and_label(Role::Heading, "PHYSICAL SIZE (CM)").rect();
    let last_axis = h.get_by_role_and_label(Role::Slider, "Z physical size").rect();
    assert!(physical.top() > group.bottom());
    assert!(attributes.contains(last_axis.center()));
    assert!(divider_rows(&h, attributes).is_empty());
}

#[test]
fn graph_and_input_base_parameters_separate_whole_variables_and_keep_paired_axes_together() {
    #[cfg(not(target_arch = "wasm32"))]
    let _guard = std::env::var_os("MC_SNAPSHOT_DIR").map(|_| crate::native_adapter_guard());
    let graph = panel(MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default()), "graph-base");
    let input = node_of("input_grayscale");

    for (name, h) in [("graph", &graph), ("image input", &input)] {
        let base = h.get_by_role_and_label(Role::Group, "Base parameters");
        let lines = divider_rows(h, base.rect());

        // Use the last editor in a pair so a line between its axes cannot count
        let gaps = [
            (Role::Slider, "Height", "Output format"),
            (Role::ComboBox, "Output format", "Pixel size"),
            (Role::Slider, "Pixel height", "Pixel ratio"),
            (Role::ComboBox, "Pixel ratio", "Tiling mode"),
            (Role::ComboBox, "Tiling mode", "Random seed"),
        ];
        assert_eq!(lines.len(), gaps.len(), "{name} divider positions {lines:?}");
        for (role, editor, caption) in gaps {
            let above = base.get_by_role_and_label(role, editor).rect();
            let below = base.get_by_role_and_label(Role::Label, caption).rect();
            assert!(lines.iter().any(|&y| above.bottom() < y && y < below.top()), "{name} between {editor} and {caption}");
        }
    }
}

#[test]
fn section_bands_touch_and_only_adjacent_variables_have_dividers() {
    let h = node_of("normal");
    let base = h.get_by_role_and_label(Role::Group, "Base parameters").rect();
    assert!(h.get_by_role_and_label(Role::Button, "BASE PARAMETERS").rect().left() > base.left());
    let specific = h.get_by_role_and_label(Role::Group, "Specific parameters").rect();
    let inputs = h.get_by_role_and_label(Role::Group, "Value inputs").rect();
    let header = |name| h.get_by_role_and_label(Role::Heading, name).rect();
    let dock_height = craft_ui::style::StyleCx::with_root(&h.ctx, |cx| cx.tokens.size.panel_header);
    for (top, title) in [(base.top(), "BASE PARAMETERS"), (base.bottom(), "SPECIFIC PARAMETERS"), (specific.bottom(), "VALUE INPUTS")] {
        let band = header(title);
        assert!((band.top() - top).abs() < 1.0, "{title} starts at {}, expected {top}", band.top());
        assert!((band.height() - dock_height).abs() < 1.0, "{title} height differs from the dock title");
    }

    let base_lines = divider_rows(&h, base);
    let specific_lines = divider_rows(&h, specific);
    assert_eq!(base_lines.len(), 5, "six base variables, including two with paired axes");
    assert_eq!(specific_lines.len(), 2, "three specific variables");
    assert!(divider_rows(&h, inputs).is_empty());
    let intensity = h.get_by_role_and_label(Role::Slider, "Intensity").rect();
    let next = h.get_by_role_and_label(Role::Button, "Parameter actions: Normal format").rect();
    let space_above = specific_lines[0] - intensity.bottom();
    let space_below = next.top() - specific_lines[0];
    assert!(space_above > 0.0 && (space_above - space_below).abs() < 1.0);
}

#[test]
fn a_missing_function_result_is_announced_beside_its_parameter_until_recooked() {
    use materialcraft_engine::core::{FunctionGraph, Value};

    for (def, label, value) in [("value_processor", "Function", Value::Int(1)), ("pixel_processor", "Per pixel function", Value::Float4([0.5; 4]))] {
        let mut h = node_of(def);
        let id = h.state().session.selection[0];
        h.state_mut().session.cook();
        h.run();
        let warning = h.state().session.cooked.nodes[&id].error.clone().unwrap();
        let warning = crate::i18n::tr(&warning);
        let base = h.get_by_role_and_label(Role::Group, "Base parameters");
        assert!(base.query_by_role_and_label(Role::Button, warning).is_none());
        let specific = h.get_by_role_and_label(Role::Group, "Specific parameters");
        let label = specific.get_by_role_and_label(Role::Label, label).rect();
        let button = specific.get_by_role_and_label(Role::Button, warning);
        assert!(button.rect().left() >= label.right() && button.rect().y_range().contains(label.center().y));
        button.focus();
        h.run();
        assert!(h.get_by_role_and_label(Role::Button, warning).is_focused());
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(h.state().status, warning);

        let target = json!({"kind": "parameter", "node": id, "parameter": "function"});
        let function = FunctionGraph::constant(value);
        h.state_mut().run("graph.function.set", json!({"target": target, "function": function})).unwrap();
        h.state_mut().session.cook();
        h.run();
        assert!(h.state().session.cooked.nodes[&id].error.is_none());
        assert!(h.query_by_role_and_label(Role::Button, warning).is_none());
    }
}

#[test]
fn a_failed_parameter_function_marks_its_own_variable_until_recooked() {
    let mut h = node_of("uniform");
    let id = h.state().session.selection[0];
    for (base, param, label) in [(true, "randomseed", "Random seed"), (false, "color", "Color")] {
        h.state_mut().run("graph.node.function", json!({"id":id,"param":param,"base":base,"mode":"empty"})).unwrap();
        h.state_mut().session.cook();
        h.run();

        let warning = h.state().session.cooked.nodes[&id].error.clone().unwrap();
        assert!(h.query_by_role_and_label(Role::Label, &warning).is_none(), "no duplicate error above the sections");
        let label = h.get_by_role_and_label(Role::Label, label).rect();
        let button = h.get_by_role_and_label(Role::Button, &warning);
        assert!(button.rect().left() >= label.right() && button.rect().y_range().contains(label.center().y));

        h.state_mut().run("graph.node.reset", json!({"id":id,"param":param,"base":base})).unwrap();
        h.state_mut().session.cook();
        h.run();
        assert!(h.state().session.cooked.nodes[&id].error.is_none());
        assert!(h.query_by_role_and_label(Role::Button, &warning).is_none());
    }
}

#[test]
fn undo_restores_the_blend_alpha_setting() {
    let mut blend = node_of("blend");
    let id = blend.state().session.selection[0];
    let alpha = |app: &MaterialCraftApp| app.session.graph().unwrap().node(id).unwrap().params.get("alpha").and_then(|v| v.as_bool()).unwrap_or(true);
    let original = alpha(blend.state());
    blend.get_by_role_and_label(Role::CheckBox, "Alpha blending").click();
    blend.run();
    assert_ne!(alpha(blend.state()), original);
    blend.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(alpha(blend.state()), original);
}

#[test]
fn a_node_header_can_add_a_typed_input_or_prepare_an_exposure_without_committing_it() {
    use materialcraft_engine::core::ValueType;

    let mut h = node_of("blur");
    let id = h.state().session.selection[0];
    h.get_by_role_and_label(Role::Button, "Add value input").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.get_by_role_and_label(Role::MenuItem, "Float2").click();
    h.run();
    assert!(h.state().session.graph().unwrap().node(id).unwrap().input_values.values().any(|kind| *kind == ValueType::Float2));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run();
    assert!(h.state().session.graph().unwrap().node(id).unwrap().input_values.is_empty());

    h.get_by_role_and_label(Role::Button, "Expose as graph input").click();
    h.run();
    h.get_by_role_and_label(Role::MenuItem, "Intensity").click();
    h.run();
    assert!(h.state().expose_parameter_dialog.is_some());
    assert!(h.state().session.graph().unwrap().exposed.is_empty());
}

#[test]
fn editing_node_pixel_height_preserves_pixel_width_and_output_dimensions() {
    let mut h = node_of("uniform");
    let id = h.state().session.selection[0];
    let base = |app: &MaterialCraftApp| app.session.graph().unwrap().node(id).unwrap().base.clone();
    let before = base(h.state());
    h.get_by_role_and_label(Role::SpinButton, "Pixel height").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("2.375".into()));
    h.key_press(egui::Key::Enter);
    h.run();

    let after = base(h.state());
    assert_eq!(after.pixel_size, [before.pixel_size[0], 2.375]);
    assert_eq!(after.size, before.size);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(base(h.state()), before);
}

#[test]
fn combined_grayscale_weights_replace_the_overridden_channel_sliders_until_reset() {
    use materialcraft_engine::core::{FunctionGraph, Value};
    let mut h = node_of("grayscale_conversion");
    let id = h.state().session.selection[0];
    let function = FunctionGraph::constant(Value::Float4([0.3, 0.2, 0.4, 0.1]));
    h.state_mut().run("graph.node.function", json!({"id": id.0, "param": "weights", "function": function})).unwrap();
    h.run();
    assert!(h.query_by_role_and_label(Role::Button, "Parameter actions: RGBA weights").is_some());
    assert!(h.query_by_role_and_label(Role::Slider, "Red weight").is_none());

    h.state_mut().run("graph.node.reset", json!({"id": id.0, "param": "weights"})).unwrap();
    h.run();
    assert!(h.query_by_role_and_label(Role::Slider, "Red weight").is_some());
}

#[test]
fn curve_drag_through_a_rounded_level_updates_live_and_undoes_once() {
    use materialcraft_engine::core::{Curve, CurvePoint, NodeId, Value};
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let id = NodeId(app.run("graph.node.add", json!({"def": "curve"})).unwrap()["id"].as_u64().unwrap());
    let middle = CurvePoint { right: Some([0.7, 0.55]), ..CurvePoint::new(0.5, 0.5) };
    let initial = Value::Curve(Curve { points: vec![CurvePoint::new(0.0, 0.0), middle, CurvePoint::new(1.0, 1.0)] });
    app.run("graph.node.param", json!({"id": id.0, "param": "curve", "value": initial})).unwrap();
    app.run("graph.select", json!({"ids": [id.0]})).unwrap();
    let mut h = panel(app, "curve-drag");
    let point = |label| h.get_by_role_and_label(Role::GraphicsObject, label).rect().center();
    let (first, start, last) = (point("Point 1 of 3"), point("Point 2 of 3"), point("Point 3 of 3"));
    let at = |level| egui::pos2(start.x, first.y + (last.y - first.y) * level);
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.event(egui::Event::PointerMoved(start));
    h.step();
    h.event(button(start, true));
    h.step();

    // A normalized f32 value of 0.253 scales back to slightly below 253
    for level in [0.3, 0.253, 0.24] {
        h.event(egui::Event::PointerMoved(at(level)));
        h.step();
        let Value::Curve(curve) = &h.state().session.graph().unwrap().node(id).unwrap().params["curve"] else { panic!("expected curve") };

        assert_eq!(curve.points[1].y, level);
        assert_eq!(curve.points[1].right, middle.right);
    }
    h.event(button(at(0.24), false));
    h.step();

    assert_ne!(h.state().session.graph().unwrap().node(id).unwrap().params["curve"], initial);
    h.state_mut().run("edit.undo", json!({})).unwrap();

    assert_eq!(h.state().session.graph().unwrap().node(id).unwrap().params["curve"], initial);
}

#[test]
fn the_value_input_shows_its_default_in_a_group_without_an_image_usage() {
    let harness = node_of("input_value");

    assert!(harness.query_all_by_label("Specific parameters").count() > 0, "value controls sit in the port-specific group");
    assert!(harness.query_all_by_label("Default value").count() > 0, "the default value row is shown");
    let track = harness.get_by_role_and_label(Role::Slider, "Value");

    assert_eq!((track.accesskit_node().min_numeric_value(), track.accesskit_node().max_numeric_value()), (Some(0.0), Some(1.0)));
    assert!(harness.query_all_by_label("Component Usage").count() == 0, "an image usage does not apply to a value");
    assert!(harness.query_by_role_and_label(Role::TextInput, "Identifier").is_some(), "the Attributes group exposes the port identifier");
}

#[test]
fn a_value_input_can_switch_to_text_and_undo_to_its_numeric_widget() {
    let mut h = node_of("input_value");
    let id = h.state().session.selection[0];
    h.get_by_role_and_label(Role::ComboBox, "Value type").click();
    h.run();
    h.get_by_role_and_label(Role::ListBoxOption, "String").click();
    h.run();

    let node = h.state().session.graph().unwrap().node(id).unwrap();
    assert!(matches!(node.params.get("default"), Some(materialcraft_engine::core::Value::Text(_))));
    assert!(h.query_by_role_and_label(Role::TextInput, "Value").is_some());
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run();
    assert!(h.query_by_role_and_label(Role::Slider, "Value").is_some());
}

#[test]
fn the_value_input_track_uses_its_authored_range() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.run("graph.exposed.add", json!({"id": "amount", "label": "Amount", "default": 0.25, "min": -7.0, "max": 42.0})).unwrap();
    app.run("graph.node.add", json!({"def": "input_value", "params": {"identifier": "amount"}})).unwrap();
    let harness = panel(app, "input_value");
    let track = harness.get_by_role_and_label(Role::Slider, "Value");

    assert_eq!((track.accesskit_node().min_numeric_value(), track.accesskit_node().max_numeric_value()), (Some(-7.0), Some(42.0)));
}

#[test]
fn a_value_input_shows_no_image_base_parameters() {
    assert!(node_of("transformation").query_all_by_label("Base parameters").count() > 0, "an image node shows its base parameters");
    assert!(node_of("input_value").query_all_by_label("Base parameters").count() == 0, "a value input makes no image");
}

#[test]
fn a_dot_shows_no_image_base_parameters() {
    assert!(node_of("transformation").query_all_by_label("Base parameters").count() > 0, "an image node shows its base parameters");
    assert!(node_of("dot").query_all_by_label("Base parameters").count() == 0, "a reroute makes no image of its own");
}

#[test]
fn a_directional_filter_can_measure_its_dial_in_a_docked_panel() {
    let harness = node_of("directional_warp");

    assert!(harness.query_by_role_and_label(Role::Slider, "Intensity").is_some());
}

#[test]
fn dial_tracks_the_pointer_beyond_its_rim_across_both_vertical_axes() {
    use egui::{Event, Modifiers, PointerButton};
    let mut h = graphite_node("directional_warp");
    let id = h.state().session.selection[0];
    h.state_mut().session.reset_history();
    let angle = |h: &Harness<'_, MaterialCraftApp>| {
        let node = h.state().session.graph().unwrap().node(id).unwrap();
        node.params.get("angle").and_then(|value| value.as_f32()).unwrap_or_default() * 360.0
    };
    let face = h.get_by_role_and_label(Role::Slider, "Warp angle direction").rect();
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    for arc in [[35.0_f32, 87.0, 93.0, 135.0], [-35.0, -80.0, -90.0, -115.0]] {
        let mut pos = face.center() - egui::vec2(face.width() / 3.0, 0.0);
        h.hover_at(pos);
        h.step();
        h.event(button(pos, true));
        h.step();
        for degrees in arc {
            pos = face.center() - egui::Vec2::angled(degrees.to_radians()) * face.width();
            h.event(Event::PointerMoved(pos));
            h.step();
            assert!((angle(&h) - degrees).abs() < 1.0, "dragging to {degrees} gave {}", angle(&h));
        }
        h.event(button(pos, false));
        h.run();
        assert!((angle(&h) - arc[3]).abs() < 1.0);
        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run();
        assert_eq!(angle(&h), 0.0);
        assert!(!h.state().session.can_undo());
    }
}

#[test]
fn rotation_dial_centers_beside_both_sliders_and_lights_up_on_hover() {
    fn hub(shape: &egui::Shape, center: egui::Pos2) -> Option<egui::Color32> {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|part| hub(part, center)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().rev().find_map(|part| hub(&part.shape, center)),
            egui::Shape::Circle(dot) if dot.center.distance(center) <= 1.0 => Some(dot.fill),
            _ => None,
        }
    }
    let mut h = graphite_node_with_accent("directional_warp", crate::theme::Accent::Copper);
    let dial = h.get_by_role_and_label(Role::Slider, "Warp angle direction").rect();
    let turns = h.get_by_role_and_label(Role::Slider, "Warp angle in turns").rect();
    let degrees = h.get_by_role_and_label(Role::Slider, "Warp angle").rect();
    assert!(dial.right() <= turns.left() && dial.right() <= degrees.left(), "{dial:?} {turns:?} {degrees:?}");
    assert!((dial.center().y - turns.union(degrees).center().y).abs() <= 1.0, "{dial:?} {turns:?} {degrees:?}");

    let accent = rgba_color(Env::of_root(&h.ctx).tokens.color.accent.fill);
    let outline = |h: &Harness<'_, MaterialCraftApp>| painted_rects(h, dial).iter().any(|r| r.stroke.color == accent && !r.stroke.is_empty());
    let center = |h: &Harness<'_, MaterialCraftApp>| h.output().shapes.iter().rev().find_map(|s| hub(&s.shape, dial.center())).expect("dial hub");
    let rest = center(&h);
    assert!(!outline(&h));
    h.hover_at(dial.center());
    h.run();
    assert!(outline(&h), "{:?}", painted_rects(&h, dial));
    assert!(center(&h).intensity() > rest.intensity());
    snapshot(&mut h, "dial-hover");
}

fn input_with_widget(code: u32, default: &str, name: &str, options: &[(&str, &str)]) -> Harness<'static, MaterialCraftApp> {
    let options: String = options.iter().map(|(key, value)| format!(r#"<option><name v="{key}"/><value v="{value}"/></option>"#)).collect();
    let xml = format!(
        r#"<package><content><graph><identifier v="Controls"/><paraminputs><paraminput>
        <identifier v="amount"/><uid v="31"/><isConnectable v="1"/><type v="{code}"/><defaultValue>{default}</defaultValue>
        <defaultWidget><name v="{name}"/><options>{options}</options></defaultWidget></paraminput></paraminputs>
        <compNodes><compNode><uid v="32"/><compImplementation><compInputBridge><entry v="31"/></compInputBridge></compImplementation>
        </compNode></compNodes></graph></content></package>"#
    );
    let package = materialcraft_engine::formats::sbs::read_sbs(xml.as_bytes(), "controls.sbs", &|_| None).unwrap().pkg;
    let id = package.graphs[0].nodes[0].id;
    let mut app = MaterialCraftApp::headless(materialcraft_engine::Session::new(package), UiState::default());
    app.run("graph.select", json!({"ids": [id.0]})).unwrap();
    panel(app, name)
}

#[test]
fn connectable_slider_shows_the_authored_track_and_precision_with_a_soft_limit() {
    let harness = input_with_widget(256, r#"<constantValueFloat1 v="3.125"/>"#, "slider", &[("min", "-2"), ("max", "4"), ("step", "0.125"), ("clamp", "0")]);
    let track = harness.get_by_role_and_label(Role::Slider, "Value");

    assert_eq!((track.accesskit_node().min_numeric_value(), track.accesskit_node().max_numeric_value()), (Some(-2.0), Some(4.0)));
    assert!(harness.get_all(By::new().label("Value")).any(|control| control.value().as_deref() == Some("3.125")));
}

#[test]
fn connectable_integer_menu_shows_the_label_of_its_stored_value() {
    let harness = input_with_widget(16, r#"<constantValueInt1 v="40"/>"#, "dropdownlist", &[("parameters", "1;10;Fast;40;Fine detail")]);
    let dropdown = harness.get_by_role_and_label(Role::ComboBox, "Value");

    assert_eq!(dropdown.value().as_deref(), Some("Fine detail"));
    assert!(harness.query_all_by_role(Role::Slider).next().is_none());
}

#[test]
fn a_connectable_numeric_input_field_does_not_gain_a_slider() {
    let harness = input_with_widget(16, r#"<constantValueInt1 v="7"/>"#, "inputfield", &[("min", "2"), ("max", "9"), ("clamp", "1")]);
    let field = harness.get_by_role_and_label(Role::SpinButton, "Value");

    assert_eq!(field.accesskit_node().numeric_value(), Some(7.0));
    assert!(harness.query_all_by_role(Role::Slider).next().is_none());
}

#[test]
fn sharpen_offers_both_alpha_modes_before_an_image_is_connected() {
    let harness = node_of("sharpen");
    for mode in ["Preserve alpha", "Sharpen alpha"] {
        let entry = harness.get(By::new().label(mode));

        assert!(!entry.accesskit_node().is_disabled());
    }
}

#[test]
fn uniform_base_parameters_show_each_caption_once_and_the_parent_scale_for_both_axes() {
    let mut h = node_of("uniform");
    for label in ["Random seed", "Pixel ratio", "Width", "Height"] {
        assert_eq!(h.query_all(By::new().role(Role::Label).label(label)).count(), 1, "{label}");
    }
    for label in ["Width", "Height", "Random seed"] {
        assert!(h.query_by_role_and_label(Role::Slider, label).is_some(), "{label}");
    }
    assert_eq!(h.query_all(By::new().role(Role::Label).label("Parent x 1")).count(), 2);
    assert!(h.query_by_role_and_label(Role::ComboBox, "Pixel ratio").is_some());
    let base = h.get_by_role_and_label(Role::Group, "Base parameters");

    assert!(base.query_by_role_and_label(Role::Label, "Value").is_none());

    let id = h.state().session.selection[0];
    h.state_mut().run("graph.node.base", json!({"id":id.0,"param":"randomseed","value":1000})).unwrap();
    h.run();

    assert_eq!(h.get_by_role_and_label(Role::Slider, "Random seed").accesskit_node().numeric_value(), Some(1000.0));
    let randomize = h.get_by_role_and_label(Role::Button, "New random seed");
    let actions = h.get_by_role_and_label(Role::Button, "Parameter actions: Random seed").rect();

    assert!(randomize.rect().right() <= actions.left() && randomize.rect().y_range().intersects(actions.y_range()));
    randomize.click();
    h.run();

    assert_ne!(h.state().session.graph().unwrap().node(id).unwrap().base.seed, 1000);
}

#[test]
fn port_add_buttons_have_centered_pixel_aligned_crossbars() {
    use egui::emath::GuiRounding as _;

    let output = graphite_node("output");
    let mut processor = graphite_node("pixel_processor");
    processor.set_size(egui::vec2(WIDTH, 2000.0));
    processor.run();
    let mut fx = graphite_node("fx_map");
    fx.set_size(egui::vec2(WIDTH, 2400.0));
    fx.run();
    for (h, label) in [(&output, "Add metadata"), (&output, "Add item"), (&processor, "Add value input"), (&fx, "Add value input")] {
        let scale = h.ctx.pixels_per_point();
        let button = h.get_by_role_and_label(Role::Button, label).rect();
        let marks = painted_rects(h, button);
        let mut bars = marks.iter().filter(|mark| mark.fill.a() > 0).map(|mark| mark.rect).filter(|r| r.width() < button.height());
        let horizontal = bars.clone().find(|r| r.width() > r.height()).expect("horizontal plus stroke");
        let vertical = bars.find(|r| r.height() > r.width()).expect("vertical plus stroke");

        assert_eq!(horizontal.center(), vertical.center(), "{label}");
        assert_eq!(horizontal.width(), vertical.height(), "{label}");
        assert_eq!(horizontal.height(), vertical.width(), "{label}");
        for bar in [horizontal, vertical] {
            assert_eq!(bar, bar.round_to_pixels(scale), "{label}");
            assert!(button.contains_rect(bar), "{label}");
        }
    }
}

#[test]
fn port_table_titles_are_plain_text_and_the_metadata_action_fits_the_section_band() {
    let mut h = node_of("output");
    let add = h.get_by_role_and_label(Role::Button, "Add metadata");
    let band = h.get_by_role_and_label(Role::Heading, "CONDITIONS").rect();

    assert!(add.rect().height() <= band.height() + 1.0, "add {:?}, band {band:?}", add.rect());
    add.click();
    h.run();
    for caption in ["Components", "Usage", "Color space", "Type", "Key", "Value"] {
        let text = h.get_by_role_and_label(Role::Label, caption);

        assert!(!text.accesskit_node().data().supports_action(egui::accesskit::Action::Click), "{caption}");
        text.click_secondary();
        h.run();

        assert!(h.query_all_by_role(Role::Menu).next().is_none(), "{caption}");
    }
    assert!(h.query_by_role_and_label(Role::ComboBox, "Metadata type").is_some());
}

#[test]
fn graph_search_accepts_input_while_its_focus_edge_fades() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.ui.library_category = "Graph items".into();
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 960.0)).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    h.ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
    h.run_steps(5);
    let search = "Search in the graph";
    let bounds = h.get_by_label(search).rect();
    let edge = |h: &Harness<'_, MaterialCraftApp>| {
        painted_rects(h, bounds)
            .into_iter()
            .find(|r| r.rect.expand(1.0).contains_rect(bounds) && bounds.expand(1.0).contains_rect(r.rect) && !r.stroke.is_empty())
            .expect("search field outline")
            .stroke
            .color
    };
    let rest = edge(&h);
    let accent = rgba_color(Env::of_root(&h.ctx).tokens.color.line.focus);
    h.get_by_label(search).click();
    h.run_steps(2);
    assert!(h.get_by_label(search).accesskit_node().is_focused());
    h.event(egui::Event::Text("blur".into()));
    h.step();
    assert_eq!(h.state().graph.filter.text, "blur");
    assert_ne!(edge(&h), rest);
    assert_ne!(edge(&h), accent);
    h.run_steps(12);
    assert_eq!(edge(&h), accent);
    // Move keyboard focus explicitly. A toolbar click can leave focus with the text editor.
    h.get_by_role_and_label(Role::CheckBox, "Stack").focus();
    let mut intermediate = false;
    for _ in 0..30 {
        h.step();
        let color = edge(&h);
        intermediate |= color != rest && color != accent && !h.get_by_label(search).accesskit_node().is_focused();
    }
    assert!(h.get_by_role_and_label(Role::CheckBox, "Stack").accesskit_node().is_focused());
    assert!(intermediate, "the edge should fade after the field loses focus");
    assert_eq!(edge(&h), rest);
}

#[test]
fn closed_dropdown_keeps_its_background_through_hover_and_exit() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.run("graph.node.add", json!({"def": "input_value"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 960.0)).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    // Kittest disables motion at startup, hiding any intermediate hover colors
    h.ctx.all_styles_mut(|style| style.animation_time = egui::Style::default().animation_time);
    h.run_steps(5);
    let field = h.get_by_role_and_label(Role::ComboBox, "Value type").rect();
    let fill = |h: &Harness<'_, MaterialCraftApp>| {
        painted_rects(h, field)
            .into_iter()
            .find(|r| r.rect.contains(field.center()) && field.expand(1.0).contains_rect(r.rect) && r.fill.a() > 0)
            .expect("field background")
            .fill
    };
    let idle = fill(&h);

    for point in [field.center(), field.right_center() - egui::vec2(8.0, 0.0), field.center_top() - egui::vec2(0.0, 4.0)] {
        h.hover_at(point);
        for _ in 0..8 {
            h.step();
            assert_eq!(fill(&h), idle, "pointer at {point:?}");
        }
    }
}

#[test]
fn table_headings_stay_plain_and_only_an_active_dropdown_gets_an_accent_edge() {
    let mut h = graphite_node("output");
    h.get_by_role_and_label(Role::Button, "Add item").click();
    h.run();

    for label in ["Components", "Usage", "Color space"] {
        let header = h.get_by_role_and_label(Role::ColumnHeader, label);
        let bounds = header.rect();
        let idle = painted_rects(&h, bounds);
        header.hover();
        h.run();
        assert_eq!(painted_rects(&h, bounds), idle, "{label} highlighted on hover");
        h.get_by_role_and_label(Role::ColumnHeader, label).click();
        h.run();
        assert!(!h.get_by_role_and_label(Role::ColumnHeader, label).is_focused());
        assert_eq!(painted_rects(&h, bounds), idle, "{label} highlighted on click");
    }

    let field = h.get_by_role_and_label(Role::ComboBox, "Components");
    let bounds = field.rect();
    // A table can also tint the row behind an otherwise unchanged field.
    let row_paint = |h: &Harness<'_, MaterialCraftApp>| {
        let row = bounds.expand2(egui::vec2(h.ctx.content_rect().width(), 0.0));
        painted_rects(h, row).into_iter().filter(|r| r.rect.contains(bounds.center()) && r.rect.width() > bounds.width()).collect::<Vec<_>>()
    };
    let row_idle = row_paint(&h);
    let face =
        |h: &Harness<'_, MaterialCraftApp>| painted_rects(h, bounds).into_iter().filter(|r| bounds.expand(1.0).contains_rect(r.rect)).collect::<Vec<_>>();
    let idle = face(&h);
    field.hover();
    h.run();

    assert_eq!(face(&h), idle, "a dropdown changed on hover");
    assert_eq!(row_paint(&h), row_idle, "hovering the field tinted the enclosing row");
    h.get_by_role_and_label(Role::ComboBox, "Components").click();
    h.run();

    assert!(h.get_by_role_and_label(Role::ComboBox, "Components").is_focused());
    assert!(h.query_by_role_and_label(Role::ListBox, "Components").is_some());
    let open = face(&h);
    let accent = rgba_color(Env::of_root(&h.ctx).tokens.color.accent.fill);
    let active = |r: &egui::epaint::RectShape| r.stroke.color == accent && !r.stroke.is_empty();
    assert!(!idle.iter().any(active) && open.iter().any(active), "the open dropdown needs a focus edge");
    // Only the arrow slot takes the accent fill. The text stays on the same background.
    let background = |rects: &[egui::epaint::RectShape]| {
        rects.iter().find(|r| r.rect.contains(bounds.center()) && r.fill != egui::Color32::TRANSPARENT).expect("field background").fill
    };
    assert_eq!(background(&open), background(&idle), "opening the dropdown changed the field background");
}

#[test]
fn dropdown_highlight_follows_pointer_and_keyboard_without_double_filling_the_saved_choice() {
    for (theme, mode) in crate::appearance::brightness_choices() {
        let mut ui = UiState::default();
        ui.prefs.appearance.theme = Some(theme);
        ui.prefs.appearance.mode = Some(mode);
        check_dropdown_highlight(ui);
    }
}

fn check_dropdown_highlight(ui: UiState) {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), ui);
    app.ui.windows.home = false;
    let mut h = Harness::builder().with_size(egui::vec2(1920.0, 1200.0)).build_eframe(move |cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    h.run_steps(5);
    h.get_by_role_and_label(Role::ComboBox, "Color space").focus();
    h.run_steps(3);
    h.key_press(egui::Key::Space);
    h.run_steps(4);

    let highlighted = |h: &Harness<'_, MaterialCraftApp>, label: &str| {
        let row = h.get_by_role_and_label(Role::ListBoxOption, label).rect();
        let accent = rgba_color(Env::of_root(&h.ctx).tokens.color.accent.fill);
        painted_rects(h, row).iter().any(|r| r.fill == accent && r.rect.contains(row.center()) && r.corner_radius == egui::CornerRadius::ZERO)
    };
    let saved = "sRGB (default)";
    let other = "ACES sRGB";
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    assert!(highlighted(&h, other) && !highlighted(&h, saved));
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert!(highlighted(&h, saved) && !highlighted(&h, other));

    h.get_by_role_and_label(Role::ListBoxOption, other).hover();
    h.run_steps(3);
    assert!(highlighted(&h, other) && !highlighted(&h, saved));
    assert_eq!(h.get_by_role_and_label(Role::ListBoxOption, saved).accesskit_node().data().is_selected(), Some(true));

    // Only the highlighted row carries light text on a light theme. The saved option
    // remains selected in the accessibility tree but sits on the popup's plain surface.
    let env = Env::of_root(&h.ctx);
    for (label, ink) in [(saved, env.tokens.color.text.normal), (other, env.tokens.color.text.on_accent_fill)] {
        let row = h.get_by_role_and_label(Role::ListBoxOption, label).rect();
        let text = painted_matching_text(&h, row, Some(label));
        let color = text.galley.job.sections[0].format.color;
        let color = text.override_text_color.unwrap_or(if color == egui::Color32::PLACEHOLDER { text.fallback_color } else { color });
        assert_eq!(color, rgba_color(ink), "{label} in {:?}", env.view().mode());
    }
}

#[test]
fn output_dds_settings_commit_from_the_keyboard_and_reopen_on_the_saved_choices() {
    use egui::Key;
    use materialcraft_engine::core::Value;

    let mut h = node_of("output");
    let id = h.state().session.selection[0];
    for (field, choice, position) in [("Export format", "BC1", 5), ("Mipmaps", "3 levels", 3)] {
        h.get_by_role_and_label(Role::ComboBox, field).focus();
        h.run_steps(3);
        h.key_press(Key::Space);
        h.run_steps(3);
        for _ in 0..position {
            h.key_press(Key::ArrowDown);
            h.run_steps(2);
        }
        h.key_press(Key::Enter);
        h.run_steps(3);

        assert!(h.get_by_role_and_label(Role::ComboBox, field).is_focused());
        h.key_press(Key::Space);
        h.run_steps(3);
        assert_eq!(h.get_by_role_and_label(Role::ListBoxOption, choice).accesskit_node().is_selected(), Some(true));
        h.key_press(Key::Escape);
        h.run_steps(3);
    }
    let output = h.state().session.graph().unwrap().node(id).unwrap();
    assert_eq!(output.params["export_format"], Value::Enum(5));
    assert_eq!(output.params["mipmaps"], Value::Enum(3));
}

#[test]
fn output_properties_edit_ordered_channel_assignments_and_visibility() {
    let mut h = node_of("output");
    let id = h.state().session.selection[0];

    assert!(h.query_by_role_and_label(Role::ComboBox, "Components").is_none());
    let rows = json!([{"name":"height","components":"R","colorSpace":"raw"},{"name":"roughness","components":"G"}]);
    h.state_mut().run("graph.node.output_settings", json!({"id":id.0,"usages":rows,"visibleIf":"gate"})).unwrap();
    h.run();

    assert_eq!(h.get_by_role_and_label(Role::TextInput, "Visible if").value().as_deref(), Some("gate"));
    let warning = "The visibility condition could not be evaluated. Check the expression and its input names.";

    let label = h.get_by_role_and_label(Role::Label, "Visible if").rect();
    let button = h.get_by_role_and_label(Role::Button, warning);
    assert!(button.rect().left() >= label.right() && button.rect().y_range().contains(label.center().y));
    h.get_by_role_and_label(Role::ComboBox, "Components 2").click();
    h.run();
    h.get_by_label("B").click();
    h.run();

    assert_eq!(h.state().session.graph().unwrap().node(id).unwrap().usage_bindings()[1].components.as_deref(), Some("B"));
    assert!(h.query_by_role_and_label(Role::ComboBox, "Color space").is_some());
    h.get_by_role_and_label(Role::TextInput, "Visible if").click();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.event(egui::Event::Text("true".into()));
    h.step();
    h.key_press(egui::Key::Enter);
    h.run();

    assert_eq!(h.state().session.graph().unwrap().node(id).unwrap().port_metadata.as_ref().unwrap().visible_if, "true");
    assert!(h.query_all_by_label(warning).next().is_none());
    let bindings = |h: &Harness<'_, MaterialCraftApp>| h.state().session.graph().unwrap().node(id).unwrap().usage_bindings();

    let start = h.get_by_role_and_label(Role::ComboBox, "Components 2").rect();
    let end = h.get_by_role_and_label(Role::ComboBox, "Components").rect();
    let grip_x = start.left() - (start.height() * 0.5);
    let press = egui::pos2(grip_x, start.center().y);
    let drop_at = egui::pos2(grip_x, end.top() + 1.0);
    let pointer = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.event(egui::Event::PointerMoved(press));
    h.step();
    h.event(pointer(press, true));
    h.step();
    h.event(egui::Event::PointerMoved(press + egui::vec2(0.0, -10.0)));
    h.step();
    h.event(egui::Event::PointerMoved(drop_at));
    h.step();
    h.event(pointer(drop_at, false));
    h.run();

    assert_eq!(bindings(&h)[0].name, "roughness");
    assert_eq!(bindings(&h)[1].color_space.as_deref(), Some("raw"));
    h.get_by_role_and_label(Role::Button, "Remove usage 2").click();
    h.run();

    assert_eq!(bindings(&h).len(), 1);
    h.get_by_role_and_label(Role::Button, "Add item").click();
    h.run();

    assert_eq!(bindings(&h)[1].name, "any");
    assert!(h.query_by_role_and_label(Role::ComboBox, "Component Usage 2").is_some());
}

#[test]
fn levels_switches_between_histogram_channels_and_the_numeric_parameters() {
    let mut h = node_of("levels");

    assert!(h.query_by_role_and_label(Role::ComboBox, "Histogram channel").is_some());
    assert!(h.query_by_role_and_label(Role::CheckBox, "Clamp intermediate values").is_none());
    h.get_by_label("Values").click();
    h.run();

    assert!(h.query_by_role_and_label(Role::ComboBox, "Histogram channel").is_none());
    assert!(h.query_by_role_and_label(Role::CheckBox, "Clamp intermediate values").is_some());
    h.get_by_label("Histogram").click();
    h.run();

    assert!(h.query_by_role_and_label(Role::ComboBox, "Histogram channel").is_some());
}

#[test]
fn atomic_material_inspectors_show_the_groups_their_node_uses() {
    for def in materialcraft_engine::nodes::catalog().iter().filter(|d| d.atomic) {
        let h = node_of(def.id);
        let shown = |label: &str| h.query_all_by_label(label).next().is_some();
        let port = matches!(def.id, "output" | "input_value" | "input_color" | "input_grayscale");

        assert_eq!(shown("Base parameters"), !matches!(def.id, "output" | "input_value" | "dot"), "{}", def.id);
        assert_eq!(shown("Value inputs"), !matches!(def.id, "output" | "input_value" | "dot"), "{}", def.id);
        assert_eq!(shown("Integration attributes"), port, "{}", def.id);
        if port {
            assert!(h.query_by_role_and_label(Role::Button, "Remove usage").is_none(), "{}", def.id);
        }
        assert!(!shown("Node label"), "{}", def.id);
    }
}

#[test]
fn reference_properties_open_with_parameters_and_keep_the_reference_name() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    let reference = app.run("graph.instance.add", json!({"package":"sbs://materials/pbr/bricks_001.sbs","graph":"bricks_001"})).unwrap();
    app.run("graph.select", json!({"ids":[reference["id"]]})).unwrap();
    let h = panel(app, "reference");
    assert!(h.query_by_role_and_label(Role::TextInput, "Node label").is_none());
    assert!(h.query_by_role_and_label(Role::Group, "BASE PARAMETERS").is_some());
    assert!(h.query_by_role_and_label(Role::Button, "Open graph").is_some());
    assert!(super::title(h.state()).contains("Bricks"));
}

#[test]
fn a_slider_press_changes_only_the_thumb_until_release() {
    let mut h = graphite_node("blur");
    let slider = h.get_by_role_and_label(Role::Slider, "Intensity").rect();
    let number = h.get_by_role_and_label(Role::SpinButton, "Intensity").rect();
    let linked = h.get_by_role_and_label(Role::Slider, "Height").rect();
    let track = |h: &Harness<'_, MaterialCraftApp>| {
        painted_rects(h, slider).into_iter().filter(|r| r.rect.width() > r.rect.height() * 2.0).map(|r| (r.rect, r.fill)).collect::<Vec<_>>()
    };
    let thumb =
        |h: &Harness<'_, MaterialCraftApp>| slider_marks(h, slider).into_iter().map(|(_, ink)| ink).find(|ink| ink.a() == u8::MAX).expect("slider thumb");
    let press = |h: &mut Harness<'_, MaterialCraftApp>, pos, pressed| {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    };

    let idle = thumb(&h);
    let rail = track(&h);
    assert!(rail.iter().any(|(_, ink)| *ink == idle), "the thumb and filled rail share the accent");
    let disabled = painted_rects(&h, linked);
    let gray = rgba_color(Env::of_root(&h.ctx).tokens.color.state.pressed);

    h.hover_at(slider.center());
    h.step();
    assert_eq!(track(&h), rail);
    press(&mut h, slider.center(), true);
    assert_eq!(thumb(&h), gray);
    assert_eq!(track(&h), rail);

    h.hover_at(number.center());
    h.step();
    assert_eq!(thumb(&h), gray, "dragging outside the control keeps the thumb pressed");
    let dragged = track(&h);
    assert_eq!(dragged.len(), rail.len(), "a drag must not add a track backing");
    assert!(dragged.iter().any(|(_, ink)| *ink == idle));
    press(&mut h, number.center(), false);
    assert_eq!(thumb(&h), idle);
    assert_eq!(track(&h), dragged);

    for target in [linked, number] {
        h.hover_at(target.center());
        h.step();
        press(&mut h, target.center(), true);
        assert_eq!(thumb(&h), idle);
        assert_eq!(track(&h), dragged);
        assert_eq!(painted_rects(&h, linked), disabled);
        press(&mut h, target.center(), false);
    }
}
