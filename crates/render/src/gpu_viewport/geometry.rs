use std::sync::{Arc, Weak};

use wgpu::util::DeviceExt;

use crate::Scene;

pub(super) struct Geometry {
    scene: Weak<Scene>,
    pub nodes: wgpu::Buffer,
    pub vertices: wgpu::Buffer,
    pub triangles: wgpu::Buffer,
    pub node_count: u32,
}

/// The vertex's RGB color as red + 256 green + 65536 blue in 8 bits each, a whole number a float holds exactly; white
/// when the mesh has no colors
fn vertex_color(mesh: &materialcraft_geom::Mesh, index: usize) -> f32 {
    let Some(color) = mesh.colors.get(index).filter(|_| mesh.colors.len() == mesh.positions.len()) else { return 16_777_215.0 };
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    (byte(color.x) | (byte(color.y) << 8) | (byte(color.z) << 16)) as f32
}

/// Bits of a triangle's fourth word that hold its index; must match PRIMITIVE_BITS in rays.wgsl
const PRIMITIVE_BITS: u32 = 22;
const PRIMITIVE_MASK: u32 = (1 << PRIMITIVE_BITS) - 1;
/// The last material group the remaining bits can name; later groups share it
const MAX_GROUP: usize = (1 << (32 - PRIMITIVE_BITS)) - 1;

impl Geometry {
    pub fn matches(&self, scene: &Arc<Scene>) -> bool {
        self.scene.ptr_eq(&Arc::downgrade(scene))
    }

    pub fn new(device: &wgpu::Device, scene: &Arc<Scene>) -> Option<Self> {
        // A relief raised on the device is drawn from its own buffers, without an upload
        if let Some(raised) = &scene.on_device {
            return (raised.device == *device).then(|| Self {
                scene: Arc::downgrade(scene),
                nodes: raised.nodes.clone(),
                vertices: raised.vertices.clone(),
                triangles: raised.triangles.clone(),
                node_count: raised.node_count,
            });
        }

        let mesh = &scene.mesh;
        let order = scene.bvh.triangle_order();
        if order.is_empty() || [mesh.normals.len(), mesh.tangents.len(), mesh.uvs.len()].iter().any(|&count| count != mesh.positions.len()) {
            return None;
        }

        let storage = |label, contents: &[u8]| {
            if contents.len() as u64 > crate::compute::ordinary_limit(&device.limits()) {
                return None;
            }

            #[cfg(test)]
            UPLOADED.with(|uploaded| uploaded.set(uploaded.get() + contents.len() as u64));
            Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage: wgpu::BufferUsages::STORAGE }))
        };

        // Each upload owns its bytes before the next staging array is built
        let nodes = node_rows(&scene.bvh);
        let node_count = u32::try_from(nodes.len()).ok()?;
        let node_buffer = storage("Viewport BVH", bytemuck::cast_slice(&nodes))?;
        drop(nodes);

        let vertices = vertex_rows(mesh);
        let vertex_buffer = storage("Viewport vertices", bytemuck::cast_slice(&vertices))?;
        drop(vertices);

        let triangles = triangle_rows(mesh, order)?;
        Some(Self {
            scene: Arc::downgrade(scene),
            nodes: node_buffer,
            vertices: vertex_buffer,
            triangles: storage("Viewport triangles", bytemuck::cast_slice(&triangles))?,
            node_count,
        })
    }
}

#[cfg(test)]
thread_local! {
    /// Bytes of geometry and relief topology uploaded on this thread
    pub(super) static UPLOADED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The tree's nodes as the shader reads them: in depth-first order, each its box, its leaf range
/// (or an empty one), the index after its subtree, and on the root whether the nearer-first walk fits
pub(super) fn node_rows(bvh: &materialcraft_geom::Bvh) -> Vec<[[u32; 4]; 3]> {
    let mut nodes: Vec<[[u32; 4]; 3]> = bvh
        .depth_first_nodes()
        .into_iter()
        .map(|(lo, hi, range, escape)| {
            let row = |v: materialcraft_geom::glam::Vec3| v.extend(0.0).to_array().map(f32::to_bits);
            [row(lo), row(hi), [range.start, range.end, escape, 0]]
        })
        .collect();
    mark_nearer_first(&mut nodes);
    nodes
}

/// Each vertex as the shader reads it: position, normal, tangent, and UV with the packed color
pub(super) fn vertex_rows(mesh: &materialcraft_geom::Mesh) -> Vec<[[f32; 4]; 4]> {
    mesh.positions
        .iter()
        .enumerate()
        .map(|(index, position)| {
            [
                position.extend(0.0).to_array(),
                mesh.normals[index].extend(0.0).to_array(),
                mesh.tangents[index].to_array(),
                [mesh.uvs[index].x, mesh.uvs[index].y, vertex_color(mesh, index), 0.0],
            ]
        })
        .collect()
}

/// The triangles in the tree's `order`: their corners, and their original index with their material group
pub(super) fn triangle_rows(mesh: &materialcraft_geom::Mesh, order: &[u32]) -> Option<Vec<[u32; 4]>> {
    let groups = material_groups(mesh);

    // Primitive colors use the original triangle index in the low bits
    order
        .iter()
        .map(|&index| {
            let [a, b, c] = mesh.tri(index as usize)?;
            let group = groups.get(index as usize).copied()?;
            Some([u32::try_from(a).ok()?, u32::try_from(b).ok()?, u32::try_from(c).ok()?, (index & PRIMITIVE_MASK) | (group << PRIMITIVE_BITS)])
        })
        .collect()
}

fn material_groups(mesh: &materialcraft_geom::Mesh) -> Vec<u32> {
    let mut groups = vec![MAX_GROUP as u32; mesh.triangle_count()];

    // Reverse order gives overlapping ranges the first-match behavior of Mesh::material_of
    for part in mesh.submeshes.iter().rev() {
        let first = part.start.div_ceil(3) as usize;
        let end = part.start.saturating_add(part.count).div_ceil(3) as usize;
        if let Some(triangles) = groups.get_mut(first..end.min(mesh.triangle_count())) {
            triangles.fill(part.material.min(MAX_GROUP) as u32);
        }
    }

    groups
}

/// The shader walks the tree nearer child first when its held boxes cover the deepest path: the
/// root's last word says so
fn mark_nearer_first(nodes: &mut [[[u32; 4]; 3]]) {
    let fits = fits_held_boxes(nodes);
    if let Some(root) = nodes.first_mut() {
        root[2][3] = u32::from(fits);
    }
}

/// Boxes the shader's nearer-first walk can hold back (`HELD` in `rays.wgsl`)
const HELD: usize = 48;

/// Check whether the shader can hold a sibling for every inner box on a root-to-leaf path.
fn fits_held_boxes(nodes: &[[[u32; 4]; 3]]) -> bool {
    let mut subtree_ends = [0_u32; HELD];
    let mut depth = 0;
    for (index, node) in nodes.iter().enumerate() {
        while depth > 0 && subtree_ends[depth - 1] == index as u32 {
            depth -= 1;
        }

        let [first, end, escape, _] = node[2];
        if first == end {
            if depth == HELD {
                return false;
            }

            subtree_ends[depth] = escape;
            depth += 1;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use materialcraft_geom::{SubMesh, primitives};

    use super::*;

    #[test]
    fn gpu_groups_match_the_mesh_for_gaps_and_unaligned_overlaps() {
        let mut mesh = primitives::cube(1.0);
        mesh.materials = vec!["Metal".into(), "Paint".into()];
        mesh.submeshes =
            vec![SubMesh { name: "Offset".into(), material: 0, start: 1, count: 6 }, SubMesh { name: "Overlap".into(), material: 1, start: 6, count: 6 }];
        mesh.validate().unwrap();

        let groups = super::material_groups(&mesh);
        let expected: Vec<_> = (0..mesh.triangle_count()).map(|triangle| mesh.material_of(triangle)).collect();
        let actual: Vec<_> = groups.into_iter().map(|group| (group < crate::mesh_materials::MATERIAL_GROUPS as u32).then_some(group as usize)).collect();

        assert_eq!(actual, expected);
    }

    /// Depth-first nodes of a tree whose left side has `inner` boxes one below the other, each
    /// with a one-triangle box on its right
    fn chain(inner: usize) -> Vec<[[u32; 4]; 3]> {
        fn push(nodes: &mut Vec<[[u32; 4]; 3]>, inner: usize) {
            let at = nodes.len();
            nodes.push([[0; 4], [0; 4], [0, u32::from(inner == 0), 0, 0]]);
            if inner > 0 {
                push(nodes, inner - 1);
                push(nodes, 0);
            }
            nodes[at][2][2] = nodes.len() as u32;
        }

        let mut nodes = Vec::new();
        push(&mut nodes, inner);
        nodes
    }

    #[test]
    fn only_a_tree_the_held_boxes_cover_takes_the_nearer_first_walk() {
        for (inner, nearer_first) in [(HELD, 1), (HELD + 1, 0)] {
            let mut nodes = chain(inner);
            mark_nearer_first(&mut nodes);
            assert_eq!(nodes[0][2][3], nearer_first, "{inner} inner boxes deep");
        }
    }
}
