use crate::MaterialCraftApp;
use materialcraft_engine::{core::NodeId, eval::NodeResult};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum PictureSource {
    Exact,
    Draft,
    Held,
    Accepted,
}

pub(super) fn picture(app: &MaterialCraftApp, node: NodeId, port: usize) -> Option<(&NodeResult, PictureSource)> {
    let progress = crate::cook::progress(app);
    let exact = progress.and_then(|p| p.pictures.get(&node));
    let screen = progress.and_then(|p| p.screen.as_ref()).filter(|(id, result)| {
        if *id != node {
            return false;
        }

        // A manual zoom also gains from a new draft when the previous render had fewer texels
        let extent = |result: &NodeResult| result.outputs.get(port)?.image_info().map(|(size, _)| size);
        app.ui.image_camera.fit
            || extent(result)
                .zip(app.session.cooked.nodes.get(&node).and_then(extent))
                .is_some_and(|(draft, old)| draft[0] >= old[0] && draft[1] >= old[1] && draft != old)
    });

    exact
        .map(|result| (result, PictureSource::Exact))
        .or_else(|| screen.map(|(_, result)| (result, PictureSource::Draft)))
        .or_else(|| crate::cook::held_picture(app, node).map(|result| (result, PictureSource::Held)))
        .or_else(|| app.session.cooked.nodes.get(&node).map(|result| (result, PictureSource::Accepted)))
}

pub(crate) fn displayed_node(app: &MaterialCraftApp, node: NodeId) -> Option<&NodeResult> {
    if let Some((target, port)) = super::active_target(app)
        && target == node
    {
        return picture(app, node, port).map(|(result, _)| result);
    }

    crate::cook::display_node(app, node)
}
