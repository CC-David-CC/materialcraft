use crate::MaterialCraftApp;
use materialcraft_engine::{
    GraphTab, GraphTarget, MaterialPreview, MaterialScalars, MaterialSource, Session,
    core::{MaterialChannel, NodeId},
    eval::NodeOutput,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
};

/// The panel owns its channel bindings and retains their last images while another package is active.
pub(super) struct PinnedMaterial {
    document: u64,
    graphs: Vec<GraphTab>,
    preview: MaterialPreview,
    sources: BTreeMap<MaterialChannel, MaterialSource>,
    images: BTreeMap<MaterialChannel, (u64, NodeOutput)>,
    scalars: MaterialScalars,
}

impl PinnedMaterial {
    pub(super) fn update(&mut self, session: &Session) {
        if session.document_id != self.document {
            return;
        }

        // Keep the graph values with the retained pixels during a graph switch or a pending cook.
        if self.graphs.iter().all(|tab| session.preview_cooked(tab.target.graph).is_some()) {
            self.scalars = self.preview.scalar_values(session);
        }
        for (channel, source) in &self.sources {
            if let Some(output) = session.channel_output(*channel, source).filter(|output| output.image_info().is_some()) {
                let key = session.channel_source_key(*channel, source);
                if self.images.get(channel).is_none_or(|(old, _)| *old != key) {
                    self.images.insert(*channel, (key, output.clone()));
                }
            } else if session.channel_error(*channel, source).is_some() {
                self.images.remove(channel);
            }
        }
    }
}

pub(super) fn outputs<'a>(pin: &'a Option<PinnedMaterial>, session: &'a Session) -> Vec<(&'static str, &'a NodeOutput)> {
    match pin {
        Some(pin) => pin.images.iter().map(|(channel, (_, output))| (channel.id(), output)).collect(),
        None => session.material_outputs(),
    }
}

pub(super) struct Assignment {
    pub document: u64,
    pub channel: MaterialChannel,
    pub source: MaterialSource,
    pub explicit: bool,
    pub available: bool,
}

/// Keep the source visible during a pending cook, including while another document is active.
pub(super) fn assignments(app: &MaterialCraftApp) -> Vec<Assignment> {
    let session = &app.session;
    let (document, preview, sources) = if let Some(pin) = &app.view3d.pinned {
        (pin.document, &pin.preview, pin.sources.clone())
    } else {
        (session.document_id, &session.material_preview, session.material_preview.sources(&session.pkg))
    };
    let images = outputs(&app.view3d.pinned, session);
    sources
        .into_iter()
        .map(|(channel, source)| Assignment {
            document,
            channel,
            source,
            explicit: preview.channels.contains_key(&channel),
            available: images.iter().any(|(name, _)| *name == channel.id()),
        })
        .collect()
}

pub(super) fn graph_model(app: &MaterialCraftApp) -> Option<materialcraft_engine::geom::view::Shader> {
    if let Some(pin) = &app.view3d.pinned
        && let Ok(package) = app.session.package(pin.document)
    {
        return pin.preview.graph_model(package);
    }
    app.session.material_preview.graph_model(&app.session.pkg)
}

pub(super) fn preview_model(app: &MaterialCraftApp) -> Option<materialcraft_engine::geom::view::Shader> {
    if let Some(pin) = &app.view3d.pinned
        && let Ok(package) = app.session.package(pin.document)
    {
        return pin.preview.preview_model(package, &pin.sources);
    }
    app.session.preview_model()
}

pub(super) fn rendered_view(app: &MaterialCraftApp) -> materialcraft_engine::View3d {
    if let Some(pin) = &app.view3d.pinned
        && let Ok(package) = app.session.package(pin.document)
    {
        let model = pin.preview.preview_model(package, &pin.sources);
        return app.session.rendered_view3d_with_inputs(&pin.preview, package, model, &pin.scalars);
    }

    app.session.rendered_view3d()
}

pub(super) fn apply_scalars(app: &MaterialCraftApp, view: &mut std::borrow::Cow<'_, materialcraft_engine::View3d>) {
    let live;
    let scalars = if let Some(pin) = &app.view3d.pinned {
        &pin.scalars
    } else {
        live = app.session.material_preview.scalar_values(&app.session);
        &live
    };
    if !scalars.is_empty() {
        scalars.apply_to(view.to_mut());
    }
}

/// Offer a reset only for an explicit override with a live or retained graph value.
pub(super) fn overrides_graph_value(app: &MaterialCraftApp, index: usize, id: &str) -> bool {
    let view = &app.session.view3d;
    let stored = match index.checked_sub(1) {
        Some(slot) => view.materials.get(slot).is_some_and(|material| material.material.contains_key(id)),
        None => view.material.contains_key(id),
    };
    if !stored {
        return false;
    }
    match &app.view3d.pinned {
        Some(pin) => pin.scalars.value(id).is_some(),
        None => app.session.material_preview.scalar_values(&app.session).value(id).is_some(),
    }
}

pub(super) fn key(app: &MaterialCraftApp) -> (u64, u64) {
    let Some(pin) = &app.view3d.pinned else { return (app.session.document_id, app.session.material_key()) };
    let mut hash = DefaultHasher::new();
    pin.scalars.hash(&mut hash);
    for (channel, (key, _)) in &pin.images {
        (channel, key).hash(&mut hash);
    }
    (pin.document, hash.finish())
}

pub(super) fn height_key(app: &MaterialCraftApp) -> Option<u64> {
    match &app.view3d.pinned {
        Some(pin) => pin.images.get(&MaterialChannel::Height).map(|(key, _)| *key),
        None => app.session.material_channel_key(MaterialChannel::Height),
    }
}

pub(crate) fn is_pinned(app: &MaterialCraftApp) -> bool {
    app.view3d.pinned.is_some()
}

/// The active graph can share node IDs with another graph or package retained by the pinned view.
pub(crate) fn active_material_nodes(app: &MaterialCraftApp) -> BTreeSet<NodeId> {
    let session = &app.session;
    match &app.view3d.pinned {
        None => session.material_source_nodes(session.graph),
        Some(pin) if pin.document == session.document_id => {
            pin.sources.values().filter(|source| source.graph == session.graph).map(|source| source.node).collect()
        }
        Some(_) => BTreeSet::new(),
    }
}

pub(crate) fn toggle_pin(app: &mut MaterialCraftApp) -> bool {
    if app.view3d.pinned.take().is_some() {
        crate::cook::release_unused_previews(app);
        return false;
    }

    let session = &app.session;
    let document = session.document_id;
    let preview = session.material_preview.clone();
    let graphs = preview.graphs().into_iter().filter_map(|graph| GraphTab::new(GraphTarget { document, graph }, &session.pkg)).collect();
    let sources = preview.sources(&session.pkg);
    let mut pin = PinnedMaterial { document, graphs, preview, sources, images: BTreeMap::new(), scalars: MaterialScalars::default() };
    pin.update(session);
    app.view3d.pinned = Some(pin);
    true
}

pub(crate) fn refresh_pin(app: &mut MaterialCraftApp, command: &str) {
    let Some(mut pin) = app.view3d.pinned.take() else { return };

    // A replacement can reuse the channel bindings while supplying different pixels
    if command == "file.reload" && pin.document == app.session.document_id {
        return;
    }

    let Ok(package) = app.session.package(pin.document) else { return };
    let mut remap = BTreeMap::new();
    let had_graph = !pin.graphs.is_empty();
    pin.graphs.retain_mut(|tab| {
        let was = tab.target.graph;
        let Some(new) = tab.clone().follow(package) else { return false };
        remap.insert(was, new.target.graph);
        *tab = new;
        true
    });
    if had_graph && pin.graphs.is_empty() {
        return;
    }

    pin.preview.graph = pin.preview.graph.and_then(|index| remap.get(&index).copied());
    let rebase = |_: &MaterialChannel, source: &mut MaterialSource| {
        let Some(graph) = remap.get(&source.graph) else { return false };
        source.graph = *graph;
        true
    };
    pin.preview.channels.retain(rebase);
    pin.sources.retain(rebase);
    let live = pin.preview.sources(package);
    pin.images.retain(|channel, _| live.get(channel).is_some_and(|source| pin.sources.get(channel) == Some(source)));
    pin.sources = live;
    app.view3d.pinned = Some(pin);
}

pub(crate) fn cook_graphs(app: &MaterialCraftApp) -> std::collections::BTreeSet<usize> {
    let mut graphs = app.session.material_preview.graphs();
    if let Some(pin) = &app.view3d.pinned
        && pin.document == app.session.document_id
    {
        graphs.extend(pin.preview.graphs());
    }
    graphs
}

pub(crate) fn cook_previews(app: &MaterialCraftApp) -> Vec<MaterialPreview> {
    let mut previews = vec![app.session.material_preview.clone()];
    if let Some(pin) = &app.view3d.pinned
        && pin.document == app.session.document_id
    {
        previews.push(pin.preview.clone());
    }
    previews
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn reloading_the_pinned_graph_does_not_display_its_previous_material() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("replacement.mcraft");
        let mut replacement = materialcraft_engine::sample_session();
        replacement.graph_mut().unwrap().size = [5; 2];
        materialcraft_engine::commands::execute_request(&mut replacement, "file.saveAs", &json!({"path": path})).unwrap();

        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().size = [4; 2];
        app.session.path = Some(path.display().to_string());
        app.session.cook();

        assert!(toggle_pin(&mut app));
        assert!(!outputs(&app.view3d.pinned, &app.session).is_empty());

        app.run("file.reload", json!({})).unwrap();

        assert_eq!(app.session.graph().unwrap().size, [5; 2]);
        assert!(outputs(&app.view3d.pinned, &app.session).is_empty());
        assert!(!is_pinned(&app));
    }

    #[test]
    fn each_shader_handles_missing_zero_and_positive_graph_luminance() {
        use materialcraft_engine::{
            core::{UsageBinding, Value},
            geom::view::Shader,
        };
        use materialcraft_render::Look;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        let graph = app.session.graph_mut().unwrap();
        graph.size = [4; 2];
        let power = graph.add_node("input_value", [0.0; 2]);
        let scalar = graph.add_node("output", [0.0; 2]);
        graph.node_mut(scalar).unwrap().set_usage_bindings(vec![UsageBinding { name: "emissionLuminance".into(), components: None, color_space: None }]);
        app.session.view3d.follow_graph_model = false;
        app.session.cook();
        for &shader in Shader::ALL {
            app.session.view3d.shader = shader;
            assert_eq!(Look::of(&rendered_view(&app)).emission_map, shader != Shader::MeshInfo, "{shader:?}");
        }

        app.session.graph_mut().unwrap().connect(power, "output", scalar, "input").unwrap();
        for luminance in [0.0, 0.75] {
            app.session.graph_mut().unwrap().node_mut(power).unwrap().params.insert("default".into(), Value::Float(luminance));
            app.session.cook();
            for &shader in Shader::ALL {
                app.session.view3d.shader = shader;
                let look = Look::of(&rendered_view(&app));
                assert_eq!(look.emission_map, shader != Shader::MeshInfo && luminance > 0.0, "{shader:?}");
                assert_eq!(look.emission_luminance, if shader == Shader::MeshInfo { 0.0 } else { luminance }, "{shader:?}");
                assert_eq!(look.emission_luminance, Look::of(&crate::view3d::material_view(&app)).emission_luminance);
            }
        }
        app.run("view.3d", json!({"material":{"emissionLuminance":0.0}})).unwrap();
        assert!(!Look::of(&rendered_view(&app)).emission_map);
        app.run("view.3d", json!({"material":{"emissionLuminance":null}})).unwrap();
        assert!(Look::of(&rendered_view(&app)).emission_map);
    }

    #[test]
    fn pinned_layered_preview_and_shader_control_follow_the_same_graph() {
        let package = materialcraft_engine::samples::template_package("sheen", "Fabric", 4).unwrap();
        let mut app = MaterialCraftApp::headless(Session::with_library(package, Default::default()), crate::UiState::default());
        app.session.cook();
        let declared = graph_model(&app).unwrap();
        let preview = rendered_view(&app);
        assert!(materialcraft_render::Look::of(&preview).uses_layer(MaterialChannel::SheenOpacity));
        assert_ne!(declared, preview.shader);
        assert_eq!(crate::view3d::material_view(&app).shader, preview.shader);
        assert!(toggle_pin(&mut app));
        app.run("file.new", json!({"name":"Other","template":"standard","size":16})).unwrap();
        assert_eq!(rendered_view(&app).shader, preview.shader);
        assert_eq!(crate::view3d::material_view(&app).shader, preview.shader);
        app.run("view.3d", json!({"shader":declared.id()})).unwrap();
        assert_eq!(rendered_view(&app).shader, declared);
        assert_eq!(crate::view3d::material_view(&app).shader, declared);
        app.run("view.3d", json!({"followGraphModel":true})).unwrap();
        assert_eq!(rendered_view(&app).shader, preview.shader);
        assert!(!toggle_pin(&mut app));
        assert_eq!(rendered_view(&app).shader, declared);
    }

    #[test]
    fn a_pinned_emissive_map_keeps_its_graph_luminance_across_graph_switches() {
        let package = materialcraft_engine::samples::template_package("layered_full", "Surface", 4).unwrap();
        let mut app = MaterialCraftApp::headless(Session::with_library(package, Default::default()), crate::UiState::default());
        app.session.cook();
        assert!(toggle_pin(&mut app));
        assert!(outputs(&app.view3d.pinned, &app.session).iter().any(|(channel, _)| *channel == "emissive"));
        assert!(!materialcraft_render::Look::of(&rendered_view(&app)).emission_map);
        app.run("file.new", json!({"name":"Other","template":"empty"})).unwrap();
        app.session.cook();
        app.view3d.pinned.as_mut().unwrap().update(&app.session);
        assert!(!materialcraft_render::Look::of(&rendered_view(&app)).emission_map);
        assert!(!toggle_pin(&mut app));
        assert!(materialcraft_render::Look::of(&rendered_view(&app)).emission_map);
    }

    #[test]
    fn pinned_3d_material_keeps_its_cooked_channels_while_another_graph_is_open() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.session.graph_mut().unwrap().size = [4; 2];
        app.session.cook();

        assert!(toggle_pin(&mut app));
        let original = key(&app);
        let channels: Vec<_> = outputs(&app.view3d.pinned, &app.session).into_iter().map(|(kind, _)| kind).collect();
        assert!(!channels.is_empty());
        app.run("file.new", json!({"name":"Other","template":"empty"})).unwrap();
        app.session.cook();

        assert!(app.session.material_outputs().is_empty());
        assert_eq!(key(&app), original);
        assert_eq!(outputs(&app.view3d.pinned, &app.session).into_iter().map(|(kind, _)| kind).collect::<Vec<_>>(), channels);
        assert!(!toggle_pin(&mut app));
        assert!(outputs(&app.view3d.pinned, &app.session).is_empty());
    }
}
