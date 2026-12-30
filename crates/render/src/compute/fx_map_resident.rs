use super::{blur_device::BlurDevice, function_device::scoped, fx_map_float_plane::FxMapFloatPlane, initialized_buffer};
use craft_texture::Kind;
use materialcraft_nodes::{
    atomic::{BlurExecution, MaterialPlane},
    pattern::{BLOCK_STATUS_BYTES, GpuTraversal, ResidentQuadrants, TILE_SIDE, TRAVERSAL_WORDS},
};
use std::{sync::Arc, time::Instant};
use wgpu::BufferUsages as Usage;
use wgpu::util::DeviceExt;

const ORDERED_CAPACITY: u32 = 96 * 1024;
const SUBTREES: usize = 64;
const DEEP_SUBTREES: usize = 256;
const MAX_RUNS: usize = 96;
const ORDER_WORDS: usize = DEEP_SUBTREES / 4 + MAX_RUNS;
// A few early draws can cover the entire image more than once.
// Store their IDs ahead of the per-tile heads instead of linking every tile.
const WIDE_DRAWS: u32 = 256;
const COPIES_PER_WIDE_DRAW: u32 = 36;
const HEAD_OFFSET: u64 = 28 + WIDE_DRAWS as u64 * 4;

pub(super) struct QuadrantPipelines {
    count: wgpu::ComputePipeline,
    rank: wgpu::ComputePipeline,
    plans: wgpu::Buffer,
    deep_plans: wgpu::Buffer,
    reciprocals: wgpu::Buffer,
    rotations: wgpu::Buffer,
    prepare: wgpu::ComputePipeline,
    composite: wgpu::ComputePipeline,
    composite_deep: wgpu::ComputePipeline,
    bitmap: Option<wgpu::ComputePipeline>,
    finish: wgpu::ComputePipeline,
}

impl QuadrantPipelines {
    const SOURCE: &'static str = concat!(
        include_str!("fx_map_bins.wgsl"),
        include_str!("fx_map_wrap.wgsl"),
        include_str!("fx_map_sparse.wgsl"),
        include_str!("fx_map_order.wgsl"),
        include_str!("fx_map_rank.wgsl"),
        include_str!("fx_map_deep_rank.wgsl"),
        include_str!("fx_map_scale.wgsl"),
        include_str!("fx_map_axis.wgsl"),
        include_str!("fx_map_rotation.wgsl"),
        include_str!("fx_map_oblique.wgsl"),
        include_str!("fx_map_shallow.wgsl"),
        include_str!("fx_map_wave.wgsl"),
        include_str!("fx_map_shape.wgsl"),
        include_str!("pixel_math.wgsl"),
        include_str!("fx_map_composite.wgsl"),
        include_str!("fx_map_store.wgsl"),
        include_str!("normalized.wgsl")
    );
    fn bitmap_pipeline(device: &wgpu::Device) -> wgpu::ComputePipeline {
        let source = [Self::SOURCE, include_str!("fx_map_bitmap.wgsl"), include_str!("fx_map_texture.wgsl")].concat();
        let module = device
            .create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("FX-Map resident bitmap"), source: wgpu::ShaderSource::Wgsl(source.into()) });
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("FX-Map resident bitmap"),
            layout: None,
            module: &module,
            entry_point: Some("composite"),
            compilation_options: Default::default(),
            cache: None,
        })
    }

    fn new(device: &wgpu::Device) -> Self {
        let source = [Self::SOURCE, include_str!("fx_map_analytic.wgsl")].concat();
        let module =
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("FX-Map resident"), source: wgpu::ShaderSource::Wgsl(source.into()) });
        let pipeline = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("FX-Map resident"),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let coefficients = materialcraft_nodes::function::gpu_reciprocal_coefficients().map(|[a, b, c]| [a, b, c, 0]);
        let reciprocals = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("FX-Map scale coefficients"),
            contents: bytemuck::bytes_of(&coefficients),
            usage: Usage::UNIFORM,
        });
        let rotations = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("FX-Map quarter wave coefficients"),
            contents: bytemuck::bytes_of(&materialcraft_nodes::function::gpu_rotation_coefficients()),
            usage: Usage::UNIFORM,
        });
        let plans = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("FX-Map submission plans"),
            contents: bytemuck::cast_slice(ResidentQuadrants::submission_plans().as_flattened()),
            usage: Usage::UNIFORM,
        });
        let deep_plans = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("FX-Map depth-nine submission plans"),
            contents: bytemuck::cast_slice(&ResidentQuadrants::deep_submission_plans()),
            usage: Usage::STORAGE,
        });
        Self {
            deep_plans,
            count: pipeline("count_copies"),
            rank: pipeline("rank_copies"),
            plans,
            reciprocals,
            rotations,
            prepare: pipeline("prepare"),
            composite: pipeline("composite"),
            composite_deep: pipeline("composite_deep"),
            bitmap: None,
            finish: pipeline("finish"),
        }
    }
}

fn bind(device: &wgpu::Device, pipeline: &wgpu::ComputePipeline, entries: &[(u32, &wgpu::Buffer)]) -> wgpu::BindGroup {
    let entries: Vec<_> = entries.iter().map(|&(binding, b)| wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() }).collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("FX-Map resident"), layout: &pipeline.get_bind_group_layout(0), entries: &entries })
}

fn dispatch(encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, bindings: &wgpu::BindGroup, groups: [u32; 2]) {
    let mut pass = encoder.begin_compute_pass(&Default::default());
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bindings, &[]);
    pass.dispatch_workgroups(groups[0], groups[1], 1);
}

impl BlurDevice {
    pub(super) fn resident_quadrants(
        &mut self,
        job: &GpuTraversal<'_>,
        params: &ResidentQuadrants,
        maximum: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let start = Instant::now();
        let depth = u32::try_from(params.levels.len()).ok()?.checked_sub(1)?;
        let bitmap = params.bitmap.is_some();
        let ordered = params.copy_order != materialcraft_nodes::pattern::CopyOrder::Traversal;
        if !job.sampled_images.is_empty() || cancelled() {
            return None;
        }
        let deep = params.copy_order == materialcraft_nodes::pattern::CopyOrder::Deep;
        let paired = params.copy_order == materialcraft_nodes::pattern::CopyOrder::Paired;
        let repeated = depth == 0 && job.quadrant_groups == 0;
        // A switch can skip individual draws, so the root iteration count
        // does not predict the length of its serial record stream.
        let counted = repeated && !params.switched_iterations;
        let routed_tree = params.switched_iterations && depth > 0;
        let (subtrees, visits) = if counted {
            (1, 1)
        } else if job.quadrant_groups == 0 && !bitmap && depth <= 10 {
            // The prepare pass checks completion before publishing a serial tree
            (1, job.max_records.checked_sub(1)?)
        } else if !bitmap && (3..=10).contains(&depth) && job.quadrant_groups != 0 {
            let leaves = 1u32 << (2 * depth);
            let ancestors = (leaves - 1) / 3;
            // Depth seven fits one block. Its final level can omit a slot per parent.
            let visits = if depth == 7 { job.max_records.checked_sub(1)? } else { ancestors + if paired { leaves / 2 } else { leaves } };
            (leaves / 64, visits)
        } else {
            return None;
        };
        let lanes = job.quadrant_groups.max(1);
        let mut blocks = subtrees / lanes;
        let [w, h] = params.size;
        let groups = [w / TILE_SIDE, h / TILE_SIDE];
        let count = job.max_records.checked_sub(1)?;
        // The switch can suppress whole subtrees. Submit a bounded number
        // of continuation blocks without waiting for intermediate records
        if routed_tree && job.may_continue() {
            const MAX_SERIAL_BLOCKS: usize = 4;
            let block_limit = (job.visit_limit / 2 / count as usize).min(MAX_SERIAL_BLOCKS);
            blocks = u32::try_from(block_limit).ok()?;
        }

        let ordered_depth = if deep { 9 } else { 8 };
        if visits as usize > job.visit_limit
            || blocks == 0
            || !subtrees.is_multiple_of(lanes)
            || if ordered { depth != ordered_depth || blocks != 1 || count != visits } else { !(1..=44_032).contains(&count) }
            || !ResidentQuadrants::supports_size(params.size)
        {
            return None;
        }
        let device = &self.opened.device.clone();
        let limits = device.limits();
        let pixels = u64::from(w) * u64::from(h);
        let records_bytes = u64::from(job.max_records) * size_of::<[u32; TRAVERSAL_WORDS]>() as u64 + job.state_bytes;
        // Reuse a single block of records and up to four periodic copies per stamp.
        // Never publish partial pixels on a tile pool overflow.
        // Stamp in fx_map_bins.wgsl has a 32-byte projection, two bounds,
        // a tint and a copy count. Eight chain heads per spatial bin.
        let wide = if ordered { 0 } else { count.min(WIDE_DRAWS) };
        let stamp_slots = if deep {
            4 * ORDERED_CAPACITY
        } else if ordered {
            ORDERED_CAPACITY
        } else {
            count * 4 + wide * COPIES_PER_WIDE_DRAW
        };
        let stamp_bytes = u64::from(stamp_slots) * 56;
        // Repeated analytic stamps can cover many workgroups even at 2K. Share
        // their candidate lists while retaining exact per-pixel coverage and order.
        let max_bins = if (repeated && !bitmap) || routed_tree {
            128
        } else if deep {
            // The final three levels can otherwise exhaust the bin links at 2K
            64
        } else if paired {
            256
        } else {
            4096 / TILE_SIDE
        };
        let shift = params.size.map(|side| (side / max_bins).max(TILE_SIDE).ilog2());
        let columns = w >> shift[0];
        let rows = h >> shift[1];
        let bins = u64::from(columns) * u64::from(rows);
        // The copy ranking pass borrows the heads for subtree counts and an inactive-draw flag
        let rank_groups = if deep { DEEP_SUBTREES } else { SUBTREES };
        let heads = (bins * 8).max(rank_groups as u64 + 1);
        let state_bytes = HEAD_OFFSET + heads * 4;
        // A non-wide stamp has at most four periodic copies, each linked at most
        // once per bin. Small noise sources need only a fraction of the normal pool.
        const MAX_LINKS: u64 = 2 * 1024 * 1024;
        let link_limit = if deep { MAX_LINKS } else { (pixels * 2).clamp(512 * 1024, MAX_LINKS) };
        let link_bytes = if ordered { link_limit } else { link_limit.min(bins * u64::from(count) * 4) } * 8;
        let constants = bytemuck::cast_slice(&job.constants);

        // A resident bitmap needs room for its base image and all lower levels
        let auxiliary = [records_bytes, stamp_bytes, state_bytes, link_bytes, constants.len() as u64];
        let output = pixels * size_of::<f32>() as u64;
        let background = if params.background_image.is_some() { output } else { 0 };
        let bitmap_bytes = params.bitmap.map_or(0, |(input, _, _)| {
            let [width, height] = input.size();
            u64::from(width) * u64::from(height) * size_of::<f32>() as u64
        });
        let working = auxiliary.into_iter().fold(output + background, u64::saturating_add).saturating_add(bitmap_bytes.saturating_mul(2));
        if limits.max_storage_buffers_per_shader_stage < (if bitmap { 7 } else { 4 })
            || auxiliary.into_iter().any(|n| n > super::ordinary_limit(&limits))
            || !self.admits_planes(output.max(bitmap_bytes), working)
        {
            return None;
        }

        let mut settings = [[0u32; 4]; 30];
        let [left, right, top, bottom] = params.window;
        settings[29] = [left, top, right - left, bottom - top].map(f32::to_bits);
        settings[28] = [shift[0], shift[1], columns, u32::from(params.background_image.is_some())];
        settings[0] = [w, h, u32::from(params.tiling[0]) + 2 * u32::from(params.tiling[1]), params.blend];
        settings[1] = [params.background.to_bits(), params.extra.to_bits(), maximum, blocks];
        settings[2] = [params.pattern, params.variation.to_bits(), u32::try_from(params.sample_limit).ok()?, u32::try_from(params.copy_limit).ok()?];
        for (row, level) in settings[3..].iter_mut().zip(&params.levels) {
            *row = level.map(f32::to_bits);
        }
        settings[14][0] = params.copy_order as u32;
        settings[14][2] = if routed_tree { 2 } else { u32::from(repeated) };
        settings[14][3] = count * 4;
        for (row, axis) in settings[15..26].iter_mut().zip(params.axes) {
            *row = axis.map(f32::to_bits);
        }
        settings[26] = params.shallow_order;
        let traversal = self.traversal.pipeline(device, &job.source, 4, "traverse", || job.source.to_string())?;
        if self.quadrants.is_none() {
            self.quadrants = scoped(device, || Some(QuadrantPipelines::new(device)));
        }
        let buffer = |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        let upload_settings = |settings: &[[u32; 4]; 30]| initialized_buffer(device, "FX-Map raster parameters", Usage::UNIFORM, bytemuck::bytes_of(settings));
        let (records, state, traverse, links) = scoped(device, || {
            let input = initialized_buffer(device, "FX-Map constants", Usage::STORAGE, constants)?;
            let records = buffer("FX-Map visits", records_bytes, Usage::STORAGE | Usage::COPY_DST | Usage::COPY_SRC);
            let state = buffer("FX-Map tile heads", state_bytes, Usage::STORAGE | Usage::COPY_DST | Usage::COPY_SRC);

            // The common traversal layout reserves the last two bindings for image lookups
            let traverse = bind(device, &traversal, &[(0, &input), (1, &records), (2, &input), (3, &input)]);
            let links = buffer("FX-Map tile links", link_bytes, Usage::STORAGE);
            Some((records, state, traverse, links))
        })?;

        // The root computes the iteration count. Only the dispatch length crosses the bus.
        // Keep the first block and the continuation on device for the prepare pass.
        let mut length_wait = std::time::Duration::ZERO;
        if counted {
            let (encoder, length) = scoped(device, || {
                let mut encoder = device.create_command_encoder(&Default::default());
                let length = buffer("FX-Map iteration count", 4, Usage::COPY_DST | Usage::MAP_READ);
                encoder.clear_buffer(&records, 0, None);
                dispatch(&mut encoder, &traversal, &traverse, [1, 1]);
                encoder.copy_buffer_to_buffer(&records, 64, &length, 0, 4);
                Some((encoder, length))
            })?;
            let wait = Instant::now();
            let iterations = self.read_checked(encoder, &length, cancelled, |bytes| Some(u32::from_ne_bytes(bytes.try_into().ok()?)))?;
            length_wait = wait.elapsed();
            let visits = iterations.checked_add(1)?;
            if visits as usize > job.visit_limit / 2 || u64::from(visits) > params.copy_limit {
                return None;
            }
            blocks = visits.div_ceil(count);
            settings[1][3] = blocks;
        }
        let mut stats = BlurExecution {
            adapter: self.name.clone(),
            dispatches: blocks * 3 + 1 + 2 * u32::from(ordered),
            input_upload_bytes: (constants.len() + size_of_val(&settings)) as u64,
            reused_input_bytes: 0,
            device_copy_bytes: 0,
            readback_bytes: if counted { 20 } else { 16 },
            window_uploads: 0,
            setup_ms: 0.0,
            encode_ms: 0.0,
            submit_to_host_ms: 0.0,
            device_pass_ms: None,
        };
        let fx = self.fx_map_pipeline.get_or_insert_with(|| super::fx_map_pipelines::FxMapPipelines::new(device));
        let pipelines = self.quadrants.as_mut()?;
        if bitmap && pipelines.bitmap.is_none() {
            pipelines.bitmap = scoped(device, || Some(QuadrantPipelines::bitmap_pipeline(device)));
        }
        let mut built_levels = None;
        let (encoder, readback, output) = scoped(device, || {
            let mut encoder = device.create_command_encoder(&Default::default());
            let images = if let Some((input, format, base)) = params.bitmap {
                let key = (input.kind(), format, !base);
                let levels = if let Some(levels) = self.mipmaps.get(input, &key) {
                    stats.reused_input_bytes += levels.bytes();
                    levels
                } else {
                    let levels = super::fx_map_bitmap::bitmap_levels(device, &mut encoder, fx, &self.normalized, input, format, !base, &mut stats)?;
                    if levels.original != levels.mips || matches!(input, materialcraft_nodes::atomic::MaterialInput::Host(_)) {
                        built_levels = Some((input, key, levels.clone()));
                    }
                    levels
                };
                settings[14][1] = u32::from(base);
                settings[27] = levels.descriptor;
                Some((levels.original, levels.mips))
            } else {
                None
            };
            let config = upload_settings(&settings)?;
            let order = buffer("FX-Map copy ranks", (ORDER_WORDS * size_of::<[u32; 4]>()) as u64, Usage::STORAGE | Usage::UNIFORM);
            let stamps = buffer("FX-Map aligned stamps", stamp_bytes, Usage::STORAGE);
            let output = buffer("FX-Map accumulator", pixels * 4, Usage::STORAGE | Usage::COPY_SRC | Usage::COPY_DST);
            if let Some(background) = params.background_image {
                if !repeated || background.kind() != Kind::Gray || background.size() != params.size {
                    return None;
                }
                let (source, uploaded, reused) = super::fx_map_bitmap::direct_input(device, background)?;
                if source.size() != output.size() || !source.usage().contains(Usage::COPY_SRC) {
                    return None;
                }
                encoder.copy_buffer_to_buffer(&source, 0, &output, 0, output.size());
                stats.input_upload_bytes += uploaded;
                stats.reused_input_bytes += reused;
                stats.device_copy_bytes += output.size();
            }
            let readback = buffer("FX-Map budgets", 16, Usage::COPY_DST | Usage::MAP_READ);
            let prepare = bind(
                device,
                &pipelines.prepare,
                &[(0, &config), (1, &records), (2, &state), (3, &stamps), (4, &links), (8, &pipelines.reciprocals), (9, &order), (12, &pipelines.rotations)],
            );
            let (paint, composite) = if let Some((original, mips)) = &images {
                let paint = pipelines.bitmap.as_ref()?;
                (
                    paint,
                    bind(
                        device,
                        paint,
                        &[(0, &config), (2, &state), (3, &stamps), (4, &links), (5, &output), (7, &self.normalized), (13, original), (14, mips)],
                    ),
                )
            } else {
                let paint = if deep { &pipelines.composite_deep } else { &pipelines.composite };
                (paint, bind(device, paint, &[(0, &config), (2, &state), (3, &stamps), (4, &links), (5, &output), (6, &fx.exponentials)]))
            };
            let finish = bind(device, &pipelines.finish, &[(0, &config), (5, &output), (7, &self.normalized)]);
            if ordered {
                // Reuse the tile heads for subtree counts until the submission order is ready.
                let count = bind(device, &pipelines.count, &[(0, &config), (1, &records), (2, &state), (4, &links), (12, &pipelines.rotations)]);
                let rank = bind(device, &pipelines.rank, &[(0, &config), (2, &state), (10, &pipelines.plans), (11, &order), (13, &pipelines.deep_plans)]);
                encoder.clear_buffer(&records, 0, None);
                encoder.clear_buffer(&state, 0, None);
                dispatch(&mut encoder, &traversal, &traverse, [job.quadrant_groups, 1]);
                dispatch(&mut encoder, &pipelines.count, &count, [rank_groups as u32, 1]);
                dispatch(&mut encoder, &pipelines.rank, &rank, [1, 1]);
            }
            for block in 0..blocks {
                if cancelled() {
                    return None;
                }
                // Reset the traversal header, link allocator and heads. Keep the
                // subtree cursor and the status words and draw mode across all blocks.
                encoder.clear_buffer(&state, 20, None);
                if !ordered && (!counted || block > 0) {
                    encoder.clear_buffer(&records, 0, Some(BLOCK_STATUS_BYTES));
                    dispatch(&mut encoder, &traversal, &traverse, [lanes, 1]);
                }
                dispatch(&mut encoder, &pipelines.prepare, &prepare, [count.div_ceil(64), 1]);
                dispatch(&mut encoder, paint, &composite, groups);
            }
            dispatch(&mut encoder, &pipelines.finish, &finish, groups);
            encoder.copy_buffer_to_buffer(&state, 0, &readback, 0, 16);
            Some((encoder, readback, output))
        })?;
        let encoded = start.elapsed() - length_wait;
        self.read_checked(encoder, &readback, cancelled, |bytes| {
            let &[failed, copies, samples, completed] = bytemuck::try_from_bytes::<[u32; 4]>(bytes).ok()?;
            (failed == 0 && u64::from(copies) <= params.copy_limit && u64::from(samples) <= params.sample_limit && completed == blocks).then_some(())
        })?;

        // A cancelled or rejected block must not leave an uninitialized pyramid in the cache
        if let Some((input, key, levels)) = built_levels {
            let bytes = levels.bytes();
            self.mipmaps.insert(input, key, levels, bytes);
        }

        stats.encode_ms = encoded.as_secs_f64() * 1000.0;
        stats.submit_to_host_ms = (start.elapsed() - encoded).as_secs_f64() * 1000.0;
        let plane = self.device_plane(output, params.size, Kind::Gray);
        let plane: Arc<dyn MaterialPlane> = if maximum <= 16 {
            Arc::new(FxMapFloatPlane { stored: plane, size: params.size, kind: Kind::Gray, magnitude_bound: f64::INFINITY })
        } else {
            plane
        };
        Some((plane, stats))
    }
}
