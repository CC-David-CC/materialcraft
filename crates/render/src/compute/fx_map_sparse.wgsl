// A depth-three subtree holds 1 + 4 + ... + 1024 visits. The final root
// quadrant submits its depth-two parents before the second pair of groups
fn sparse_index(group: u32, local: u32) -> u32 {
    let digits = countOneBits(group) + countOneBits(group & 0xaaaaaaaau);
    let first = 3u + (group * 4096u - digits) / 3u;
    let slot = select(0u, 2u, group >= 48u);
    let parent = group % 4u == slot;
    if local == 0u && parent { return first - slot * 1365u - 1u; }
    return first + local - u32(parent);
}

fn sparse_count(draw: Draw) -> u32 {
    if draw.shape != settings.pattern || draw.depth < 2u || draw.depth > 8u || any(abs(draw.size) < vec2f(1e-8)) {
        atomicStore(&state.failed, 1u);
        return 0u;
    }
    if (bitcast<u32>(draw.alpha) & 0x7fffffffu) == 0u {
        atomicStore(&state.heads[64], 1u);
        return 0u;
    }
    let weight = settings.levels[draw.depth].z;
    let gain = draw.alpha * weight;
    let normal = vec3f(abs(draw.alpha), abs(weight), abs(gain));
    if !all(normal >= vec3f(1.17549435e-38)) || !all(normal <= vec3f(3.40282346e38)) {
        atomicStore(&state.failed, 1u);
        return 0u;
    }
    let radius = draw_radius(draw, draw_frame(draw));
    let copies = wrapped_span(draw.center, radius, vec2<bool>(settings.tiling != 0u)).count;
    if any(copies > vec2u(2u)) { atomicStore(&state.failed, 1u); return 0u; }
    return copies.x * copies.y;
}

// Match tile_runs::two_children::ranges. One invocation builds and sorts the
// nonempty ranges for copy_rank, rejecting splits outside the measured cases
var<private> bounds: array<u32, 65>;
var<private> run_count: u32;
var<private> submitted: u32;

fn emit_range(span: vec2u) {
    if span.x >= span.y { return; }
    if run_count >= 36u { atomicStore(&state.failed, 1u); return; }
    var at = run_count;
    while at > 0u {
        let previous = ranked.runs[at - 1u];
        if previous.x < span.x { break; }
        ranked.runs[at] = previous;
        at--;
    }
    ranked.runs[at] = vec4u(span.x, submitted, 0u, span.y);
    submitted += span.y - span.x;
    run_count++;
}

struct SparseLead {
    tail: vec2u,
    partner: vec2u,
    completion: vec2u,
    borrowed: vec2u,
}

fn sparse_lead(group: u32, partner: u32) -> SparseLead {
    let cut = bounds[group] + plans[0].info.y;
    var lead: SparseLead;
    lead.tail = vec2u(bounds[group], bounds[group + 8u]);
    lead.partner = vec2u(bounds[partner], bounds[partner + 2u]);
    if cut <= lead.tail.y {
        if cut < bounds[group + 6u] { atomicStore(&state.failed, 1u); }
        emit_range(vec2u(lead.tail.x, cut));
        lead.tail.x = cut;
    } else if partner != 0u {
        let split = lead.partner.x + (cut - lead.tail.y);
        if split >= bounds[partner + 1u] { atomicStore(&state.failed, 1u); }
        lead.completion = lead.tail;
        lead.borrowed = vec2u(lead.partner.x, split);
        lead.partner.x = split;
        lead.tail = vec2u(0u);
    }
    return lead;
}

fn complete_lead(lead: SparseLead) {
    emit_range(lead.completion);
    emit_range(lead.borrowed);
}

struct SparsePair {
    partner: vec2u,
    head: vec2u,
    remainder: vec2u,
    following: vec2u,
    extra: vec2u,
    last: vec2u,
    whole: u32,
}

fn sparse_pair(group: u32, partner: u32) -> SparsePair {
    let part = vec2u(bounds[partner], bounds[partner + 2u]);
    let batch = plans[0].info.y;
    let cut = bounds[group] + batch - (part.y - part.x);
    if part.y - part.x > batch || cut < bounds[group + 4u] || cut >= bounds[group + 7u] {
        atomicStore(&state.failed, 1u);
        return SparsePair();
    }
    let whole = u32(cut < bounds[group + 5u]) + u32(cut < bounds[group + 6u]);
    let end = bounds[group + 7u - whole];
    let following = bounds[group + min(7u, 8u - whole)];
    let last = bounds[group + 7u];
    return SparsePair(part, vec2u(bounds[group], cut), vec2u(cut, end),
        vec2u(end, following), vec2u(following, last), vec2u(last, bounds[group + 8u]), whole);
}

fn pair_head(pair: SparsePair) {
    emit_range(pair.partner);
    emit_range(pair.head);
}

fn pair_tail(pair: SparsePair) {
    emit_range(pair.remainder);
    emit_range(pair.last);
}

fn sparse_ranks() -> bool {
    // Only the sparse four-child layout requires an inactive draw.
    if settings.runs == 2u && atomicLoad(&state.heads[64]) == 0u { return false; }
    for (var group = 0u; group < 64u; group++) {
        bounds[group + 1u] = bounds[group] + atomicLoad(&state.heads[group]);
        ranked.starts[group / 4u][group % 4u] = bounds[group];
    }
    if bounds[64] > 98304u { return false; }

    let lead24 = sparse_lead(24u, 52u);
    let lead40 = sparse_lead(40u, 56u);
    var tail8 = sparse_lead(8u, 0u).tail;
    let pair0 = sparse_pair(0u, 58u);
    let pair16 = sparse_pair(16u, 50u);
    var pair32 = sparse_pair(32u, 54u);
    let early = max(pair0.whole, max(pair16.whole, pair32.whole)) == 2u;
    if early && (lead24.borrowed.y != 0u || lead40.borrowed.y != 0u) { return false; }

    pair_head(pair16);
    if pair16.whole == 0u { complete_lead(lead24); }
    if pair16.whole == 2u { pair_head(pair0); }
    pair_head(pair32);
    if pair32.whole == 0u { complete_lead(lead40); }
    if pair16.whole != 2u { pair_head(pair0); }
    if pair0.whole == 0u && pair16.whole != 0u { complete_lead(lead24); }
    if pair32.whole != 0u { complete_lead(lead40); }
    if pair0.whole != 0u && pair16.whole != 0u { complete_lead(lead24); }

    let batch = plans[0].info.y;
    let used = bounds[16] - bounds[8];
    if used < batch && pair16.whole == 2u && pair0.whole == 2u && pair32.extra.x < pair32.extra.y {
        let cut = pair32.extra.x + (batch - used);
        if cut > pair32.extra.y { return false; }
        emit_range(tail8);
        emit_range(vec2u(pair32.extra.x, cut));
        tail8 = vec2u(0u);
        pair32.extra.x = cut;
    }

    pair_tail(pair16);
    var after_next: vec2u;
    var after48: vec2u;
    var after56: vec2u;
    var after8: vec2u;
    if pair16.whole == 2u {
        emit_range(select(pair0.following, pair32.following, pair0.whole == 0u));
        pair_tail(pair32);
        pair_tail(pair0);
        if pair0.whole != 0u { emit_range(pair32.following); }
        if pair0.whole == 2u { after8 = pair32.extra; }
        else { after_next = pair32.extra; }
        after48 = pair16.extra;
        after56 = pair0.extra;
    } else if pair32.whole != 1u {
        emit_range(pair32.following);
        emit_range(pair0.following);
        pair_tail(pair32);
        emit_range(pair0.extra);
        pair_tail(pair0);
        after48 = pair32.extra;
    } else {
        emit_range(pair32.following);
        pair_tail(pair32);
        emit_range(pair0.following);
        pair_tail(pair0);
        after48 = pair0.extra;
    }

    emit_range(vec2u(bounds[60], bounds[62]));
    emit_range(pair16.following);
    emit_range(after_next);
    emit_range(vec2u(bounds[62], bounds[64]));
    emit_range(vec2u(bounds[48], bounds[50]));
    emit_range(after48);
    emit_range(lead40.tail);
    emit_range(lead40.partner);
    emit_range(after56);
    emit_range(lead24.tail);
    emit_range(lead24.partner);
    emit_range(tail8);
    emit_range(after8);

    if submitted != bounds[64] || run_count == 0u { return false; }
    // Missing or overlapping ranges would let two invocations write the same stamp
    var cursor = 0u;
    for (var i = 0u; i < run_count; i++) {
        if ranked.runs[i].x != cursor { return false; }
        cursor = ranked.runs[i].w;
    }
    ranked.runs[0].z = run_count;
    return true;
}
