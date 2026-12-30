//! The 3D view's relief raised on the device. The subdivided mesh, its spots and its tree's
//! layout go to the device once per relief mesh ([`ReliefTopology`]). A height edit then reduces the
//! resident height, raises and shades the vertices and refits the tree there, and only the
//! raised bounds come back. The viewport draws the result without an upload; the host gets the
//! raised mesh only when it asks ([`DeviceRelief::host`]).

use std::sync::{Arc, OnceLock};

use materialcraft_geom::Bvh;
use materialcraft_geom::glam::Vec3;
use materialcraft_nodes::atomic::MaterialImage;
use wgpu::util::DeviceExt;

use crate::Displacement;
use crate::compute::material_device::{read_submitted, reduced_gray_on_device};
use crate::relief_mesh::ReliefMesh;

mod device_relief;
mod relief_pipelines;
mod relief_recipe;
mod relief_topology;

pub(crate) use device_relief::DeviceRelief;
pub(crate) use relief_pipelines::ReliefPipelines;
pub(crate) use relief_recipe::ReliefRecipe;
pub(crate) use relief_topology::ReliefTopology;
#[cfg(test)]
use relief_topology::inner_levels;

/// Must match WORKGROUP in relief.wgsl
const WORKGROUP: u32 = 64;
/// Bindings 2 to 9 of relief.wgsl
const STORAGE_BINDINGS: u32 = 8;
/// Bytes of one level's range in the level buffer (`level` in relief.wgsl)
const LEVEL_BYTES: u64 = 16;
/// The raised bounds: three lowest and three highest order keys, padded to the copy alignment
const BOUNDS_BYTES: u64 = 32;
const SIGN: u32 = 0x8000_0000;

#[cfg(test)]
thread_local! {
    /// Bytes read back from the device by reliefs raised on this thread
    pub(super) static READ_BACK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A buffer holding `contents`, or `None` when the device cannot bind one that large
fn buffer(device: &wgpu::Device, label: &'static str, contents: &[u8], usage: wgpu::BufferUsages) -> Option<wgpu::Buffer> {
    (!contents.is_empty() && contents.len() as u64 <= crate::compute::ordinary_limit(&device.limits()))
        .then(|| device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents, usage }))
}

/// An empty buffer of `size` bytes, or `None` when the device cannot bind one that large
fn empty(device: &wgpu::Device, label: &'static str, size: u64, usage: wgpu::BufferUsages) -> Option<wgpu::Buffer> {
    (size > 0 && size <= crate::compute::ordinary_limit(&device.limits()))
        .then(|| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false }))
}

/// Workgroups for `items` invocations: one row, or rows of the most one row can hold
fn workgroups(items: u32, limit: u32) -> Option<[u32; 2]> {
    let groups = items.div_ceil(WORKGROUP);
    let across = groups.min(limit).max(1);
    let rows = groups.div_ceil(across);
    (rows <= limit).then_some([across, rows])
}

/// `relief`'s mesh raised by `height` as [`ReliefMesh::raise`] raises it, with its tree refitted
/// as [`ReliefMesh::tree`] refits it, all on the height's device. Returns the raised relief, its
/// bounds and the unraised tree; `None` where the device cannot (the height is not resident, its
/// reduction would differ from the host's, the device lacks the bindings or the mesh is too large)
pub(crate) fn raise(
    relief: &ReliefMesh,
    height: &MaterialImage,
    displacement: &Displacement,
    recipe: ReliefRecipe,
) -> Option<(DeviceRelief, (Vec3, Vec3), Arc<Bvh>)> {
    let reduced = reduced_gray_on_device(height, crate::RELIEF_HEIGHT_SIDE)?;
    let device = reduced.device;
    let limits = device.limits();
    if limits.max_storage_buffers_per_shader_stage < STORAGE_BINDINGS || limits.max_dynamic_uniform_buffers_per_pipeline_layout < 1 {
        return None;
    }

    let topology = ReliefTopology::of(relief, &device)?;
    let [vertex_count, spot_count, triangle_count, node_count] = topology.counts;
    let dimension = limits.max_compute_workgroups_per_dimension;
    if topology.counts.iter().chain(&topology.level_counts).any(|&items| workgroups(items, dimension).is_none()) || !reduced.health.is_ok() {
        return None;
    }

    // The same sanitized inputs as ReliefMesh::raise
    let level = if displacement.level.is_finite() { displacement.level.clamp(0.0, 1.0) } else { 0.0 };
    let depth = if displacement.depth.is_finite() { displacement.depth } else { 0.0 };
    let repeats = displacement.repeats.map(|repeats| if repeats.is_finite() { repeats.max(0.01) } else { 1.0 });
    let shade = displacement.shade_relief;

    // Spot offsets, then with the raised surface's normals the face normals and the spot normals
    let faces_at = spot_count.checked_add(triangle_count)?;
    let scratch_rows = if shade { faces_at.checked_add(spot_count)? } else { spot_count };
    let params: [[u32; 4]; 6] = [
        topology.counts,
        topology.spots,
        topology.faces,
        [0, spot_count, faces_at, 0],
        [reduced.size[0], reduced.size[1], 0, 0],
        [depth, level, repeats[0], repeats[1]].map(f32::to_bits),
    ];

    let usage = wgpu::BufferUsages::STORAGE;
    let params = buffer(&device, "Relief parameters", bytemuck::cast_slice(&params), wgpu::BufferUsages::UNIFORM)?;
    let scratch = empty(&device, "Relief scratch", u64::from(scratch_rows) * size_of::<[f32; 4]>() as u64, usage)?;
    let vertices = empty(&device, "Raised relief vertices", u64::from(vertex_count) * size_of::<[[f32; 4]; 4]>() as u64, usage | wgpu::BufferUsages::COPY_SRC)?;
    let nodes = empty(&device, "Raised relief tree", topology.nodes.size(), usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC)?;
    let bounds = empty(&device, "Raised relief bounds", BOUNDS_BYTES, usage | wgpu::BufferUsages::COPY_SRC)?;
    let bounds_read = empty(&device, "Raised relief bounds readback", BOUNDS_BYTES, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST)?;

    let level_range = wgpu::BufferBinding { buffer: &topology.levels, offset: 0, size: wgpu::BufferSize::new(LEVEL_BYTES) };
    let resources = [
        params.as_entire_binding(),
        wgpu::BindingResource::Buffer(level_range),
        topology.tables.as_entire_binding(),
        topology.base.as_entire_binding(),
        reduced.texels.as_entire_binding(),
        topology.triangles.as_entire_binding(),
        scratch.as_entire_binding(),
        vertices.as_entire_binding(),
        nodes.as_entire_binding(),
        bounds.as_entire_binding(),
    ];
    let entries: Vec<_> = resources.into_iter().enumerate().map(|(binding, resource)| wgpu::BindGroupEntry { binding: binding as u32, resource }).collect();
    let pipelines = reduced.pipelines.get_or_init(|| ReliefPipelines::new(&device));
    let binding = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("3D view relief"), layout: &pipelines.layout, entries: &entries });

    let mut encoder = reduced.encoder;
    encoder.copy_buffer_to_buffer(&topology.nodes, 0, &nodes, 0, topology.nodes.size());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        let mut dispatch = |pipeline: &wgpu::ComputePipeline, items: u32, range: usize| {
            let Some([across, rows]) = workgroups(items, dimension).filter(|_| items > 0) else { return };
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &binding, &[(range as u64 * topology.level_stride) as u32]);
            pass.dispatch_workgroups(across, rows, 1);
        };

        // Each dispatch reads what the one before it wrote
        dispatch(&pipelines.spot_offsets, spot_count, 0);
        dispatch(&pipelines.raise_vertices, vertex_count, 0);
        if shade {
            dispatch(&pipelines.face_normals, triangle_count, 0);
            dispatch(&pipelines.spot_normals, spot_count, 0);
            dispatch(&pipelines.vertex_normals, vertex_count, 0);
        }
        dispatch(&pipelines.fit_leaves, node_count, 0);
        for (range, &count) in topology.level_counts.iter().enumerate() {
            dispatch(&pipelines.fit_inner, count, range);
        }
    }
    encoder.copy_buffer_to_buffer(&bounds, 0, &bounds_read, 0, BOUNDS_BYTES);
    let submission = reduced.queue.submit([encoder.finish()]);

    #[cfg(test)]
    READ_BACK.with(|read| read.set(read.get() + BOUNDS_BYTES));
    let keys: [u32; 6] = read_submitted(
        &device,
        &reduced.health,
        submission,
        &bounds_read,
        || false,
        |bytes| bytemuck::try_cast_slice::<_, u32>(bytes).ok()?.get(..6)?.try_into().ok(),
    )?;

    // The lowest corner was kept as the keys' complements
    let value = |key: u32| f32::from_bits(if key & SIGN != 0 { key & !SIGN } else { !key });
    let lo = Vec3::new(value(!keys[0]), value(!keys[1]), value(!keys[2]));
    let hi = Vec3::new(value(keys[3]), value(keys[4]), value(keys[5]));

    let raised = DeviceRelief {
        device: device.clone(),
        queue: reduced.queue,
        health: reduced.health,
        nodes,
        vertices,
        triangles: topology.triangles.clone(),
        node_count,
        height: reduced.texels,
        height_size: reduced.size,
        recipe,
        host: OnceLock::new(),
    };
    Some((raised, (lo, hi), topology.unraised.clone()))
}

#[cfg(test)]
mod tests;
