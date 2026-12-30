//! The graph toolbar's layered PSD export: node images of the open graph, computed at full size, as the layers of a
//! PSD file, optionally in folders.

use serde_json::Value as J;

use crate::commands::{CommandSpec, bad, has_graph};
use crate::{Result, Session, cmd};

const CMD: &str = "file.exportPsd";

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "file.exportPsd",
        "Export layered PSD",
        [],
        None,
        "{path, layers: [{node, port?, name?} | {group, layers}]} writes the open graph's node images, computed at full size (the listed nodes and what they read only), as the layers of an 8-bit RGB PSD file, the first layer on top; a group is a folder of layers; a layer's name defaults to its node's",
        has_graph,
        export_psd
    )]
}

#[cfg(not(target_arch = "wasm32"))]
fn export_psd(session: &mut Session, parameters: &J) -> Result<J> {
    let path = crate::commands::strp(parameters, "path").ok_or_else(|| bad(CMD, "`path` is required"))?;
    let (bytes, count) = encode_session_layers(session, parameters)?;
    materialcraft_formats::write_atomic(std::path::Path::new(path), &bytes)?;

    session.log(format!("Exported a layered PSD with {count} layer(s) to {path}"));
    Ok(serde_json::json!({"path": path, "layers": count}))
}

/// Cook and encode the requested layers. The caller chooses where it is allowed to write them.
#[cfg(not(target_arch = "wasm32"))]
pub fn encode_session_layers(session: &Session, parameters: &J) -> Result<(Vec<u8>, usize)> {
    let layers = parameters.get("layers").and_then(J::as_array).ok_or_else(|| bad(CMD, "`layers` is required"))?;
    let graph = session.graph()?;

    // Cook only the requested nodes and their dependencies at full resolution
    let decoder = session.resource_decoder();
    let mut options = session.evaluation_options(&decoder);
    options.only = Some(nodes(layers));
    let cooked = materialcraft_eval::cook(&session.pkg, session.graph, &options, &session.cache);

    // A consumer can succeed with a failed dependency's placeholder image
    if let Some((id, error)) = cooked.nodes.iter().find_map(|(id, result)| result.error.as_deref().map(|error| (id, error))) {
        return Err(bad(CMD, format!("node {} failed: {error}", id.0)));
    }

    let items = items(graph, &cooked, layers)?;

    Ok((materialcraft_formats::encode_layered_psd(&items)?, layer_count(&items)))
}

#[cfg(target_arch = "wasm32")]
fn export_psd(_: &mut Session, _: &J) -> Result<J> {
    Err(bad(CMD, "the browser cannot write the file to a path"))
}

/// The PSD items `layers` ask for, with the node images of `cooked`.
#[cfg(not(target_arch = "wasm32"))]
fn items<'a>(graph: &materialcraft_core::Graph, cooked: &'a materialcraft_eval::Cooked, layers: &[J]) -> Result<Vec<materialcraft_formats::PsdItem<'a>>> {
    use materialcraft_core::NodeId;
    use materialcraft_formats::PsdItem;

    layers
        .iter()
        .map(|layer| {
            if let Some(group) = layer.get("group").and_then(J::as_str) {
                let inner = layer.get("layers").and_then(J::as_array).ok_or_else(|| bad(CMD, "a group needs a list of layers"))?;
                return Ok(PsdItem::Group { name: group.to_string(), items: items(graph, cooked, inner)? });
            }

            let id = layer.get("node").and_then(J::as_u64).ok_or_else(|| bad(CMD, "a layer needs a `node` or a `group`"))?;
            let port = match layer.get("port") {
                None => 0,
                Some(value) => value.as_u64().and_then(|port| usize::try_from(port).ok()).ok_or_else(|| bad(CMD, "invalid layer port"))?,
            };

            let node = graph.node(NodeId(id)).map_err(|_| bad(CMD, format!("no node {id}")))?;
            let image = cooked.image(NodeId(id), port).ok_or_else(|| bad(CMD, format!("node {id} has no image at output {port}")))?;
            let name = crate::commands::strp(layer, "name").map_or_else(|| crate::graph_search_commands::node_name(node), str::to_string);
            Ok(PsdItem::Layer { name, image })
        })
        .collect()
}

/// The nodes `layers` name, folders' layers included.
#[cfg(not(target_arch = "wasm32"))]
fn nodes(layers: &[J]) -> Vec<materialcraft_core::NodeId> {
    layers
        .iter()
        .flat_map(|layer| match layer.get("layers").and_then(J::as_array) {
            Some(inner) => nodes(inner),
            None => layer.get("node").and_then(J::as_u64).map(materialcraft_core::NodeId).into_iter().collect(),
        })
        .collect()
}

/// How many layers `items` hold, folders not counted.
#[cfg(not(target_arch = "wasm32"))]
fn layer_count(items: &[materialcraft_formats::PsdItem<'_>]) -> usize {
    items
        .iter()
        .map(|item| match item {
            materialcraft_formats::PsdItem::Layer { .. } => 1,
            materialcraft_formats::PsdItem::Group { items, .. } => layer_count(items),
        })
        .sum()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use crate::{execute, new_session};
    use serde_json::json;

    #[test]
    fn an_invalid_layer_port_does_not_replace_the_previous_file() {
        let mut session = new_session();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("layers.psd");
        std::fs::write(&path, b"previous").unwrap();
        execute(&mut session, "graph.size", &json!({"width": 16})).unwrap();
        let id = session.graph_mut().unwrap().add_node("uniform", [0.0; 2]);

        let result = execute(&mut session, "file.exportPsd", &json!({"path": path, "layers": [{"node": id.0, "port": -1}]}));

        assert!(result.is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"previous");
    }

    #[test]
    fn a_failed_node_in_a_folder_cannot_replace_an_existing_psd() {
        let mut session = new_session();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("layers.psd");
        std::fs::write(&path, b"previous").unwrap();
        execute(&mut session, "graph.size", &json!({"width": 16})).unwrap();
        let graph = session.graph_mut().unwrap();
        let good = graph.add_node("uniform", [0.0; 2]);
        let broken = graph.add_node("missing_definition", [0.0; 2]);
        let layers = json!([{"node":good.0},{"group":"Folder","layers":[{"node":broken.0}]}]);

        let error = execute(&mut session, "file.exportPsd", &json!({"path":path,"layers":layers})).unwrap_err();

        assert!(error.to_string().contains(&format!("node {} failed", broken.0)), "{error}");
        assert_eq!(std::fs::read(path).unwrap(), b"previous");
    }

    #[test]
    fn a_failed_dependency_cannot_replace_an_existing_psd() {
        let mut session = new_session();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("layers.psd");
        execute(&mut session, "graph.size", &json!({"width": 16})).unwrap();
        let graph = session.graph_mut().unwrap();
        let good = graph.add_node("uniform", [0.0; 2]);
        let broken = graph.add_node("bitmap", [0.0; 2]);
        graph.node_mut(broken).unwrap().params.insert("resource".into(), materialcraft_core::Value::Text("missing".into()));
        let blur = graph.add_node("blur", [0.0; 2]);
        graph.connect(broken, "output", blur, "input").unwrap();

        execute(&mut session, "file.exportPsd", &json!({"path": path, "layers": [{"node": good}]})).unwrap();
        let previous = std::fs::read(&path).unwrap();
        assert!(previous.starts_with(b"8BPS"));

        let error = execute(&mut session, "file.exportPsd", &json!({"path": path, "layers": [{"node": blur}]})).unwrap_err();

        assert!(error.to_string().contains(&format!("node {} failed", broken.0)), "{error}");
        assert_eq!(std::fs::read(path).unwrap(), previous);
    }
}
