// The traversal writes a complete depth-first interval. Every tile sees
// the same order, including copies of stamps spanning multiple periods.
struct Settings {
    dimensions: vec2u,
    tiling: u32,
    mode: u32,
    background: f32,
    extra: f32,
    maximum: u32,
    blocks: u32,
    pattern: u32,
    variation: f32,
    samples_allowed: u32,
    copies_allowed: u32,
    levels: array<vec4f, 11>,
    runs: u32,
    base_only: u32,
    repeated: u32,
    wide_start: u32,
    axes: array<vec4f, 11>,
    shallow_order: vec4u,
    bitmap: vec4u,
    bin_shift: vec2u,
    bin_columns: u32,
    has_background_image: u32,
    origin: vec2f,
    period: vec2f,
}
struct Status {
    failed: atomic<u32>,
    copies: atomic<u32>,
    samples: atomic<u32>,
    block: atomic<u32>,
    draw_modes: atomic<u32>,
    allocated: atomic<u32>,
    wide_count: atomic<u32>,
    wide_draws: array<u32, 256>,
    heads: array<atomic<u32>>,
}
struct Stamp {
    projection: Projection,
    lower: u32,
    extra: f32,
    upper: vec2u,
    tint: f32,
    copies: u32,
}
struct Draw {
    center: vec2f,
    size: vec2f,
    rotation: f32,
    red: f32,
    green: f32,
    blue: f32,
    alpha: f32,
    depth: u32,
    shape: u32,
    variation: f32,
    flags: vec4u,
}
struct Records {
    count: u32,
    status: u32,
    padding: array<u32, 14>,
    entries: array<Draw>,
}
@group(0) @binding(0) var<uniform> settings: Settings;
@group(0) @binding(1) var<storage, read> records: Records;
@group(0) @binding(2) var<storage, read_write> state: Status;
@group(0) @binding(3) var<storage, read_write> stamps: array<Stamp>;
@group(0) @binding(4) var<storage, read_write> links: array<vec2u>;
@group(0) @binding(5) var<storage, read_write> pixels: array<f32>;
@group(0) @binding(7) var<storage, read> unorm16: array<f32>;
@group(0) @binding(8) var<uniform> reciprocals: array<vec4i, 128>;

fn flush(value: f32) -> f32 {
    let bits = bitcast<u32>(value);
    return select(bitcast<f32>(bits & 0x80000000u), value, (bits & 0x7f800000u) != 0u);
}

// A tile has eight independent chains. Atomic insertion order is irrelevant:
// the raster workgroup rebuilds the traversal order from record IDs.
fn enqueue(tile: u32, index: u32) {
    let slot = atomicAdd(&state.allocated, 1u);
    if slot >= arrayLength(&links) - select(0u, records.count, settings.runs != 0u) {
        atomicStore(&state.failed, 1u);
        return;
    }
    let previous = atomicExchange(&state.heads[tile * 8u + (index & 7u)], slot + 1u);
    links[slot] = vec2u(index, previous);
}

@compute @workgroup_size(64)
fn prepare(@builtin(global_invocation_id) id: vec3u) {
    let index = id.x;
    if index == 0u {
        let block = atomicAdd(&state.block, 1u) + 1u;
        // Serial routing can finish early. Later dispatches then report
        // an empty completed stack and preserve the previous accumulator
        let complete = settings.repeated == 2u && records.status == 1u;
        let expected = select(2u, 1u, block == settings.blocks);
        if (!complete && records.status != expected) || (records.count == 0u && (!complete || block == 1u)) || records.count > arrayLength(&records.entries) {
            atomicStore(&state.failed, 1u);
        }
    }
    if index >= records.count || atomicLoad(&state.failed) != 0u { return; }
    let draw = records.entries[index];
    if draw.shape == 0u { return; }
    let bitmap = settings.pattern >= 256u;
    let size = draw.size;
    if settings.runs == 0u && any(abs(size) < vec2f(1e-8)) { return; }
    if bitmap {
        if draw.depth != 0u || draw.flags.x > 2u || draw.flags.y > 2u {
            atomicStore(&state.failed, 1u);
            return;
        }
        // Only a common filter and blend rank preserve traversal order across blocks.
        let mode = 1u << (draw.flags.y * 2u + u32(draw.flags.x != 0u));
        let other = atomicOr(&state.draw_modes, mode);
        if other != 0u && other != mode { atomicStore(&state.failed, 1u); return; }
    }
    let stream_index = shallow_rank(index);
    let extent = bitcast<f32>((127u - min(draw.depth, 10u)) << 23u);
    let frame = draw_frame(draw);
    let radius = draw_radius(draw, frame);
    let wave = settings.pattern == 11u;
    let variation_ok = select(draw.variation == settings.variation, abs(draw.variation) <= 3.40282346e38, wave);
    let terminal = settings.runs == 1u || settings.runs == 3u;
    let incompatible = draw.flags.x != settings.mode || !variation_ok || (terminal && !all(size >= vec2f(0.25 * extent)));
    if draw.depth > 10u || draw.shape != settings.pattern || (!bitmap && incompatible)
        || (terminal && !all(radius < vec2f(0.25))) || !all(size > vec2f(0.0)) || !all(size <= (10.0 * extent) * settings.period) || !all(abs(draw.center) <= vec2f(4096.0)) {
        atomicStore(&state.failed, 1u);
        return;
    }
    // A non-finite center invalidates even a transparent draw.
    if draw.alpha != draw.alpha || (!bitmap && flush(draw.alpha) == 0.0) { return; }
    let dims = settings.dimensions;
    let tint = flush(flush(draw.red) * flush(flush(draw.alpha) * settings.levels[draw.depth].z));
    let scale = resident_scale(size);
    if (bitcast<u32>(tint) & 0x7f800000u) == 0x7f800000u {
        atomicStore(&state.failed, 1u);
        return;
    }
    // Compute the first wrapped center before stepping backwards by one
    // period. This preserves the rounding of copies on the opposite edge.
    let enabled = (vec2u(settings.tiling) & vec2u(1u, 2u)) != vec2u(0u);
    let anchor = floor(draw.center);
    let next = draw.center - anchor < radius;
    var outer = draw.center + select(vec2f(0.0), vec2f(next) - anchor, enabled);
    var count = copy_count(draw, radius);
    var first = 4u * stream_index;
    let wide = settings.runs == 0u && any(radius >= settings.period * 0.25);
    if any(settings.period != vec2f(1.0)) {
        if any(radius >= settings.period * 0.5) {
            atomicStore(&state.failed, 1u);
            return;
        }
        let span = window_span(draw.center, radius, enabled);
        outer = span.outer;
        count = span.count;
    } else if wide || settings.runs == 2u {
        let span = wrapped_span(draw.center, radius, enabled);
        outer = span.outer;
        count = span.count;
    }
    if wide {
        let slot = atomicAdd(&state.wide_count, 1u);
        first = settings.wide_start + slot * 36u;
        if slot >= 256u || count.x * count.y > 36u || first + 36u > arrayLength(&stamps) {
            atomicStore(&state.failed, 1u);
            return;
        }
        state.wide_draws[slot] = stream_index;
        stamps[4u * stream_index].copies = 0u;
    }
    let extra = count.x * count.y - u32(settings.repeated == 0u);
    if extra != 0u && (extra > settings.copies_allowed || atomicAdd(&state.copies, extra) > settings.copies_allowed - extra) {
        atomicStore(&state.failed, 1u);
        return;
    }
    var samples = 0u;
    var saved = 0u;
    for (var y = 0u; y < count.y; y++) {
        for (var x = 0u; x < count.x; x++) {
            let center = wrapped_center(outer, vec2u(x, y));
            let pixels = vec2f(dims) / settings.period;
            var lower = vec2u(clamp(floor(window_offset(center - radius) * pixels), vec2f(0.0), vec2f(dims)));
            var upper = vec2u(clamp(ceil(window_offset(center + radius) * pixels), vec2f(0.0), vec2f(dims)));
            if any(lower >= upper) { continue; }
            let extent = upper - lower;
            let projection = project_stamp(center, radius, dims, scale, frame.xy);
            lower = min(upper, max(lower, projection.first & vec2u(FIRST_PIXEL)));
            // Oblique bounds are conservative. Individual samples reject pixels outside the rotated frame
            for (var axis = 0u; axis < 2u && (projection.first.x & ROTATED_PLANE) == 0u; axis++) {
                let origin = projection.first[axis] & (FIRST_PIXEL & 0xfffffffcu);
                let base = projection.origin_value[axis];
                let gradient = projection.gradient[axis];
                let negative = projection.cross_gradient[axis] < 0.0;
                while lower[axis] < upper[axis] && abs(axis_sample(base, gradient, lower[axis] - origin, negative)) > 1.0 { lower[axis]++; }
                while lower[axis] < upper[axis] && abs(axis_sample(base, gradient, upper[axis] - 1u - origin, negative)) > 1.0 { upper[axis]--; }
            }
            let span = upper - lower;
            samples += max(span.x * span.y, max(extent.x, extent.y));
            if any(span == vec2u(0u)) { continue; }
            var rank = stream_index;
            var slot = first + saved;
            if settings.runs != 0u {
                rank = copy_rank(links[arrayLength(&links) - 1u - index].x, y * count.x + x);
                slot = rank;
                if slot >= arrayLength(&stamps) {
                    atomicStore(&state.failed, 1u);
                    return;
                }
            }
            // Output coordinates fit in 16 bits. Keep the per-draw wave frequency
            // alongside them without growing the stamp buffer.
            let cycles = min(fma(6.0, max(0.0, draw.variation), 1.5), 3.40282346e38);
            stamps[slot] = Stamp(projection, lower.x | (lower.y << 16u), select(settings.extra, cycles, wave), upper, tint, 1u);
            saved++;
            if wide { continue; }
            let begin = lower >> settings.bin_shift;
            let end = (upper - vec2u(1u)) >> settings.bin_shift;
            for (var row = begin.y; row <= end.y; row++) {
                for (var column = begin.x; column <= end.x; column++) {
                    if (projection.first.x & ROTATED_PLANE) != 0u && outside_oblique_bin(projection, vec2u(column, row)) { continue; }
                    enqueue(row * settings.bin_columns + column, rank);
                }
            }
        }
    }
    if settings.runs == 0u && saved > 0u { stamps[4u * stream_index].copies = select(0u, first << 8u, wide) | saved; }
    if samples > settings.samples_allowed || atomicAdd(&state.samples, samples) > settings.samples_allowed - samples { atomicStore(&state.failed, 1u); }
}
