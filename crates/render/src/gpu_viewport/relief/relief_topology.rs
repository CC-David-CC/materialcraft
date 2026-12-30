use std::sync::{Arc, PoisonError};

use materialcraft_geom::Bvh;

use super::super::geometry::{node_rows, triangle_rows, vertex_rows};
use super::{LEVEL_BYTES, buffer};
use crate::relief_mesh::ReliefMesh;

/// The parts of a relief mesh that do not depend on the height, on one device
pub(crate) struct ReliefTopology {
    device: wgpu::Device,
    /// The spot tables, each triangle's corners in mesh order and the inner nodes by level (see `Params` in relief.wgsl)
    pub(super) tables: wgpu::Buffer,
    /// The unraised vertices as the viewport reads them
    pub(super) base: wgpu::Buffer,
    /// The triangles in the tree's order as the viewport reads them
    pub(super) triangles: wgpu::Buffer,
    /// The tree's nodes as the viewport reads them, with the unraised boxes
    pub(super) nodes: wgpu::Buffer,
    /// Each level's range of inner nodes, deepest first, one per `level_stride` bytes
    pub(super) levels: wgpu::Buffer,
    pub(super) level_counts: Vec<u32>,
    pub(super) level_stride: u64,
    /// Vertices, spots, triangles and nodes
    pub(super) counts: [u32; 4],
    /// Where the spot tables start (`Params::spots` in relief.wgsl)
    pub(super) spots: [u32; 4],
    /// Where the face tables start (`Params::faces` in relief.wgsl)
    pub(super) faces: [u32; 4],
    /// The tree over the unraised mesh, whose layout the device refits
    pub(super) unraised: Arc<Bvh>,
}

impl ReliefTopology {
    /// The relief mesh's topology on `device`, kept for the next height edit
    pub(super) fn of(relief: &ReliefMesh, device: &wgpu::Device) -> Option<Arc<ReliefTopology>> {
        let mut kept = relief.on_device.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(topology) = kept.as_ref().filter(|topology| topology.device == *device) {
            return Some(topology.clone());
        }

        // Release another device's copy before uploading this one
        *kept = None;
        let topology = Arc::new(ReliefTopology::new(relief, device)?);
        *kept = Some(topology.clone());
        Some(topology)
    }

    fn new(relief: &ReliefMesh, device: &wgpu::Device) -> Option<ReliefTopology> {
        let mesh = &relief.mesh;
        let vertex_count = mesh.positions.len();
        let triangle_corners = mesh.indices.as_chunks::<3>().0;
        if triangle_corners.is_empty()
            || [mesh.normals.len(), mesh.tangents.len(), mesh.uvs.len()].iter().any(|&count| count != vertex_count)
            || triangle_corners.as_flattened().iter().any(|&index| index as usize >= vertex_count)
        {
            return None;
        }

        let unraised = relief.layout().refit(mesh).unwrap_or_else(|| Bvh::new(mesh));
        let nodes = node_rows(&unraised);
        let levels = inner_levels(&nodes);

        let mut tables = Vec::new();
        let spots = [
            append(&mut tables, relief.spot_of.iter().copied())?,
            append(&mut tables, relief.sampler_starts.iter().copied())?,
            append(&mut tables, relief.samplers.iter().copied())?,
            append(&mut tables, relief.directions.iter().flat_map(|d| [d.x.to_bits(), d.y.to_bits(), d.z.to_bits(), 0]))?,
        ];
        let faces = [
            append(&mut tables, relief.corner_starts.iter().copied())?,
            append(&mut tables, relief.corners.iter().copied())?,
            append(&mut tables, triangle_corners.as_flattened().iter().copied())?,
            append(&mut tables, levels.iter().flatten().copied())?,
        ];
        let counts = [vertex_count, relief.directions.len(), triangle_corners.len(), nodes.len()].map(u32::try_from);
        let counts = [counts[0].ok()?, counts[1].ok()?, counts[2].ok()?, counts[3].ok()?];

        // A single leaf still needs one empty level range for the uniform binding
        let limits = device.limits();
        let level_stride = u64::from(limits.min_uniform_buffer_offset_alignment).max(LEVEL_BYTES);
        let level_counts: Vec<u32> = levels.iter().map(|level| level.len() as u32).collect();
        let mut level_rows = vec![0u8; (level_stride * level_counts.len().max(1) as u64) as usize];
        let mut first = 0u32;
        for (index, &count) in level_counts.iter().enumerate() {
            let at = index * level_stride as usize;
            level_rows[at..at + 8].copy_from_slice(bytemuck::bytes_of(&[first, count]));
            first += count;
        }

        // Release each staging array before constructing vertex and triangle rows
        drop(levels);
        let nodes_buffer = buffer(device, "Relief unraised tree", bytemuck::cast_slice(&nodes), wgpu::BufferUsages::COPY_SRC)?;
        drop(nodes);

        let tables_buffer = buffer(device, "Relief tables", bytemuck::cast_slice(&tables), wgpu::BufferUsages::STORAGE)?;
        drop(tables);

        let base_buffer = buffer(device, "Relief unraised vertices", bytemuck::cast_slice(&vertex_rows(mesh)), wgpu::BufferUsages::STORAGE)?;
        let triangles_buffer =
            buffer(device, "Viewport triangles", bytemuck::cast_slice(&triangle_rows(mesh, unraised.triangle_order())?), wgpu::BufferUsages::STORAGE)?;
        let levels_buffer = buffer(device, "Relief tree levels", &level_rows, wgpu::BufferUsages::UNIFORM)?;

        let topology = ReliefTopology {
            device: device.clone(),
            tables: tables_buffer,
            base: base_buffer,
            triangles: triangles_buffer,
            nodes: nodes_buffer,
            levels: levels_buffer,
            level_counts,
            level_stride,
            counts,
            spots,
            faces,
            unraised: Arc::new(unraised),
        };

        #[cfg(test)]
        super::super::geometry::UPLOADED.with(|uploaded| {
            let buffers = [&topology.tables, &topology.base, &topology.triangles, &topology.nodes, &topology.levels];
            uploaded.set(uploaded.get() + buffers.into_iter().map(wgpu::Buffer::size).sum::<u64>());
        });
        Some(topology)
    }
}

/// Append `items` to `tables`; where they start
fn append(tables: &mut Vec<u32>, items: impl IntoIterator<Item = u32>) -> Option<u32> {
    let at = u32::try_from(tables.len()).ok()?;
    tables.extend(items);
    u32::try_from(tables.len()).ok().map(|_| at)
}

/// The inner nodes of depth-first `nodes` by depth, deepest first: an inner node's children lie
/// one level deeper, so fitting the levels in this order fits every child before its parent
pub(super) fn inner_levels(nodes: &[[[u32; 4]; 3]]) -> Vec<Vec<u32>> {
    let mut levels: Vec<Vec<u32>> = Vec::new();

    // Where each open inner node's subtree ends
    let mut ends: Vec<u32> = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        while ends.last() == Some(&(index as u32)) {
            ends.pop();
        }

        let [first, end, escape, _] = node[2];
        if first == end {
            if levels.len() <= ends.len() {
                levels.resize_with(ends.len() + 1, Vec::new);
            }
            levels[ends.len()].push(index as u32);
            ends.push(escape);
        }
    }

    levels.reverse();
    levels
}
