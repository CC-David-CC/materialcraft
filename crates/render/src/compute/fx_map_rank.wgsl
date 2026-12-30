// Both submission plans come from the same parent endpoints as the reference raster.
// Only the 64 copy counts and wrapped batch boundaries vary per traversal.
struct SubmissionPlan {
    info: vec4u,
    entries: array<vec4u, 36>,
}
@group(0) @binding(10) var<uniform> plans: array<SubmissionPlan, 2>;
@group(0) @binding(11) var<storage, read_write> ranked: CopyOrder;

fn assign_ranks() -> bool {
    var starts: array<u32, 65>;
    for (var group = 0u; group < 64u; group++) {
        let n = atomicLoad(&state.heads[group]);
        if n < 1280u || n > 5120u { return false; }
        starts[group + 1u] = starts[group] + n;
    }
    if starts[64] > 98304u { return false; }
    for (var i = 0u; i < 16u; i++) {
        let s = 4u * i;
        ranked.starts[i] = vec4u(starts[s], starts[s+1u], starts[s+2u], starts[s+3u]);
    }

    let batch = plans[0].info.y;
    let partner = starts[60] - starts[58];
    if partner + starts[1] >= batch { return false; }
    let plan = u32(partner + starts[2] >= batch);
    let count = plans[plan].info.x;
    var cuts: array<u32, 37>;
    for (var i = 0u; i < count; i++) {
        let parents = plans[plan].entries[i].x;
        if settings.tiling == 0u {
            cuts[i+1u] = parents * 5u;
        } else if parents % 256u == 0u {
            cuts[i+1u] = starts[parents / 256u];
        }
    }

    // Visit runs in submission order, so each partial batch knows how much room is left.
    var drawn = 0u;
    for (var rank = 0u; rank < count; rank++) {
        let run = plans[plan].entries[rank].z;
        let first = cuts[run];
        if run != 0u && first == 0u { return false; }
        var end = cuts[run+1u];
        if end == 0u {
            let entry = plans[plan].entries[run];
            end = first + entry.w - drawn % batch;
            let group = entry.x / 256u;
            // Group 44 can finish in its preceding subtree without changing the order.
            if group == 44u {
                if end <= starts[43] || end >= starts[45] { return false; }
            } else if end < starts[group] || end >= starts[group+1u] {
                return false;
            }
            cuts[run+1u] = end;
        }
        if end < first { return false; }
        ranked.runs[run] = vec4u(first, drawn, count, 0u);
        drawn += end - first;
    }
    return drawn == starts[64];
}

@compute @workgroup_size(1)
fn rank_copies() {
    if settings.runs == 4u {
        if !deep_ranks() { atomicStore(&state.failed, 1u); }
    } else if settings.runs == 2u || settings.runs == 3u {
        if !sparse_ranks() { atomicStore(&state.failed, 1u); }
    } else if !assign_ranks() { atomicStore(&state.failed, 1u); }
}
