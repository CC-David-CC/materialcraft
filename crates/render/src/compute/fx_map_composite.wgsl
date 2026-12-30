// Ordered blocks hold up to 96 Ki physical copies including wraps
// Two summary levels skip empty ranges without changing F32 addition order
var<workgroup> visits: array<atomic<u32>, 3072>;
var<workgroup> ranges: array<atomic<u32>, 96>;
var<workgroup> pages: array<atomic<u32>, 3>;

fn paint(index: u32, pixel: vec2u, prior: f32) -> f32 {
    let base = select(index * 4u, index, settings.runs != 0u);
    let encoded = stamps[base].copies;
    let first = select(base, encoded >> 8u, encoded > 255u);
    let n = encoded & 255u;
    var result = prior;
    for (var i = 0u; i < n; i++) {
        let stamp = stamps[first + i];
        let lower = vec2u(stamp.lower & 0xffffu, stamp.lower >> 16u);
        if any(pixel < lower) || any(pixel >= stamp.upper) { continue; }
        let local = stamp_uv(stamp.projection, pixel);
        if (stamp.projection.first.x & ROTATED_PLANE) != 0u && any(abs(local) > vec2f(1.0)) { continue; }
        let uv = clamp(local, vec2f(-1.0), vec2f(1.0));
        result = contribution(stamp, uv, pixel, result);
        if encoded <= 255u { return result; }
    }
    return result;
}

fn mark_visit(index: u32) {
    atomicOr(&visits[index >> 5u], 1u << (index & 31u));
    atomicOr(&ranges[index >> 10u], 1u << ((index >> 5u) & 31u));
    atomicOr(&pages[index >> 15u], 1u << ((index >> 10u) & 31u));
}

fn paint_visits(position: vec2u, base: u32, prior: f32) -> f32 {
    var result = prior;
    for (var page = 0u; page < 3u; page++) {
        var occupied = atomicLoad(&pages[page]);
        while occupied != 0u {
            let range = page * 32u + firstTrailingBit(occupied);
            occupied &= occupied - 1u;
            var words = atomicLoad(&ranges[range]);
            while words != 0u {
                let word = range * 32u + firstTrailingBit(words);
                words &= words - 1u;
                var bits = atomicLoad(&visits[word]);
                while bits != 0u {
                    let index = word * 32u + firstTrailingBit(bits);
                    bits &= bits - 1u;
                    result = paint(base + index, position, result);
                }
            }
        }
    }
    return result;
}

// Four successive ranges share the same workgroup memory. Each range starts
// with the exact floating-point accumulator left by the preceding draws
@compute @workgroup_size(8, 8)
fn composite_deep(@builtin(global_invocation_id) id: vec3u, @builtin(local_invocation_index) lane: u32) {
    let bin = id.xy >> settings.bin_shift;
    let tile = bin.y * settings.bin_columns + bin.x;
    var result = settings.background;
    let capacity = 98304u;
    for (var base = 0u; base < 4u * capacity; base += capacity) {
        if base != 0u {
            workgroupBarrier();
            for (var i = lane; i < 3072u; i += 64u) { atomicStore(&visits[i], 0u); }
            for (var i = lane; i < 96u; i += 64u) { atomicStore(&ranges[i], 0u); }
            if lane < 3u { atomicStore(&pages[lane], 0u); }
            workgroupBarrier();
        }
        if lane < 8u && atomicLoad(&state.failed) == 0u {
            var link = atomicLoad(&state.heads[8u * tile + lane]);
            while link != 0u {
                let item = links[link - 1u];
                if item.x - base < capacity { mark_visit(item.x - base); }
                link = item.y;
            }
        }
        workgroupBarrier();
        result = paint_visits(id.xy, base, result);
    }
    if (bitcast<u32>(result) & 0x7f800000u) == 0x7f800000u { atomicStore(&state.failed, 1u); }
    pixels[id.y * settings.dimensions.x + id.x] = result;
}

@compute @workgroup_size(8, 8)
fn composite(@builtin(global_invocation_id) id: vec3u, @builtin(local_invocation_index) lane: u32) {
    if lane < 8u && atomicLoad(&state.failed) == 0u {
        let bin = id.xy >> settings.bin_shift;
        let tile = bin.y * settings.bin_columns + bin.x;
        var link = atomicLoad(&state.heads[8u * tile + lane]);
        while link != 0u {
            let item = links[link - 1u];
            mark_visit(item.x);
            link = item.y;
        }
    }
    let wide = min(atomicLoad(&state.wide_count), 256u);
    for (var i = lane; i < wide; i += 64u) {
        mark_visit(state.wide_draws[i]);
    }
    workgroupBarrier();
    if atomicLoad(&state.failed) != 0u { return; }
    let pixel = id.y * settings.dimensions.x + id.x;
    let block = atomicLoad(&state.block);
    var result = select(pixels[pixel], settings.background, block == 1u && settings.has_background_image == 0u);
    result = paint_visits(id.xy, 0u, result);
    if (bitcast<u32>(result) & 0x7f800000u) == 0x7f800000u { atomicStore(&state.failed, 1u); }
    pixels[pixel] = result;
}

@compute @workgroup_size(8, 8)
fn finish(@builtin(global_invocation_id) id: vec3u) {
    let index = id.y * settings.dimensions.x + id.x;
    pixels[index] = fx_store(pixels[index], settings.maximum);
}
