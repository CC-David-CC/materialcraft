// Each pass reads the previous site indices and writes a disjoint plane.
// The last word carries the empty-mask flag used by an open field with a source.
@group(0) @binding(7) var<storage, read_write> next_sites: array<atomic<u32>>;
const NO_SITE = 0xffffffffu;

fn site_delta(pixel: u32, site: u32, extent: u32, tiled: bool, units: f32) -> f32 {
    // At power-of-two extents only a one-texel axis can tie, rounding 32767.5 to 32768
    let word = ((2u * site + 1u) * 65535u + extent) / (2u * extent);
    let origin = select(0.0, 0.5, tiled);
    let center = (unorm16[word] - origin) * f32(extent);
    let delta = abs((f32(pixel) + 0.5 - origin * f32(extent)) - center);
    return select(delta, min(delta, f32(extent) - delta), tiled) * units;
}

fn site_distance_squared(pos: vec2u, site: u32) -> f32 {
    let size = settings.size.xy;
    let tile = settings.operation.y;
    let units = bitcast<vec2f>(settings.parameters.xy);
    let dx = site_delta(pos.x, site % size.x, size.x, (tile & 1u) != 0u, units.x);
    let dy = site_delta(pos.y, site / size.x, size.y, (tile & 2u) != 0u, units.y);
    switch settings.operation.z {
        case 1u: { return (dx + dy) * (dx + dy); }
        case 2u: { return max(dx, dy) * max(dx, dy); }
        default: { return fma(dy, dy, dx * dx); }
    }
}

@compute @workgroup_size(8, 8)
fn distance_sites(@builtin(global_invocation_id) id: vec3u) {
    let size = settings.size.xy;
    if any(id.xy >= size) { return; }
    let i = id.y * size.x + id.x;
    let count = size.x * size.y;
    if settings.inputs.w != 0u {
        let active_site = first(i).x >= 0.5;
        atomicStore(&next_sites[i], select(NO_SITE, i, active_site));
        if active_site && settings.inputs.y != 0u && settings.operation.y == 0u {
            atomicStore(&next_sites[count], 1u);
        }
        return;
    }
    if i == 0u { atomicStore(&next_sites[count], mask[count]); }
    var best = mask[i];
    if best != i {
        var nearest = 3.402823e38;
        if best != NO_SITE { nearest = site_distance_squared(id.xy, best); }
        // Preserve the current winner on ties and visit opposing axial pairs before diagonals
        let d = bitcast<vec4i>(settings.source_sizes);
        let offsets = array<vec2i, 8>(vec2i(d.y, 0), vec2i(d.x, 0), vec2i(0, d.w), vec2i(0, d.z),
            d.yw, d.xz, d.yz, d.xw);
        let tiled = (vec2u(settings.operation.y) & vec2u(1u, 2u)) != vec2u(0);
        for (var k = 0u; k < 8u; k++) {
            let neighbor = vec2u(vec2i(id.xy) + offsets[k]);
            if (neighbor.x >= size.x && !tiled.x) || (neighbor.y >= size.y && !tiled.y) { continue; }
            let wrapped = neighbor & (size - 1u);
            let candidate = mask[wrapped.y * size.x + wrapped.x];
            if candidate != NO_SITE && candidate != best {
                let squared = site_distance_squared(id.xy, candidate);
                if squared < nearest {
                    nearest = squared;
                    best = candidate;
                }
            }
        }
    }
    atomicStore(&next_sites[i], best);
}

fn site_sqrt(value: f32) -> f32 {
    let bits = bitcast<u32>(value);
    let parity = ((bits >> 23u) - 127u) & 1u;
    let bin = coefficients[parity * 64u + ((bits >> 17u) & 63u)];
    return pixel_sqrt(value, bin);
}

fn distance_pixel(pos: vec2u, i: u32) -> vec4f {
    let site = mask[i];
    let tiled = settings.operation.y != 0u;
    let source = settings.inputs.y != 0u;
    if source && !tiled && mask[settings.size.x * settings.size.y] == 0u { return second(0u); }

    let radius = bitcast<f32>(settings.parameters.z);
    let inverse = bitcast<f32>(settings.parameters.w);
    var index = i;
    var weight = 0.0;
    if radius > 0.0 && site != NO_SITE {
        if site == i {
            weight = 1.0;
        } else {
            let distance = site_sqrt(site_distance_squared(pos, site));
            if distance < radius { index = site; }
            weight = clamp(fma(-distance, inverse, 1.0), 0.0, 1.0);
            if source && !tiled { weight = clamp(1.0 - distance * inverse, 0.0, 1.0); }
            if source && tiled { weight = 1.0 - max(0.0, 1.0 - weight); }
        }
    }
    if !source { return vec4f(vec3f(weight), 1.0); }
    let pixel = second(index);
    if settings.operation.w == 0u { return pixel; }
    if settings.size.w == 1u { return vec4f(pixel.x * weight); }
    return vec4f(pixel.rgb, pixel.a * weight);
}
