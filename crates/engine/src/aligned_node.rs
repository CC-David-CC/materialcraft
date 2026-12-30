//! A selected node as the alignment commands move it.

/// The width and minimum height of a node card in graph units.
pub const NODE_CARD_SIDE: f32 = 100.0;

/// Each side shares the same vertical centre. Give the busier side room for every
/// socket and label, with one pitch of space at both the top and the bottom.
pub fn node_card_height(inputs: usize, outputs: usize) -> f32 {
    // Four sockets fit on a square card with a gap between their rims
    const PORT_PITCH: f32 = NODE_CARD_SIDE / 5.0;
    NODE_CARD_SIDE.max((inputs.max(outputs) as f32 + 1.0) * PORT_PITCH)
}

/// The height of the caption under a card.
pub const NODE_CAPTION_HEIGHT: f32 = 14.0;
/// The diameter of a dot node, which lies centred on its position.
pub const DOT_NODE_DIAMETER: f32 = 16.0;
/// The least room Stack leaves between two nodes.
const STACK_GAP: f32 = 8.0;

/// A node to align: its position, and whether it is a dot.
pub(crate) struct AlignedNode<'a> {
    pub id: u64,
    pub position: &'a mut [f32; 2],
    pub dot: bool,
    pub height: f32,
}

impl AlignedNode<'_> {
    /// Where the node starts and ends along `axis`, from its position; a card's end takes in its caption.
    fn span(&self, axis: usize) -> (f32, f32) {
        if self.dot {
            return (-DOT_NODE_DIAMETER * 0.5, DOT_NODE_DIAMETER * 0.5);
        }

        (0.0, if axis == 1 { self.height + NODE_CAPTION_HEIGHT } else { NODE_CARD_SIDE })
    }
}

/// Moves the nodes that overlap along `axis` apart, in their order there: each behind the one before it, a whole number
/// of `grid` steps on. Nodes that do not overlap stay.
pub(crate) fn stack(nodes: &mut [AlignedNode<'_>], axis: usize, grid: u32) {
    nodes.sort_by(|a, b| a.position[axis].total_cmp(&b.position[axis]));
    let step = grid.max(1) as f32;
    let mut before: Option<(f32, f32)> = None;
    for node in nodes {
        let (start, end) = node.span(axis);
        if let Some((position, reach)) = before
            && node.position[axis] + start < position + reach
        {
            node.position[axis] = position + ((reach + STACK_GAP - start) / step).ceil() * step;
        }
        before = Some((node.position[axis], end));
    }
}
