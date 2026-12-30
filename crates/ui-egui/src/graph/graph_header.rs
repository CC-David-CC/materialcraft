//! Breadcrumb navigation for one graph view. Each visited route records the instance that led into a linked graph.

use super::{
    graph_destination::GraphDestination, graph_header_navigation::GraphHeaderNavigation, graph_header_segment::GraphHeaderSegment, subgraph_navigation,
};
use crate::{MaterialCraftApp, function::FunctionEditor, i18n::tr, pattern::PatternEditor};
use craft_behavior::IconId;
use craft_theme::{Rgba, Variant};
use craft_ui::{
    buttons::{ActiveLook, ToggleButton},
    contract::{Bind, Gap, Meta, PopupKind, Props as _, Show as _, ShowContainer as _},
    display::Divider,
    menu::{Menu, MenuItem},
    primitives::IconSpec,
    runtime::env::Env,
    style::StyleCx,
};
use materialcraft_engine::{GraphTarget, core::NodeId};

const BREADCRUMB_FACE: Variant =
    Variant::Custom(craft_theme::CustomVariant::new::<<ToggleButton<'static> as Meta>::StyleKey>("materialcraft.breadcrumb", |tokens| {
        let mut face = Variant::GHOST.resolve(tokens);
        face.fill.hover = Rgba::TRANSPARENT;
        face.fill.pressed = Rgba::TRANSPARENT;
        face.edge = None;
        face
    }));

pub(crate) fn reset(app: &mut MaterialCraftApp, command: &str) {
    app.graph.header_path.clear();
    app.graph.header_revision = None;

    // Replaced graphs can reuse local indices and node IDs
    if matches!(command, "file.reload" | "graph.delete" | "folder.remove") {
        app.graph.visited_paths.retain(|route| route.iter().all(|segment| segment.graph.document != app.session.document_id));
    }
}

fn append(
    path: &mut Vec<GraphHeaderSegment>,
    graph: GraphTarget,
    instance: Option<NodeId>,
    function: Option<&FunctionEditor>,
    pattern: Option<&PatternEditor>,
) {
    path.push(GraphHeaderSegment { graph, editor: GraphDestination::Root, instance });
    if let Some(editor) = pattern {
        path.push(GraphHeaderSegment { graph, editor: GraphDestination::Pattern(editor.node), instance: None });
    }

    if let Some((editor, owner)) = function.and_then(|editor| Some((editor, editor.node?))) {
        path.push(GraphHeaderSegment { graph, editor: GraphDestination::Function { owner, target: editor.target.clone() }, instance: None });
    } else if let Some(crate::function::FunctionTarget::GraphBase(parameter)) = function.map(|editor| &editor.target) {
        path.push(GraphHeaderSegment { graph, editor: GraphDestination::GraphBase(*parameter), instance: None });
    }
}

fn path(app: &MaterialCraftApp) -> Vec<GraphHeaderSegment> {
    let mut path = Vec::new();
    let mut instance = None;
    for parent in &app.graph_parents {
        append(&mut path, GraphTarget { document: parent.document, graph: parent.graph }, instance, parent.function.as_ref(), parent.pattern.as_ref());
        instance = Some(parent.instance);
    }
    append(&mut path, GraphTarget::active(&app.session), instance, app.function_editor.as_ref(), app.pattern_editor.as_ref());
    path
}

#[cfg(test)]
pub(super) fn labels(app: &MaterialCraftApp) -> Vec<String> {
    path(app).iter().filter_map(|segment| segment.label(&app.session)).collect()
}

/// Keep only reachable descendants. A new editor reached through the canvas also becomes a breadcrumb choice.
fn remember(app: &mut MaterialCraftApp, live: &[GraphHeaderSegment]) {
    let revision = (app.session.revision(), app.session.library_generation());
    if app.graph.header_revision != Some(revision) {
        for route in &mut app.graph.visited_paths {
            if route.first().is_none_or(|segment| segment.graph.get(&app.session).is_err()) {
                route.clear();
            } else if let Some(invalid) = route.windows(2).position(|pair| !pair[1].reachable(&pair[0], &app.session)) {
                route.truncate(invalid + 1);
            }
        }

        app.graph.visited_paths.retain(|route| route.len() > 1);
        app.graph.header_revision = Some(revision);
    }

    if live.len() > 1 && !app.graph.visited_paths.iter().any(|route| route.starts_with(live)) {
        app.graph.visited_paths.retain(|route| !live.starts_with(route));
        app.graph.visited_paths.push(live.to_vec());
    }
}

fn visit(app: &mut MaterialCraftApp, ctx: &egui::Context, route: &[GraphHeaderSegment], active: usize, index: usize) -> bool {
    if index <= active {
        subgraph_navigation::back(app, active - index);
    } else {
        for step in active + 1..=index {
            route[step].entry().open(app, ctx);
            if path(app) != route[..=step] {
                return false;
            }
        }
    }
    path(app) == route[..=index]
}

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut egui::Ui) {
    if !app.session.has_package() || app.session.graph().is_err() {
        app.graph.header_path.clear();
        app.graph.visited_paths.clear();
        return;
    }

    let (mut route, active) = displayed(app);
    let mut navigation = None;
    crate::toolbar::section(ui, "Graph path").gap(Gap::None).show(ui, |ui, _| {
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let cx = StyleCx::of_env(&ctx, &env);
        ui.set_min_height(env.tokens.size.control.sm);
        for (index, segment) in route.iter().enumerate() {
            let Some(label) = segment.label(&app.session) else { continue };
            let Ok(graph) = segment.graph.get(&app.session) else { continue };
            ui.push_id((segment.graph.document, segment.graph.graph, index), |ui| {
                // Paint the outline below the keyboard focus ring
                let outline = (index == active).then(|| ui.painter().add(egui::Shape::Noop));
                let graphite = crate::appearance::is_graphite(&env);
                let mut button = ToggleButton::new(label.clone(), Bind::given(index == active));
                if !graphite {
                    button = button.icon(IconSpec::svg(IconId::new(segment.editor.icon(graph))));
                }
                let button = button.active_look(ActiveLook::Bare).tooltip(label.clone()).variant(BREADCRUMB_FACE).show(ui);
                if let Some(outline) = outline {
                    let rect = button.response.rect;
                    let shape = if graphite {
                        let bottom = rect.bottom() + env.tokens.space.pad.control;
                        let line = egui::Rect::from_x_y_ranges(rect.x_range(), bottom - 2.0 * env.tokens.stroke.thin..=bottom);
                        egui::Shape::rect_filled(line, 0.0, craft_ui::style::rgba_color(env.tokens.color.accent.fill))
                    } else {
                        segment.outline(rect.shrink(cx.tokens.stroke.thin), index.checked_sub(1).and_then(|i| route.get(i)), &app.session, &cx)
                    };
                    ui.painter().set(outline, shape);
                }

                if button.clicks > 0 {
                    navigation = Some(GraphHeaderNavigation::Visit(index));
                }
                Menu::context(tr("Breadcrumb actions"), &button.response).show(ui, |ui, _| {
                    if MenuItem::new(tr("Open in new tab")).show(ui).ran {
                        navigation = Some(GraphHeaderNavigation::OpenTab(index));
                    }

                    let properties = if index == 0 {
                        tr("Show graph properties")
                    } else if matches!(segment.editor, GraphDestination::GraphBase(_)) {
                        tr("Show function properties")
                    } else {
                        tr("Show node properties")
                    };
                    if MenuItem::new(properties).show(ui).ran {
                        navigation = Some(GraphHeaderNavigation::Properties(index));
                    }

                    if index > 0 {
                        Divider::horizontal().show(ui);
                        if MenuItem::new(tr("Clear breadcrumb")).show(ui).ran {
                            navigation = Some(GraphHeaderNavigation::Clear(index));
                        }
                    }
                });
                let mut choices = Vec::new();
                for visit in &app.graph.visited_paths {
                    if visit.starts_with(&route[..=index])
                        && let Some(child) = visit.get(index + 1)
                        && !choices.contains(&child)
                    {
                        choices.push(child);
                    }
                }

                if choices.is_empty() {
                    return;
                }

                let menu = format!("{} {label}", tr("Child graphs of"));
                let caret = crate::toolbar::option_button(IconSpec::svg(IconId::new("chevron_right")))
                    .glyphs(craft_ui::style::GlyphRole::ToolRail)
                    .label(menu.clone())
                    .tooltip(menu.clone())
                    .popup(PopupKind::Menu)
                    .show(ui);
                crate::toolbar::dropdown::show(ui, menu, &caret.response, |ui| {
                    for &child in &choices {
                        let Some(name) = child.label(&app.session) else { continue };
                        if MenuItem::new(name).id_salt(child).show(ui).ran {
                            navigation = Some(if route.get(index + 1) == Some(child) {
                                GraphHeaderNavigation::Visit(index + 1)
                            } else {
                                GraphHeaderNavigation::Open(index, child.clone())
                            });
                        }
                    }
                });
            });
        }
    });
    if matches!(navigation, Some(GraphHeaderNavigation::Visit(_) | GraphHeaderNavigation::Open(..) | GraphHeaderNavigation::Clear(_))) {
        crate::properties::clear_breadcrumb(app);
    }

    match navigation {
        Some(GraphHeaderNavigation::OpenTab(index)) => {
            app.graph.header_path = route;
            open_tab(app, ui.ctx(), Some(index));
            return;
        }

        Some(GraphHeaderNavigation::Visit(index)) => {
            visit(app, ui.ctx(), &route, active, index);
        }

        Some(GraphHeaderNavigation::Open(index, child)) => {
            if visit(app, ui.ctx(), &route, active, index) {
                child.entry().open(app, ui.ctx());
                route = path(app);
            }
        }

        Some(GraphHeaderNavigation::Clear(index)) => {
            if active < index || visit(app, ui.ctx(), &route, active, index - 1) {
                app.graph.visited_paths.retain(|visit| !visit.starts_with(&route[..=index]));
                route.truncate(index);
                if route.len() > 1 && !app.graph.visited_paths.iter().any(|visit| visit.starts_with(&route)) {
                    app.graph.visited_paths.push(route.clone());
                }
            }
        }

        Some(GraphHeaderNavigation::Properties(0)) => {
            crate::properties::inspect_graph(app, route[0].graph);
        }

        Some(GraphHeaderNavigation::Properties(index)) => {
            let parent = &route[index - 1];
            if let Ok(graph) = parent.graph.get(&app.session)
                && let Some(owner) = route[index].entry().owner(&parent.editor, graph)
            {
                crate::properties::inspect_owner(app, parent.graph, owner);
            }
        }
        None => {}
    }

    app.graph.header_path = route;
}

/// The displayed trail can extend past the canvas while its retained descendants still exist.
fn displayed(app: &mut MaterialCraftApp) -> (Vec<GraphHeaderSegment>, usize) {
    let live = path(app);
    let active = live.len() - 1;
    remember(app, &live);
    let route = std::mem::take(&mut app.graph.header_path);
    let reachable = route.len() == live.len() || app.graph.visited_paths.iter().any(|visit| visit.starts_with(&route));
    (if reachable && route.starts_with(&live) { route } else { live }, active)
}

/// Open a displayed breadcrumb in a separate graph view. A missing depth selects the current canvas.
pub(crate) fn open_tab(app: &mut MaterialCraftApp, ctx: &egui::Context, depth: Option<usize>) -> bool {
    if !app.session.has_package() || app.session.graph().is_err() {
        return false;
    }

    let (route, active) = displayed(app);
    let index = depth.unwrap_or(active);
    app.graph.header_path = route;
    if index >= app.graph.header_path.len() {
        return false;
    }

    // Preserve unselected descendants in the source view
    let source = app.view_tabs.active_id();
    if !super::view_tabs::duplicate_current(app) {
        return false;
    }

    let mut route = std::mem::take(&mut app.graph.header_path);
    if !visit(app, ctx, &route, active, index) {
        let fork = app.view_tabs.active_id();
        super::view_tabs::close(app, fork);
        super::view_tabs::activate(app, source);
        return false;
    }

    route.truncate(index + 1);
    app.graph.visited_paths.clear();
    remember(app, &route);
    app.graph.header_path = route;
    crate::properties::clear_breadcrumb(app);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{UiState, function::FunctionTarget};
    use egui::accesskit::{Role, Toggled};
    use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
    use serde_json::json;

    fn harness(app: MaterialCraftApp) -> egui_kittest::Harness<'static, MaterialCraftApp> {
        egui_kittest::Harness::builder()
            .with_size(egui::vec2(750.0, 160.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(|ui, app: &mut MaterialCraftApp| super::show(app, ui), app)
    }

    fn window(app: MaterialCraftApp) -> egui_kittest::Harness<'static, MaterialCraftApp> {
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1600.0, 960.0)).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
            app
        });
        h.run_steps(4);
        h
    }

    fn icon_in(shape: &egui::Shape, bounds: egui::Rect) -> Option<&egui::Mesh> {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| icon_in(shape, bounds)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().find_map(|shape| icon_in(&shape.shape, bounds.intersect(shape.clip_rect))),
            egui::Shape::Mesh(mesh)
                if mesh.texture_id != egui::TextureId::default()
                    && bounds.contains_rect(mesh.calc_bounds())
                    && !mesh.indices.is_empty()
                    && mesh.vertices.iter().all(|v| v.color.a() > 0) =>
            {
                Some(mesh)
            }
            _ => None,
        }
    }

    /// Match the inked atlas image inside the closed button to the active icon pack's right chevron.
    fn assert_caret_painted(h: &egui_kittest::Harness<'_, MaterialCraftApp>, bounds: egui::Rect) {
        let actual =
            h.output().shapes.iter().find_map(|shape| icon_in(&shape.shape, bounds.intersect(shape.clip_rect))).expect("visible icon inside the child chooser");
        let env = Env::of_root(&h.ctx);
        let expected_side = env.tokens.size.icon.lg.min(bounds.width()).min(bounds.height());
        assert!(
            actual.calc_bounds().height() >= expected_side - 1.0,
            "the chevron fills the tool-rail glyph slot, got {:?} in {bounds:?}, expected {expected_side}",
            actual.calc_bounds()
        );
        let layer = egui::LayerId::new(egui::Order::Debug, egui::Id::unique("expected child chevron"));
        let icon = IconSpec::svg(IconId::new("chevron_right"));
        craft_ui::primitives::paint_icon(&h.ctx.layer_painter(layer), &env.tokens, env.direction, actual.calc_bounds(), &icon);
        let reference = h.ctx.graphics_mut(|layers| std::mem::take(layers.entry(layer)));
        assert!(
            reference.all_entries().any(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) => mesh.texture_id == actual.texture_id && mesh.vertices.iter().map(|v| v.uv).eq(actual.vertices.iter().map(|v| v.uv)),
                _ => false,
            }),
            "the closed chooser draws the right-facing chevron"
        );
    }

    #[test]
    fn breadcrumb_tabs_keep_the_original_nested_editor_when_the_other_view_navigates_or_closes() {
        use materialcraft_engine::core::{FunctionGraph, Graph, Value};
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("graph.rename", json!({"name": "Surface"})).unwrap();
        let graph = app.session.graph_mut().unwrap();
        let instance = graph.add_node("graph_instance", [0.0; 2]);
        graph.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text("Detail".into()));
        let mut child = Graph::new("Detail");
        let processor = child.add_node("pixel_processor", [0.0; 2]);
        child.node_mut(processor).unwrap().params.insert("function".into(), Value::Function(Box::new(FunctionGraph::constant(Value::Float(0.5)))));
        app.session.pkg.graphs.push(child);
        app.session.selection = vec![instance];
        let mut h = window(app);
        let dock_caption = h.get(By::new().role(Role::Tab).label_contains("Surface - Graph")).rect();
        let neighbor = h.get(By::new().role(Role::Tab).label("Explorer")).rect();
        assert!(neighbor.y_range().contains(dock_caption.center().y));
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "graph.node.edit");
        h.state_mut().run("graph.select", json!({"ids": [processor]})).unwrap();
        crate::menus::invoke(h.state_mut(), &ctx, "graph.node.edit");
        crate::menus::invoke(h.state_mut(), &ctx, "edit.selectAll");
        h.run_steps(3);
        let original = labels(h.state());
        assert_eq!(&original[..2], ["Surface", "Detail"]);
        let camera = crate::state::GraphCamera { pan: [90.0, -170.0], zoom: 1.5, ..Default::default() };
        h.state_mut().ui.graph_camera = camera;
        let selection = h.state().function_editor.as_ref().unwrap().selection.clone();
        assert!(!selection.is_empty());
        let open = By::new().role(Role::MenuItem).label("Open in new tab");
        let tab = By::new().role(Role::Tab).label_contains("Surface - Graph");
        let root = By::new().role(Role::Button).label("Surface");
        let leaf = By::new().role(Role::Button).label(&original[2]);
        let breadcrumb = h.get(root.clone()).rect();
        let canvas = h.state().graph.view;

        h.get(leaf.clone()).click_secondary();
        h.run_steps(3);
        h.get(open.clone()).click();
        h.run_steps(3);

        assert_eq!(labels(h.state()), original);
        assert_eq!(h.get_all(tab.clone()).count(), 2);
        let panel_headers = egui::Rect::from_min_max(egui::pos2(canvas.left(), dock_caption.top()), egui::pos2(canvas.right(), h.state().graph.view.top()));
        let graph_tabs: Vec<_> = h.query_all(By::new().role(Role::Tab)).map(|row| row.rect()).filter(|rect| panel_headers.contains(rect.center())).collect();
        assert_eq!(graph_tabs.len(), 2, "only the two graph views occupy the header above the canvas");
        assert!(graph_tabs.iter().all(|tab| dock_caption.y_range().contains(tab.center().y) && tab.bottom() <= h.get(root.clone()).rect().top()));
        assert!(breadcrumb.y_range().contains(h.get(root.clone()).rect().center().y), "the breadcrumb stays directly beneath the dock title row");
        assert!((h.state().graph.view.top() - canvas.top()).abs() < breadcrumb.height() * 0.5, "opening a tab adds no row above the canvas");
        h.get(root.clone()).click();
        h.run_steps(3);

        assert_eq!(labels(h.state()), ["Surface"]);
        assert!(h.query(leaf.clone()).is_some());
        assert_eq!(h.get_all(tab.clone()).count(), 2);
        let other_camera = h.state().ui.graph_camera;
        assert_ne!(other_camera, camera);

        h.get_all(tab.clone()).next().unwrap().click();
        h.run_steps(3);

        assert_eq!(labels(h.state()), original);
        assert_eq!(h.state().function_editor.as_ref().unwrap().selection, selection);
        assert_eq!(h.state().ui.graph_camera, camera);
        h.get_all(tab.clone()).last().unwrap().click();
        h.run_steps(3);

        assert_eq!(labels(h.state()), ["Surface"]);
        assert_eq!(h.state().ui.graph_camera, other_camera);
        let close = crate::i18n::trf("Close {title}", &[("title", &"Surface - Graph")]);
        h.get_all(By::new().role(Role::Button).label(&close)).last().unwrap().click();
        h.run_steps(3);

        assert_eq!(labels(h.state()), original);
        assert_eq!(h.state().function_editor.as_ref().unwrap().selection, selection);
        assert_eq!(super::super::view_tabs::tabs(h.state()).len(), 1);

        h.get(root).focus();
        h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F10);
        h.run_steps(3);
        h.get(open).click();
        h.run_steps(3);

        assert_eq!(labels(h.state()), ["Surface"]);
        assert!(h.query(leaf).is_none());
        assert!(h.query(By::new().role(Role::Button).label("Child graphs of Surface")).is_none());
        assert_eq!(h.get_all(tab.clone()).count(), 2);
        h.get_all(tab).next().unwrap().click();
        h.run_steps(3);

        assert_eq!(labels(h.state()), original);
    }

    fn outlined(shape: &egui::Shape, area: egui::Rect, color: Option<egui::Color32>) -> bool {
        match shape {
            egui::Shape::Vec(parts) => parts.iter().any(|part| outlined(part, area, color)),
            egui::Shape::PaintChunk(parts) => parts.iter().any(|part| outlined(&part.shape, area, color)),
            egui::Shape::Rect(part) => {
                part.stroke.width > 0.0
                    && part.stroke.color.a() > 0
                    && color.is_none_or(|expected| part.stroke.color == expected)
                    && part.rect.min.distance(area.min) < 1.0
                    && part.rect.max.distance(area.max) < 1.0
            }
            _ => false,
        }
    }

    #[test]
    fn editing_a_parameter_function_draws_the_function_outline() {
        for (parameter, base, label) in [("intensity", false, "Intensity [Blur]"), ("randomseed", true, "Random seed [Blur]")] {
            let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
            let owner = app.run("graph.node.add", json!({"def":"blur"})).unwrap()["id"].clone();
            let target = json!({"id":owner,"param":parameter,"base":base});
            app.run("graph.node.function", target.clone()).unwrap();
            app.run("graph.node.function.edit", target).unwrap();
            let mut h = harness(app);
            h.run_steps(3);

            let button = h.get_by_role_and_label(Role::Button, label);

            assert_eq!(button.accesskit_node().data().toggled(), Some(Toggled::True));
            let env = Env::of_root(&h.ctx);
            let cx = StyleCx::of_env(&h.ctx, &env);
            let bounds = button.rect().shrink(cx.tokens.stroke.thin);

            assert!(h.output().shapes.iter().any(|s| outlined(&s.shape, bounds, Some(egui::Color32::WHITE))), "{label}");
        }
    }

    #[test]
    fn dock_title_actions_follow_the_selected_graph_tab_and_hold_the_properties_target() {
        for (theme, mode) in crate::appearance::brightness_choices() {
            check_dock_title_actions(theme, mode, true);
        }
        // A suite theme outside the brightness presets retains its own hover fills.
        let studio = craft_theme::ThemePair::same(craft_theme::ThemeId::parse("craft.studio").unwrap());
        check_dock_title_actions(studio, craft_theme::ModeChoice::Dark, false);
    }

    fn check_dock_title_actions(theme: craft_theme::ThemePair, mode: craft_theme::ModeChoice, graphite: bool) {
        use crate::docking::Panel;

        fn painted(shape: &egui::Shape, clip: egui::Rect, matches: &impl Fn(egui::Rect, egui::Color32) -> bool) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Vec(parts) => parts.iter().find_map(|part| painted(part, clip, matches)),
                egui::Shape::PaintChunk(parts) => parts.iter().find_map(|part| painted(&part.shape, clip.intersect(part.clip_rect), matches)),
                egui::Shape::Rect(rect) => matches(rect.rect.intersect(clip), rect.fill).then_some(rect.fill),
                _ => None,
            }
        }

        fn caption_ink(shape: &egui::Shape, name: &str, area: egui::Rect) -> Option<egui::Color32> {
            match shape {
                egui::Shape::Vec(parts) => parts.iter().find_map(|part| caption_ink(part, name, area)),
                egui::Shape::PaintChunk(parts) => parts.iter().find_map(|part| caption_ink(&part.shape, name, area.intersect(part.clip_rect))),
                egui::Shape::Text(text) if text.galley.text() == name && area.contains(text.galley.rect.translate(text.pos.to_vec2()).center()) => {
                    let section = text.galley.job.sections.first()?.format.color;
                    Some(text.override_text_color.unwrap_or(if section == egui::Color32::PLACEHOLDER { text.fallback_color } else { section }))
                }
                _ => None,
            }
        }

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.ui.prefs.appearance.theme = Some(theme);
        app.ui.prefs.appearance.mode = Some(mode);
        let accent_bar = graphite && mode == craft_theme::ModeChoice::Light;
        app.run("graph.rename", json!({"name":"Surface"})).unwrap();
        app.run("file.new", json!({"name":"Detail","template":"empty"})).unwrap();
        let detail = app.session.graph;
        let document = app.session.document_id;
        app.run("graph.open", json!({"graph":"Surface"})).unwrap();
        let mut h = window(app);
        let control = |template, title: &str| crate::i18n::trf(template, &[("title", &title)]);
        let properties = crate::properties::title(h.state());
        let sizes = |h: &egui_kittest::Harness<'_, MaterialCraftApp>, button: egui::Rect| {
            let glyph = h.output().shapes.iter().find_map(|s| icon_in(&s.shape, button.intersect(s.clip_rect))).expect("visible title glyph").calc_bounds();
            let pixels = glyph.min.to_vec2() * h.ctx.pixels_per_point();
            let rounded = egui::vec2(pixels.x.round(), pixels.y.round());

            assert!((pixels - rounded).length() < 0.05, "title glyph starts on a device pixel: {glyph:?}");
            (button.size(), glyph.size())
        };
        let graph_close = h.get(By::new().role(Role::Button).label("Close Surface - Graph")).rect();
        let graph_sizes = sizes(&h, graph_close);
        let save = h.get(By::new().role(Role::Button).label("Save")).rect();
        let export = h.get(By::new().role(Role::Button).label("Export menu")).rect();
        let maximize = h.get(By::new().role(Role::Button).label("Maximize Surface - Graph")).rect();
        assert!((graph_close.width() - graph_close.height()).abs() < 0.01);
        assert_eq!(graph_close.size(), save.size(), "dock actions match the toolbar");
        assert!(((graph_close.left() - maximize.right()) - (export.left() - save.right())).abs() < 1.0 / h.ctx.pixels_per_point());
        if graphite {
            let env = Env::of_root(&h.ctx);
            let colors = &env.tokens.color;
            let contrast = |button: egui::Rect, surface| {
                let glyph = h.output().shapes.iter().find_map(|s| icon_in(&s.shape, button.intersect(s.clip_rect))).expect("resting glyph");
                craft_theme::contrast_ratio(craft_theme::Rgba(glyph.vertices[0].color.to_array()), surface)
            };
            let tool = contrast(save, colors.surface.panel);
            let bar = if accent_bar { colors.accent.fill } else { colors.surface.title };
            let dock = contrast(graph_close, bar);
            assert!(tool >= 3.0 && dock >= 3.0, "resting glyph contrast on toolbar {tool}, dock {dock}");
            assert!(tool < craft_theme::contrast_ratio(colors.text.normal, colors.surface.panel));
            assert!(dock < craft_theme::contrast_ratio(craft_theme::Rgba::WHITE, bar));
        }

        for (panel, title) in [(Panel::Graph, "Surface - Graph"), (Panel::Properties, properties.as_str()), (Panel::Explorer, "Explorer")] {
            let body = h.state().ui.dock.body_rect(panel).unwrap();
            let close = h.get(By::new().role(Role::Button).label(&control("Close {title}", title))).rect();

            assert!((body.right() - close.right()).abs() < close.width(), "the {title} title controls end at the right panel edge: {close:?} vs {body:?}");
        }

        let mut button_hover = None;
        for (action, panel) in [("Pin", "Surface - Graph"), ("Pin", "Properties"), ("Undock", "2D VIEW"), ("Pin", "3D View"), ("Close", "Explorer")] {
            let button = h
                .get_all(By::new().role(Role::Button).label_contains(panel))
                .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with(&format!("{action} ")) && label.ends_with(panel)))
                .unwrap()
                .rect();

            assert_eq!(sizes(&h, button), graph_sizes, "{panel} {action} uses the graph title's control and glyph sizes");

            h.event(egui::Event::PointerMoved(button.center()));
            h.run_steps(5);
            let hover = |rect: egui::Rect, ink: egui::Color32| rect.min.distance(button.min) < 1.0 && rect.max.distance(button.max) < 1.0 && ink.a() > 0;
            let fill = h.output().shapes.iter().find_map(|s| painted(&s.shape, s.clip_rect, &hover));
            if graphite {
                assert!(fill.is_none(), "{action} in {panel} leaves its background unchanged");
                let glyph = h.output().shapes.iter().find_map(|s| icon_in(&s.shape, button.intersect(s.clip_rect))).expect("hovered glyph");
                assert!(glyph.vertices.iter().all(|v| v.color == egui::Color32::WHITE), "{action} in {panel} highlights its glyph");
            } else {
                let fill = fill.unwrap_or_else(|| panic!("{action} in {panel} needs a hover fill"));
                assert_eq!(*button_hover.get_or_insert(fill), fill, "corresponding title buttons share their hover fill");
            }
            assert!(!h.output().shapes.iter().any(|s| outlined(&s.shape, button, None)), "{action} in {panel} has no hover border");
        }

        let ctx = h.ctx.clone();

        assert!(open_tab(h.state_mut(), &ctx, None));
        h.state_mut().run("graph.open", json!({"graph":"Detail"})).unwrap();
        h.run_steps(3);

        for (current, background) in [("Detail - Graph", "Surface - Graph"), ("Surface - Graph", "Detail - Graph")] {
            let active = h.get(By::new().role(Role::Tab).label_contains(current));

            assert_eq!(active.accesskit_node().is_selected(), Some(true));

            let rect = active.rect();
            for action in ["Pin {title}", "Undock {title}", "Maximize {title}", "Close {title}"] {
                let button = h.get(By::new().role(Role::Button).label(&control(action, current))).rect();

                assert_eq!(sizes(&h, button), graph_sizes, "the graph tab strip uses the single title's sizes");
                assert!(rect.y_range().contains(button.center().y));
                let inactive = h.query(By::new().role(Role::Button).label(&control(action, background))).is_some();

                assert_eq!(inactive, action == "Close {title}");
            }

            let inactive = h.get(By::new().role(Role::Tab).label_contains(background));

            assert_eq!(inactive.accesskit_node().is_selected(), Some(false));
            let other = inactive.rect();
            let active_close = h.get(By::new().role(Role::Button).label(&control("Close {title}", current))).rect();
            let group = h.get(By::new().role(Role::TabList).label("Graph tabs")).rect();
            let env = Env::of_root(&h.ctx);
            let surface = &env.tokens.color.surface;
            let ink = |color| craft_ui::style::rgba_color(color);
            let (active_text, inactive_text) = if accent_bar {
                (craft_theme::Rgba::WHITE, env.tokens.color.text.on_accent_fill)
            } else {
                (env.tokens.color.text.normal, env.tokens.color.text.muted)
            };
            for (label, area, expected) in [(current, rect, active_text), (background, other, inactive_text)] {
                let painted =
                    h.output().shapes.iter().find_map(|part| caption_ink(&part.shape, &label.replace(" - Graph", " - GRAPH"), area.intersect(part.clip_rect)));

                assert_eq!(painted, Some(ink(expected)), "{label} uses the panel title foreground for its selection state");
            }

            let face = |bounds: egui::Rect, fill| {
                fill == ink(if accent_bar { env.tokens.color.accent.fill_hover } else { surface.background })
                    && bounds.contains(rect.center())
                    && bounds.contains(active_close.center())
                    && !bounds.contains(other.center())
            };

            let rail = |bounds: egui::Rect, fill| {
                fill == ink(crate::appearance::dock_title_fill(&env)) && bounds.height() <= group.height() + 1.0 && bounds.contains_rect(group.shrink(1.0))
            };

            assert!(h.output().shapes.iter().any(|s| painted(&s.shape, s.clip_rect, &face).is_some()), "one selected face spans the title and its actions");
            assert!(h.output().shapes.iter().any(|s| painted(&s.shape, s.clip_rect, &rail).is_some()), "the dock title fill spans the document tab rail");
            let (first, second) = if rect.left() < other.left() { (current, other) } else { (background, rect) };
            let close = h.get(By::new().role(Role::Button).label(&control("Close {title}", first))).rect();

            assert!(close.right() <= second.left(), "each view keeps its actions beside its own title");
            if first == background {
                let inset = (group.height() - close.height()) / 2.0;

                assert!((second.left() - close.right() - inset).abs() <= 1.0, "the inactive Close keeps the same gap beside and above its hover face");
            }

            let close = h.get(By::new().role(Role::Button).label(&control("Close {title}", background))).rect();

            assert_eq!(sizes(&h, close), graph_sizes, "the inactive tab's Close uses the same sizes");
            let margin = egui::pos2(close.right() + (group.height() - close.height()) / 4.0, close.center().y);
            for point in [other.center(), close.center(), margin] {
                h.event(egui::Event::PointerMoved(point));
                h.run_steps(2);
                let hovered = |bounds: egui::Rect, fill| {
                    fill == ink(crate::appearance::dock_tab_fill(&env, false))
                        && [other.center(), close.center(), margin].into_iter().all(|at| bounds.contains(at))
                        && !bounds.contains(rect.center())
                };

                assert_eq!(
                    h.output().shapes.iter().any(|s| painted(&s.shape, s.clip_rect, &hovered).is_some()),
                    !(graphite && close.contains(point)),
                    "hovering {point:?} fills the inactive tab except over the Graphite Close button"
                );
            }

            h.event(egui::Event::PointerMoved(other.center()));
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton { pos: other.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
                h.run_steps(1);
            }
            h.run_steps(3);
            let tab = h.get(By::new().role(Role::Tab).label_contains(background));

            assert_eq!(tab.accesskit_node().is_selected(), Some(true));
            for color in [env.tokens.color.line.focus, env.tokens.color.text.normal] {
                assert!(
                    !h.output().shapes.iter().any(|s| outlined(&s.shape, tab.rect(), Some(ink(color)))),
                    "pointer selection leaves the tab face unoutlined"
                );
            }
        }

        h.get(By::new().role(Role::Tab).label_contains("Detail - Graph")).focus();
        h.key_press(egui::Key::Home);
        h.run_steps(3);
        let first = h.get(By::new().role(Role::Tab).label_contains("Surface - Graph"));
        let neutral = if accent_bar { egui::Color32::WHITE } else { craft_ui::style::rgba_color(Env::of_root(&h.ctx).tokens.color.text.normal) };

        assert_eq!(first.accesskit_node().is_selected(), Some(true));
        assert!(h.output().shapes.iter().any(|s| outlined(&s.shape, first.rect(), Some(neutral))), "keyboard navigation shows a contrasting focus ring");

        h.key_press(egui::Key::End);
        h.run_steps(3);

        assert_eq!(h.get(By::new().role(Role::Tab).label_contains("Detail - Graph")).accesskit_node().is_selected(), Some(true));

        h.get(By::new().role(Role::Button).label(&control("Close {title}", "Surface - Graph"))).click();
        h.run_steps(3);

        assert_eq!(labels(h.state()), ["Detail"]);

        let title = crate::properties::title(h.state());
        for action in ["Pin {title}", "Undock {title}", "Maximize {title}", "Close {title}"] {
            let button = h.get(By::new().role(Role::Button).label(&control(action, &title))).rect();
            let caption = h.get(By::new().role(Role::Tab).label_contains(&title)).rect();

            assert!(caption.y_range().contains(button.center().y));
        }

        h.get(By::new().role(Role::Button).label(&control("Maximize {title}", &title))).click();
        h.run_steps(3);

        assert!(h.state().ui.dock.is_maximized());

        h.get(By::new().role(Role::Button).label(&control("Restore {title}", &title))).click();
        h.run_steps(3);

        assert!(!h.state().ui.dock.is_maximized());

        h.get(By::new().role(Role::Button).label(&control("Pin {title}", &title))).click();
        h.run_steps(3);
        crate::explorer::select(h.state_mut(), crate::explorer::ExplorerTarget::Graph { document, index: 0 });
        h.run_steps(3);

        assert_eq!(h.state().session.graph, detail);
        assert_eq!(crate::properties::title(h.state()), title);

        let name = control("Unpin {title}", &title);
        let unpin = h.get(By::new().role(Role::Button).label(&name));
        if graphite {
            let pin = unpin.rect();
            let glyph = h.output().shapes.iter().find_map(|s| icon_in(&s.shape, pin.intersect(s.clip_rect))).expect("selected pin");
            assert!(glyph.vertices.iter().all(|v| v.color == egui::Color32::WHITE), "a pinned control keeps its white glyph after hover");
        }
        unpin.click();
        h.run_steps(3);

        assert_eq!(crate::properties::title(h.state()), "Surface - Properties");
    }

    #[test]
    fn graph_owned_function_breadcrumb_reopens_the_same_driver_without_a_node_owner() {
        use materialcraft_engine::core::{BaseParameter, FunctionGraph, Value};
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("graph.rename", json!({"name":"Host"})).unwrap();
        let host = GraphTarget::active(&app.session);
        let driver = FunctionGraph::constant(Value::Int2([-2, 1]));
        app.run("graph.baseFunction", json!({"param":"outputsize","function":driver})).unwrap();
        let mut h = harness(app);
        subgraph_navigation::open_graph_base(h.state_mut(), host, BaseParameter::OutputSize);
        h.run_steps(3);
        h.get(By::new().role(Role::Button).label("Host")).click();
        h.run_steps(3);
        assert!(h.state().function_editor.is_none());
        h.get(By::new().role(Role::Button).label("Output size")).click();
        h.run_steps(3);
        let editor = h.state().function_editor.as_ref().unwrap();
        assert_eq!(editor.current(h.state()), Some(&driver));
        assert_eq!(editor.node, None);
        assert_eq!(editor.target, FunctionTarget::GraphBase(BaseParameter::OutputSize));
    }

    #[test]
    fn graph_header_same_label_rows_reopen_their_own_processor() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("graph.rename", json!({"name":"Processors"})).unwrap();
        let ids: Vec<_> = (0..2).map(|_| NodeId(app.run("graph.node.add", json!({"def":"pixel_processor"})).unwrap()["id"].as_u64().unwrap())).collect();
        let mut h = harness(app);
        for &id in &ids {
            subgraph_navigation::open_function(h.state_mut(), id, FunctionTarget::Parameter("function".into()));
            h.run_steps(3);
            h.get(By::new().role(Role::Button).label("Processors")).click();
            h.run_steps(3);
        }

        let label = GraphDestination::Function { owner: ids[0], target: FunctionTarget::Parameter("function".into()) }
            .label(&h.state().session.pkg, h.state().session.graph().unwrap());
        for (index, &id) in ids.iter().enumerate() {
            h.get(By::new().role(Role::Button).label("Child graphs of Processors")).click();
            h.run_steps(3);
            let rows: Vec<_> = h.get_all(By::new().role(Role::MenuItem).label(&label)).collect();
            assert_eq!(rows.len(), ids.len());
            assert_ne!(rows[0].accesskit_node().id(), rows[1].accesskit_node().id());
            rows[index].click();
            h.run_steps(3);

            assert_eq!(h.state().function_editor.as_ref().unwrap().node, Some(id));
        }
    }

    #[test]
    fn graph_header_caret_switches_children_and_open_replaces_the_visible_path() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("graph.rename", json!({"name":"Alpha"})).unwrap();
        app.run("graph.duplicate", json!({"graph": 0})).unwrap();
        app.run("graph.rename", json!({"name":"Beta"})).unwrap();
        app.run("graph.open", json!({"graph": 0})).unwrap();
        let mut processor = |def| NodeId(app.run("graph.node.add", json!({"def":def})).unwrap()["id"].as_u64().unwrap());
        let pixel = processor("pixel_processor");
        let value = processor("value_processor");
        for owner in [pixel, value] {
            let graph = app.session.graph().unwrap();
            assert!(!graph.node(owner).unwrap().params.contains_key("function"));
            assert!(GraphDestination::Function { owner, target: FunctionTarget::Parameter("function".into()) }.exists(graph));
        }

        let function_label = |id| {
            let definition = materialcraft_engine::nodes::find(id).unwrap();
            format!("{} [{}]", definition.param("function").unwrap().label, definition.label)
        };

        let pixel_label = function_label("pixel_processor");
        let value_label = function_label("value_processor");
        let mut h = harness(app);
        h.run_steps(3);

        let alpha = By::new().role(Role::Button).label("Alpha");
        let caret = By::new().role(Role::Button).label("Child graphs of Alpha");
        let pixel_button = By::new().role(Role::Button).label(&pixel_label);
        let value_button = By::new().role(Role::Button).label(&value_label);
        assert_eq!(h.get(alpha.clone()).accesskit_node().data().toggled(), Some(Toggled::True));
        assert!(h.query(caret.clone()).is_none());
        let enter = |app: &mut MaterialCraftApp, id| subgraph_navigation::open_function(app, id, FunctionTarget::Parameter("function".into()));
        enter(h.state_mut(), pixel);
        h.run_steps(3);

        assert_eq!(h.state().function_editor.as_ref().unwrap().node, Some(pixel));
        assert_eq!(h.get(alpha.clone()).accesskit_node().data().toggled(), Some(Toggled::False));
        assert_eq!(h.get(pixel_button.clone()).accesskit_node().data().toggled(), Some(Toggled::True));
        assert_caret_painted(&h, h.get(caret.clone()).rect());
        assert!(h.query(By::new().role(Role::Button).label(&format!("Child graphs of {pixel_label}"))).is_none());

        h.get(alpha.clone()).click();
        h.run_steps(3);

        assert!(h.state().function_editor.is_none());
        assert_eq!(h.get(alpha.clone()).accesskit_node().data().toggled(), Some(Toggled::True));
        assert_eq!(h.get(pixel_button.clone()).accesskit_node().data().toggled(), Some(Toggled::False));
        h.get(caret.clone()).focus();
        h.key_press(egui::Key::Enter);
        h.run_steps(3);

        assert!(h.query(By::new().role(Role::MenuItem).label(&value_label)).is_none());
        h.get(By::new().role(Role::MenuItem).label(&pixel_label)).click();
        h.run_steps(3);

        assert_eq!(h.state().function_editor.as_ref().unwrap().node, Some(pixel));

        h.get(alpha.clone()).click();
        h.run_steps(3);
        enter(h.state_mut(), value);
        h.run_steps(3);
        h.get(caret.clone()).click();
        h.run_steps(3);
        h.get(By::new().role(Role::MenuItem).label(&pixel_label)).click();
        h.run_steps(3);

        assert_eq!(h.state().function_editor.as_ref().unwrap().node, Some(pixel));
        h.get(caret.clone()).click();
        h.run_steps(3);

        assert!(h.query(By::new().role(Role::MenuItem).label(&pixel_label)).is_some());
        h.get(By::new().role(Role::MenuItem).label(&value_label)).click();
        h.run_steps(3);

        assert_eq!(h.state().function_editor.as_ref().unwrap().node, Some(value));
        assert_eq!(labels(h.state()), ["Alpha", value_label.as_str()]);
        assert!(h.query(pixel_button).is_none());
        assert_eq!(h.get(value_button.clone()).accesskit_node().data().toggled(), Some(Toggled::True));

        h.get(alpha.clone()).click_secondary();
        h.run_steps(3);

        assert!(h.query(By::new().role(Role::MenuItem).label("Clear breadcrumb")).is_none());
        h.get(By::new().role(Role::MenuItem).label("Show graph properties")).click();
        h.run_steps(3);

        assert_eq!(h.state().function_editor.as_ref().unwrap().node, Some(value));
        assert_eq!(crate::properties::title(h.state()), "Alpha - Properties");
        h.get(value_button.clone()).click_secondary();
        h.run_steps(3);
        h.get(By::new().role(Role::MenuItem).label("Show node properties")).click();
        h.run_steps(3);

        assert_eq!(h.state().function_editor.as_ref().unwrap().node, Some(value));
        let node_label = crate::graph::node_label(h.state().session.graph().unwrap().node(value).unwrap());
        assert_eq!(crate::properties::title(h.state()), format!("{node_label} - Properties"));
        h.get(value_button.clone()).focus();
        h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F10);
        h.run_steps(3);
        h.get(By::new().role(Role::MenuItem).label("Clear breadcrumb")).click();
        h.run_steps(3);

        assert!(h.state().function_editor.is_none());
        assert!(h.query(value_button.clone()).is_none());
        h.get(caret.clone()).click();
        h.run_steps(3);

        assert!(h.query(By::new().role(Role::MenuItem).label(&value_label)).is_none());
        h.get(By::new().role(Role::MenuItem).label(&pixel_label)).click();
        h.run_steps(3);
        h.get(alpha.clone()).click();
        h.run_steps(3);
        h.get(By::new().role(Role::Button).label(&pixel_label)).click();
        h.run_steps(3);

        assert_eq!(h.state().function_editor.as_ref().unwrap().node, Some(pixel));
        h.get(alpha.clone()).click();
        h.run_steps(3);
        h.state_mut().run("edit.delete", json!({"ids":[pixel]})).unwrap();
        h.run_steps(3);

        assert!(h.query(caret).is_none());
        assert!(h.query(By::new().role(Role::Button).label(&pixel_label)).is_none());
        enter(h.state_mut(), value);
        h.run_steps(3);
        h.state_mut().run("graph.open", json!({"graph": 1})).unwrap();
        h.run_steps(3);

        assert_eq!(labels(h.state()), ["Beta"]);
        assert!(h.query(alpha).is_none());
        assert!(h.query(value_button).is_none());
        assert_eq!(h.state().session.graph_tabs(), [GraphTarget::active(&h.state().session)]);
        assert_eq!(h.state().session.pkg.graphs.len(), 2);
        assert!(h.state_mut().run("graph.tab.next", json!({})).is_none());
        assert!(h.state_mut().run("graph.tab.close", json!({})).is_none());
    }
}
