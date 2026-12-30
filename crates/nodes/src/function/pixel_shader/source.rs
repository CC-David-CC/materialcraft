use craft_material_graph::graph::Node;
use materialcraft_core::Value;

pub(super) enum Source {
    Constant(Value),
    Pixel(Node),
}
