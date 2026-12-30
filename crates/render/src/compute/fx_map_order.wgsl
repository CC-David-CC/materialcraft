// One workgroup counts the 256 parents in a depth-three subtree
// Their local copy offsets stay on the device even when a run ends inside a draw
struct CopyOrder {
    starts: array<vec4u, 64>,
    runs: array<vec4u, 96>,
}
@group(0) @binding(9) var<uniform> order: CopyOrder;
var<workgroup> prefix: array<u32, 256>;

fn draw_frame(draw: Draw) -> vec4f {
    let depth = min(draw.depth, 10u);
    let level = settings.levels[depth];
    let literal = (draw.flags.w & 1u) != 0u;
    if bitcast<u32>(level.w) == 0x7f800000u {
        // A folded literal angle requires the host's double precision bounds
        if !(abs(draw.rotation) <= 5.4e37) || (literal && fract(draw.rotation * 4.0) != 0.0) {
            atomicStore(&state.failed, 1u);
            return vec4f(0.0, 1.0, 0.0, 1.0);
        }
        return fx_rotation(draw.rotation);
    }
    if draw.rotation != level.w { atomicStore(&state.failed, 1u); }
    let axes = settings.axes[depth];
    return vec4f(axes.xy, select(level.xy, axes.zw, literal));
}

fn draw_radius(draw: Draw, frame: vec4f) -> vec2f {
    return abs(draw.size * frame.w) * 0.5 + abs(draw.size.yx * frame.z) * 0.5;
}

fn copy_count(draw: Draw, radius: vec2f) -> vec2u {
    let enabled = (vec2u(settings.tiling) & vec2u(1u, 2u)) != vec2u(0u);
    let anchor = floor(draw.center);
    // Subtract the integer anchor before comparing a fractional radius
    let wraps = enabled & ((draw.center - anchor < radius) | ((anchor + 1.0) - draw.center < radius));
    return vec2u(1u) + vec2u(wraps);
}

// One workgroup covers 64 parents, each with four children and sixteen grandchildren
fn count_grandchildren(subtree: u32, lane: u32) {
    let path = subtree * 64u + lane;
    let digits = countOneBits(path) + countOneBits(path & 0xaaaaaaaau);
    let first = 7u + (path * 64u - digits) / 3u;
    var total = 0u;
    if lane < 64u {
        for (var i = 0u; i < 21u; i++) {
            let draw = records.entries[first + i];
            let depth = select(select(9u, 8u, i % 5u == 1u), 7u, i == 0u);
            let gain = abs(draw.alpha * settings.levels[depth].z);
            if draw.depth != depth || draw.shape != settings.pattern || any(abs(draw.size) < vec2f(1e-8))
                || !(gain >= 1.17549435e-38 && gain <= 3.40282346e38) {
                atomicStore(&state.failed, 1u);
            }
            let copies = copy_count(draw, draw_radius(draw, draw_frame(draw)));
            links[arrayLength(&links) - 1u - first - i].x = total;
            total += copies.x * copies.y;
        }
    }

    prefix[lane] = total;
    workgroupBarrier();
    for (var step = 1u; step < 64u; step <<= 1u) {
        var partial = 0u;
        if lane >= step { partial = prefix[lane - step]; }
        workgroupBarrier();
        prefix[lane] += partial;
        workgroupBarrier();
    }
    if lane == 63u { atomicStore(&state.heads[subtree], prefix[lane]); }
    if lane < 64u {
        let start = (subtree << 16u) + prefix[lane] - total;
        for (var i = 0u; i < 21u; i++) {
            links[arrayLength(&links) - 1u - first - i].x += start;
        }
    }
}

@compute @workgroup_size(256)
fn count_copies(@builtin(global_invocation_id) id: vec3u, @builtin(local_invocation_index) lane: u32) {
    // The depth-first offset from parallel_quadrants.wgsl for a depth-seven parent
    if settings.runs == 4u {
        count_grandchildren(id.x / 256u, lane);
        return;
    }
    let path = id.x;
    let digits = countOneBits(path) + countOneBits(path & 0xaaaaaaaau);
    let paired = settings.runs == 3u;
    let first = 7u + (path * 16u - digits) / 3u - select(0u, path * 2u, paired);
    let subtree = path / 256u;
    let sparse = settings.runs == 2u;
    // A sparse lane takes up to six consecutive visits, including the
    // relocated depth-two parent in one of every four subtrees
    let parent = subtree % 4u == select(0u, 2u, subtree >= 48u);
    let subtree_size = 1365u + u32(parent);
    let lane_visits = select(select(5u, 3u, paired), min(6u, subtree_size - min(subtree_size, lane * 6u)), sparse);
    var counts: array<u32, 6>;
    var total = 0u;
    for (var i = 0u; i < lane_visits; i++) {
        if sparse {
            counts[i] = sparse_count(records.entries[sparse_index(subtree, lane * 6u + i)]);
            total += counts[i];
            continue;
        }
        let draw = records.entries[first + i];
        let gain = draw.alpha * settings.levels[min(draw.depth, 10u)].z;
        // The host selects a different order for missing draws or non-normal gains
        if draw.depth != select(8u, 7u, i == 0u) || draw.shape != settings.pattern
            || (paired && any(abs(draw.size) < vec2f(1e-8))) || !(abs(gain) >= 1.17549435e-38 && abs(gain) <= 3.40282346e38) {
            atomicStore(&state.failed, 1u);
        }
        let copies = copy_count(draw, draw_radius(draw, draw_frame(draw)));
        counts[i] = copies.x * copies.y;
        total += counts[i];
    }

    prefix[lane] = total;
    workgroupBarrier();
    for (var step = 1u; step < 256u; step <<= 1u) {
        var partial = 0u;
        if lane >= step { partial = prefix[lane - step]; }
        workgroupBarrier();
        prefix[lane] += partial;
        workgroupBarrier();
    }
    if lane == 255u { atomicStore(&state.heads[subtree], prefix[lane]); }
    var start = prefix[lane] - total;
    for (var i = 0u; i < lane_visits; i++) {
        // The link allocator reserves one offset per visit at the end of the pool
        let index = select(first + i, sparse_index(subtree, lane * 6u + i), sparse);
        links[arrayLength(&links) - 1u - index].x = (subtree << 16u) | start;
        start += counts[i];
    }
}

fn copy_rank(offset: u32, copy: u32) -> u32 {
    let subtree = offset >> 16u;
    let ordinal = order.starts[subtree / 4u][subtree % 4u] + (offset & 65535u) + copy;
    var lower = 0u;
    var upper = order.runs[0].z;
    if upper == 0u { return 0xffffffffu; }
    while upper - lower > 1u {
        let middle = (lower + upper) >> 1u;
        if order.runs[middle].x <= ordinal { lower = middle; }
        else { upper = middle; }
    }
    let run = order.runs[lower];
    return run.y + (ordinal - run.x);
}
