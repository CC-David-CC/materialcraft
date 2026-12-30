use super::Node;

/// The descendants of a node, numbered from 0 the way the serial loop numbers them: a split
/// node's two children side by side, then everything below the right child, then everything
/// below the left child. Inner nodes' `first` counts from the start of this list.
pub(super) enum BvhDescendants {
    /// Built by the serial loop.
    Nodes(Vec<Node>),
    /// Split in parallel: the left and right child, and what lies below each.
    Split { children: [Node; 2], right: Box<BvhDescendants>, left: Box<BvhDescendants>, len: usize },
}

impl BvhDescendants {
    pub(super) fn len(&self) -> usize {
        match self {
            BvhDescendants::Nodes(nodes) => nodes.len(),
            BvhDescendants::Split { len, .. } => *len,
        }
    }

    /// Copy into `out` (exactly [`BvhDescendants::len`] long), whose first entry is node `base`.
    pub(super) fn write(self, out: &mut [Node], base: u32) {
        let shifted = |n: Node| if n.is_leaf() { n } else { Node { first: n.first + base, ..n } };
        match self {
            BvhDescendants::Nodes(nodes) => {
                for (o, n) in out.iter_mut().zip(nodes) {
                    *o = shifted(n);
                }
            }
            BvhDescendants::Split { children, right, left, .. } => {
                let (pair, rest) = out.split_at_mut(2);
                for (o, n) in pair.iter_mut().zip(children) {
                    *o = shifted(n);
                }

                let right_len = right.len();
                let (right_out, left_out) = rest.split_at_mut(right_len);
                rayon::join(|| right.write(right_out, base + 2), || left.write(left_out, base + 2 + right_len as u32));
            }
        }
    }
}
