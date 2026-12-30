struct Settings {
    // Width, height, thumbnail side, storage encoding
    size: vec4<u32>,
    // 1 writes the gray value (color as Rec. 709 luminance) as an unclamped f32 instead of RGBA8
    gray: u32,
}

@group(0) @binding(0) var<uniform> settings: Settings;
@group(0) @binding(1) var<storage, read> source: array<u32>;
@group(0) @binding(2) var<storage, read_write> picture: array<u32>;

fn sample_pixel(x: u32, y: u32) -> vec4<f32> {
    let i = y * settings.size.x + x;
    if settings.size.w == 0u {
        return vec4<f32>(vec3<f32>(bitcast<f32>(source[i])), 1.0);
    }

    if settings.size.w == 2u {
        let base = 4u * i;
        return bitcast<vec4<f32>>(vec4<u32>(source[base], source[base + 1u], source[base + 2u], source[base + 3u]));
    }

    let lo = source[2u * i];
    let hi = source[2u * i + 1u];
    return vec4<f32>(f32(lo & 65535u), f32(lo >> 16u), f32(hi & 65535u), f32(hi >> 16u)) / 65535.0;
}

// Integer bounds split a boundary texel between adjacent thumbnail cells
fn thumbnail_pixel(pos: vec2<u32>, extent: vec2<u32>) -> vec4<f32> {
    let start = pos * settings.size.xy;
    let end = start + settings.size.xy;
    let first = start / extent;
    let limit = (end - vec2<u32>(1u)) / extent + vec2<u32>(1u);
    var total = vec4<f32>(0.0);
    for (var y = first.y; y < limit.y; y++) {
        let sy = y * extent.y;
        let wy = min(end.y, sy + extent.y) - max(start.y, sy);
        var row = vec4<f32>(0.0);
        for (var x = first.x; x < limit.x; x++) {
            let sx = x * extent.x;
            let wx = min(end.x, sx + extent.x) - max(start.x, sx);
            row += sample_pixel(x, y) * f32(wx);
        }
        total += row * f32(wy);
    }
    return total / (f32(settings.size.x) * f32(settings.size.y));
}

// Relief reduction is admitted only for whole-number ratios on both axes
fn reduced_gray(pos: vec2<u32>, extent: vec2<u32>) -> f32 {
    let block = settings.size.xy / extent;
    let start = pos * block;
    var pixel: vec4<f32>;
    if all(block == vec2<u32>(1u)) {
        pixel = sample_pixel(start.x, start.y);
    } else {
        // Scale before summing so finite HDR values cannot overflow the intermediate box average
        let weight = 0.5 / (f32(block.x) * f32(block.y));
        var total = vec4<f32>(0.0);
        for (var y = 0u; y < block.y; y++) {
            for (var x = 0u; x < block.x; x++) {
                total += sample_pixel(start.x + x, start.y + y) * weight;
            }
        }

        // Round finite averages back into f32 range without hiding non-finite source values
        let half_max = bitcast<f32>(0x7effffffu);
        let exponent = bitcast<vec4<u32>>(total) & vec4<u32>(0x7f800000u);
        let finite = exponent != vec4<u32>(0x7f800000u);
        pixel = select(total, clamp(total, vec4(-half_max), vec4(half_max)), finite) * 2.0;
    }

    // Gray keeps its stored value and color uses Rec. 709 luminance after averaging
    return select(dot(pixel.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), pixel.r, settings.size.w == 0u);
}

@compute @workgroup_size(8, 8)
fn thumbnail(@builtin(global_invocation_id) id: vec3<u32>) {
    let extent = min(settings.size.xy, vec2<u32>(settings.size.z));
    if any(id.xy >= extent) { return; }
    let index = id.y * extent.x + id.x;
    if settings.gray == 1u {
        picture[index] = bitcast<u32>(reduced_gray(id.xy, extent));
        return;
    }

    let pixel = thumbnail_pixel(id.xy, extent);
    let rgba = vec4<u32>(clamp(pixel, vec4<f32>(0.0), vec4<f32>(1.0)) * 255.0 + 0.5);
    picture[index] = rgba.r | (rgba.g << 8u) | (rgba.b << 16u) | (rgba.a << 24u);
}
