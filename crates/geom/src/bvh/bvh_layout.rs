//! A tree's nodes and triangle order, kept without bounds or triangles so the tree can be refitted
//! after the vertices move.

use glam::Vec3;
use rayon::prelude::*;

use super::{Bvh, Node, corners, edges_of, grow};
use crate::Mesh;

/// The nodes and triangle order of a [`Bvh`] without its bounds or triangles.
///
/// [`BvhLayout::refit`] gives a tree over the same triangles with moved vertices in time linear
/// in the triangles, without a new build. The splits stay those chosen for the mesh the tree was
/// built on, so the further the vertices move from there, the more the refitted boxes overlap
/// and the more boxes a ray opens. The hits do not depend on that.
#[derive(Clone, Debug)]
pub struct BvhLayout {
    /// Each node's `first` and `count`, as in the built tree
    links: Vec<(u32, u32)>,
    /// Original triangle index of each entry in the tree's triangle list
    order: Vec<u32>,
}

impl Bvh {
    /// This tree's layout; its bounds and triangles are released.
    pub fn into_layout(self) -> BvhLayout {
        BvhLayout { links: self.nodes.iter().map(|n| (n.first, n.count)).collect(), order: self.order }
    }
}

impl BvhLayout {
    /// The tree with this layout's nodes and triangle order over `mesh`, with every box fitted to
    /// `mesh`'s positions, or `None` when `mesh` has another triangle count. `mesh` must have the
    /// triangles the layout was built on, in the same order; only its positions may differ.
    pub fn refit(&self, mesh: &Mesh) -> Option<Bvh> {
        let triangles = mesh.indices.as_chunks::<3>().0;
        if triangles.len() != self.order.len() {
            return None;
        }

        // The same corners and edges as a build, so a triangle gives the same hit bit for bit
        let tris: Vec<[Vec3; 3]> = self.order.par_iter().map(|&t| corners(mesh, &triangles[t as usize])).collect();
        let edges = tris.par_iter().map(edges_of).collect();

        // Leaves fit their triangles; an inner node is fitted below
        let mut nodes: Vec<Node> = self
            .links
            .par_iter()
            .map(|&(first, count)| {
                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for t in tris.get(first as usize..first as usize + count as usize).unwrap_or_default() {
                    for p in t {
                        grow(&mut lo, &mut hi, *p);
                    }
                }
                Node { lo, hi, first, count }
            })
            .collect();

        // Children follow their parent, so refit in reverse index order
        // An empty tree has no children and keeps its empty box
        for i in (0..nodes.len()).rev() {
            let parent = nodes[i];
            if parent.is_leaf() {
                continue;
            }

            let children = (nodes.get(parent.first as usize), nodes.get(parent.first as usize + 1));
            if let (Some(&left), Some(&right)) = children {
                (nodes[i].lo, nodes[i].hi) = (left.lo.min(right.lo), left.hi.max(right.hi));
            }
        }

        Some(Bvh { nodes, tris, edges, order: self.order.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives;

    /// Refitting the unmoved mesh gives the built tree back, which also pins the child-after-parent
    /// numbering the refit relies on; another triangle count gets no tree
    #[test]
    fn refit_of_the_unmoved_mesh_is_the_built_tree() {
        let mesh = primitives::material_ball();
        let mut fewer = mesh.clone();
        fewer.indices.truncate(fewer.indices.len() - 3);
        let built = Bvh::new(&mesh);
        let layout = built.clone().into_layout();

        let refitted = layout.refit(&mesh).unwrap();

        assert!(built.nodes.iter().enumerate().all(|(i, n)| n.is_leaf() || n.first as usize > i));
        assert_eq!(refitted.nodes, built.nodes);
        assert_eq!((refitted.tris, refitted.edges, refitted.order), (built.tris, built.edges, built.order));
        assert!(layout.refit(&fewer).is_none());
    }
}
