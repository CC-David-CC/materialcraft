pub(crate) mod actions;
pub(crate) mod add_node_menu;
// The Function and FX-Map hosts build and apply their annotations through it too.
pub(crate) mod annotations;
pub(crate) mod canvas;
mod canvas_events;
mod canvas_topology;
mod context_menu;
mod find;
#[cfg(test)]
mod frames;
#[cfg(test)]
mod function_search_tests;
mod graph_destination;
pub(crate) mod graph_filter;
mod graph_filter_query;
pub(crate) mod graph_header;
mod graph_header_navigation;
mod graph_header_segment;
pub(crate) mod graph_parent;
mod graph_view;
pub(crate) mod graph_view_before_edit;
mod graph_view_tab;
mod instance_context_menu;
#[cfg(test)]
mod interaction_tests;
mod library_drag;
mod material_colors;
mod node_badge;
pub(crate) mod node_colors;
pub(crate) mod node_fade;
mod node_kind;
mod node_palette;
pub(crate) mod node_search;
pub(crate) mod node_selection;
mod node_type;
pub(crate) use node_badge::NodeBadge;
pub(crate) use node_palette::NodePalette;
pub(crate) use node_type::NodeType;
pub(crate) mod port_hit;
pub(crate) mod subgraph_navigation;
pub(crate) mod tabs;

pub use canvas::show;
pub(crate) use canvas_topology::visible_node_outputs;
pub use graph_view::{GraphView, wire_id};
pub use library_drag::LibraryDrag;
pub use navigation::{add_entry_in_view, add_node_near_selection};
use node_search::NodeSearch;
// The card metrics are `pub(crate)`, and every reader is in this crate.
pub(crate) use node_kind::{CardFace, DOT_PORT_OFFSET, NODE_W, node_header, paint_dot, port_radius, port_y, title_size};
pub(crate) use node_style::image_label;
pub use node_style::{node_label, shows_preview};
pub use port_hit::PortHit;
/// The shared widget numbers cards by row. Navigation can resolve its key without searching every card.
pub(crate) struct CanvasNodes(pub usize);

impl craft_behavior::DisplayOrder<craft_ui::graph::NodeId> for CanvasNodes {
    fn len(&self) -> usize {
        self.0
    }
    fn key(&self, at: usize) -> craft_ui::graph::NodeId {
        craft_ui::graph::NodeId::new(at as u32)
    }
    fn index_of(&self, key: &craft_ui::graph::NodeId) -> Option<usize> {
        let at = key.0 as usize;
        (at < self.0).then_some(at)
    }
}

impl craft_behavior::ItemSource<craft_ui::graph::NodeId> for CanvasNodes {}

pub type WireRef = (materialcraft_engine::core::NodeId, String);

#[cfg(test)]
mod canvas_tests;
mod navigation;
#[cfg(test)]
mod node_look_tests;
mod node_style;
mod psd_entry;
mod psd_export_action;
pub(crate) mod psd_exporter;
mod psd_layer;
mod quick_group;
mod quick_group_landing;
mod quick_group_target;
mod quick_layout;
mod quick_node_tile;
pub(crate) use quick_layout::QuickLayout;
mod quick_strip;
mod quick_strip_plan;
mod quick_strip_widths;
pub(crate) mod saved_graph_view;
pub(crate) mod search;
pub(crate) mod selection_commands;
pub(crate) mod toolbar;
pub(crate) mod value_text;
pub(crate) mod view_export;
pub(crate) mod view_tabs;
pub(crate) mod wire_actions;

#[cfg(test)]
mod review_tests;

pub(crate) mod edit_menu;
pub(crate) mod editor_actions;
pub(crate) mod editor_target;

/// What the graph editors show, as the key of each editor canvas's `focus_on_show`: the document, its open graph and
/// the canvas that owns the selection. An opened or newly active graph takes the keyboard, as in production.
pub(crate) fn shown_key(app: &mut crate::MaterialCraftApp, ctx: &egui::Context) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    if app.ui.prefs.tab_opens_node_search
        && pointer_over_canvas(app, ctx)
        && ctx.memory(|memory| memory.focused().is_none())
        && !ctx.input(|input| input.pointer.any_down())
        && !crate::shell::modality::Modality::capture(app, ctx).is_blocked()
    {
        app.graph.hover_focus = app.graph.hover_focus.wrapping_add(1);
    }

    let mut hasher = std::hash::DefaultHasher::new();
    (app.view_tabs.active_id(), app.session.document_id, app.session.graph, &app.graph.annotation_target, app.graph.hover_focus).hash(&mut hasher);
    hasher.finish()
}

/// Whether the pointer rests over the open graph editor's canvas (its rect of the last pass): Tab opens the node
/// search only there, and elsewhere moves the focus on, as main's canvas did.
pub(crate) fn pointer_over_canvas(app: &crate::MaterialCraftApp, ctx: &egui::Context) -> bool {
    ctx.input(|input| input.pointer.hover_pos()).is_some_and(|pointer| app.graph.view.contains(pointer))
}

pub use navigation::import_bitmap_bytes;
#[cfg(not(target_arch = "wasm32"))]
pub use navigation::{import_bitmap_file, import_vector_file};
