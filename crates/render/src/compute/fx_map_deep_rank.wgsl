// A depth-four subtree contains 64 depth-seven parents with 21 stamps each.
// Keep the per-copy ranks on device, including cuts inside a wrapped stamp.
@group(0) @binding(13) var<storage, read> deep_plans: array<vec4u>;
var<private> deep_starts: array<u32, 257>;

fn group_copies(first: u32, end: u32) -> u32 {
    return deep_starts[end * 4u] - deep_starts[first * 4u];
}

fn deep_split_fits(parents: u32, cut: u32, pairs: u32, batch: u32) -> bool {
    let subtree = parents / 64u;
    if parents % 64u == 0u {
        return subtree > 0u && deep_starts[subtree-1u] < cut && cut <= deep_starts[subtree];
    }
    let group = parents / 256u;
    if settings.tiling == 1u && parents % 256u < 64u {
        // A short pair can finish one subtree early. The following run may
        // receive the remainder only while it fits in a physical batch.
        var previous = false;
        switch group {
            case 15u, 31u, 47u: {
                let end = deep_starts[subtree+4u];
                previous = cut <= end && end - cut < batch;
            }
            case 51u, 55u, 59u, 63u: { previous = (pairs & (1u << ((group - 49u) / 2u))) == 0u; }
            default: {}
        }
        if previous { return deep_starts[subtree-1u] < cut && cut < deep_starts[subtree+1u]; }
    }
    return deep_starts[subtree] < cut && cut < deep_starts[subtree+1u];
}

// Match TileCopies::layout for a single tree. The plan indices follow
// deep_submission_plans. Decline continuations that need a custom layout.
fn deep_plan(pairs: u32, batch: u32) -> u32 {
    let unsupported = deep_plans[0].z;
    if settings.tiling != 1u && settings.tiling != 3u { return unsupported; }
    if pairs == 255u { return 3u; }
    let later = pairs & 254u;
    if settings.tiling == 3u { return select(unsupported, 0u, later == 0u); }
    if later == 32u { return 2u; }
    if (later & ~20u) != 0u { return unsupported; }

    let head = group_copies(60u, 61u);
    if head >= batch {
        // The extra copies from group 60 lead group 16.
        return select(1u, 0u, group_copies(16u, 17u) + head >= 2u * batch);
    }
    if pairs == 0u {
        // A tenth full batch can split the first quadrant's tail in group 56.
        let first = deep_starts[1] + deep_starts[32] - deep_starts[3] + group_copies(58u, 60u);
        let combined = first + deep_starts[210] - deep_starts[209] + deep_starts[226] - deep_starts[225];
        if combined >= 10u * batch { return unsupported; }
    }
    return 0u;
}

fn deep_ranks() -> bool {
    for (var i = 0u; i < 256u; i++) {
        let n = atomicLoad(&state.heads[i]);
        if n < 1344u || n > 5376u { return false; }
        deep_starts[i+1u] = deep_starts[i] + n;
    }
    if deep_starts[256] > 393216u { return false; }
    for (var i = 0u; i < 64u; i++) {
        let s = 4u * i;
        ranked.starts[i] = vec4u(deep_starts[s], deep_starts[s+1u], deep_starts[s+2u], deep_starts[s+3u]);
    }

    let batch = deep_plans[0].y;
    var pairs = 0u;
    for (var pair = 0u; pair < 8u; pair++) {
        let group = 48u + 2u * pair;
        if group_copies(group, group+2u) >= 2u * batch { pairs |= 1u << pair; }
    }
    // TileCopies has no mixed-depth layout for these combinations of
    // overflowing pairs. Full trees then retain the depth-first traversal
    let later = pairs & 254u;
    if countOneBits(later) > 1u && pairs != 255u &&
        (settings.tiling != 1u || (later != 20u && pairs != 224u)) {
        ranked.runs[0] = vec4u(0u, 0u, 1u, 0u);
        return true;
    }
    let plan = deep_plan(pairs, batch);
    if plan >= deep_plans[0].z { return false; }
    let base = plan * 97u;
    let count = deep_plans[base].x;
    var cuts: array<u32, 97>;
    for (var i = 0u; i < count; i++) {
        let entry = deep_plans[base+1u+i];
        if entry.y == 0u {
            cuts[i+1u] = deep_starts[entry.x / 64u];
        }
    }

    var drawn = 0u;
    for (var rank = 0u; rank < count; rank++) {
        let run = deep_plans[base+1u+rank].z;
        let first = cuts[run];
        if run != 0u && first == 0u { return false; }
        var end = cuts[run+1u];
        if end == 0u {
            let entry = deep_plans[base+1u+run];
            end = first + entry.w - drawn % batch;
            if !deep_split_fits(entry.x, end, pairs, batch) {
                // MixedDepthRuns rejects this split. A complete depth-nine
                // tree has no fork, repeated root or underfilled layout,
                // so the reference then composites in traversal order.
                ranked.runs[0] = vec4u(0u, 0u, 1u, 0u);
                return true;
            }
            cuts[run+1u] = end;
        }
        if end < first { return false; }
        ranked.runs[run] = vec4u(first, drawn, count, 0u);
        drawn += end - first;
    }
    return drawn == deep_starts[256];
}
