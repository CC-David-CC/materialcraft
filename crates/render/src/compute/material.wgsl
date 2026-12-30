struct Settings {
    size: vec4<u32>, // Width, height, output precision, output channels
    inputs: vec4<u32>, // Gray float = 1, RGBA float = 2, RGBA16 = 3, RGBA8 = 4, gray16 = 5, gray8 = 6
    operation: vec4<u32>,
    parameters: vec4<u32>,
    source_sizes: vec4<u32>,
};

@group(0) @binding(0) var<uniform> settings: Settings;
@group(0) @binding(1) var<storage, read> a: array<u32>;
@group(0) @binding(2) var<storage, read> b: array<u32>;
@group(0) @binding(3) var<storage, read> mask: array<u32>;
@group(0) @binding(4) var<storage, read_write> destination: array<u32>;
@group(0) @binding(5) var<storage, read> unorm16: array<f32>;
@group(0) @binding(6) var<uniform> coefficients: array<vec4<i32>, 128>;

fn unpack_words(lo: u32, hi: u32) -> vec4<f32> {
    return vec4<f32>(unorm16[lo & 65535u], unorm16[lo >> 16u], unorm16[hi & 65535u], unorm16[hi >> 16u]);
}

// Replicating both bytes gives the exact U16 equivalent of an eight-bit code
fn unpack_byte(word: u32, index: u32) -> f32 {
    return unorm16[((word >> ((index & 3u) * 8u)) & 255u) * 257u];
}

fn unpack_bytes(word: u32) -> vec4<f32> {
    return vec4<f32>(unpack_byte(word, 0u), unpack_byte(word, 1u), unpack_byte(word, 2u), unpack_byte(word, 3u));
}

fn unpack_gray(word: u32, index: u32, mode: u32) -> f32 {
    if mode == 6u { return unpack_byte(word, index); }
    if mode == 5u { return unorm16[(word >> ((index & 1u) * 16u)) & 65535u]; }
    return bitcast<f32>(word);
}

fn gray_index(i: u32, mode: u32) -> u32 {
    return i >> (u32(mode >= 5u) + u32(mode == 6u));
}

fn first_gray(i: u32) -> f32 {
    return unpack_gray(a[gray_index(i, settings.inputs.x)], i, settings.inputs.x);
}

fn second_gray(i: u32) -> f32 {
    return unpack_gray(b[gray_index(i, settings.inputs.y)], i, settings.inputs.y);
}

fn first(i: u32) -> vec4<f32> {
    switch settings.inputs.x {
        case 0u: { return vec4<f32>(0.0); }
        case 1u, 5u, 6u: { return vec4<f32>(vec3<f32>(first_gray(i)), 1.0); }
        case 3u: { return unpack_words(a[2u * i], a[2u * i + 1u]); }
        case 4u: { return unpack_bytes(a[i]); }
        default: { return bitcast<vec4<f32>>(vec4<u32>(a[4u * i], a[4u * i + 1u], a[4u * i + 2u], a[4u * i + 3u])); }
    }
}

fn second(i: u32) -> vec4<f32> {
    switch settings.inputs.y {
        case 0u: { return vec4<f32>(0.0); }
        case 1u, 5u, 6u: { return vec4<f32>(vec3<f32>(second_gray(i)), 1.0); }
        case 3u: { return unpack_words(b[2u * i], b[2u * i + 1u]); }
        case 4u: { return unpack_bytes(b[i]); }
        default: { return bitcast<vec4<f32>>(vec4<u32>(b[4u * i], b[4u * i + 1u], b[4u * i + 2u], b[4u * i + 3u])); }
    }
}

fn blend_mask(i: u32) -> f32 {
    let layout_code = settings.inputs.z;
    var rgb: vec3f;
    switch layout_code {
        case 0u: { return 1.0; }
        case 1u, 5u, 6u: { return unpack_gray(mask[gray_index(i, layout_code)], i, layout_code); }
        case 3u: { rgb = unpack_words(mask[2u * i], mask[2u * i + 1u]).rgb; }
        case 4u: { rgb = unpack_bytes(mask[i]).rgb; }
        default: { rgb = bitcast<vec3f>(vec3u(mask[4u * i], mask[4u * i + 1u], mask[4u * i + 2u])); }
    }
    return dot(rgb, vec3f(0.2126, 0.7152, 0.0722));
}

fn blend_channel(mode: u32, bg: f32, fg: f32) -> f32 {
    switch mode {
        case 1u: { return bg + fg; }
        case 2u: { return bg - fg; }
        case 3u: { return fma(bg, fg, 0.0); }
        case 4u: { return (bg + 2.0 * fg) - 1.0; }
        case 5u: { return max(bg, fg); }
        case 6u: { return min(bg, fg); }
        case 8u: {
            // Divide uses the same finite sentinel as the CPU even for 0 / 0
            if fg == 0.0 { return 16777216.0; }
            return bg * material_reciprocal(fg);
        }
        case 9u, 15u: {
            if select(bg, fg, mode == 15u) < 0.5 { return 2.0 * bg * fg; }
            return 1.0 - 2.0 * (1.0 - bg) * (1.0 - fg);
        }
        case 10u: { return 1.0 - (1.0 - bg) * (1.0 - fg); }
        case 11u: {
            if fg <= 0.5 { return bg - (1.0 - 2.0 * fg) * bg * (1.0 - bg); }
            let d = select(sqrt(bg), ((16.0 * bg - 12.0) * bg + 4.0) * bg, bg <= 0.25);
            return bg + (2.0 * fg - 1.0) * (d - bg);
        }
        case 12u: { return abs(bg - fg); }
        case 13u: {
            if fg >= 1.0 { return select(0.0, 1.0, bg > 0.0); }
            return min(1.0, bg / (1.0 - fg));
        }
        case 14u: {
            if fg <= 0.0 { return select(0.0, 1.0, bg >= 1.0); }
            return 1.0 - min(1.0, (1.0 - bg) / fg);
        }
        default: { return fg; }
    }
}

fn blend_pixel(i: u32) -> vec4<f32> {
    let mode = settings.operation.y;
    let use_alpha = settings.operation.z != 0u;
    let interpretation = settings.operation.w;
    var fg: vec4f;
    if all(settings.source_sizes.xy == settings.size.xy) {
        fg = select(first(i), vec4f(0.0, 0.0, 0.0, 1.0), settings.inputs.x == 0u && settings.size.w == 1u);
    } else {
        // An aligned reduction in U16 has exactly the same tap rounding as a separate resize
        let pixel = vec2u(i % settings.size.x, i / settings.size.x);
        let uv = (vec2f(pixel) + 0.5) / vec2f(settings.size.xy);
        fg = sample_material(uv, settings.source_sizes.xy, vec2<bool>(false), false);
    }
    let bg = select(second(i), vec4f(0.0, 0.0, 0.0, 1.0), settings.inputs.y == 0u);
    var coverage = blend_mask(i);
    // Round the transparency before converting it back to coverage. A driver
    // can otherwise cancel the two subtractions across a U16 rounding boundary.
    let weighted = (mode <= 2u && interpretation == 0u) || ((mode >= 3u && mode <= 6u || mode == 8u) && interpretation != 2u);
    if weighted || mode == 3u || mode == 7u || mode == 8u { coverage = 1.0 - max(0.0, 1.0 - coverage); }
    let opacity = bitcast<f32>(settings.parameters.x) * coverage;
    if mode == 7u {
        return fma(bg, vec4<f32>(1.0 - opacity), fg * opacity);
    }

    let mixed = vec3f(blend_channel(mode, bg.r, fg.r), blend_channel(mode, bg.g, fg.g), blend_channel(mode, bg.b, fg.b));
    if weighted {
        let alpha = select(1.0 - max(0.0, 1.0 - fg.a), 1.0, interpretation == 1u);
        let source_weight = alpha * opacity;
        let background_weight = fma(-alpha, opacity, 1.0);
        let color = fma(bg.rgb, vec3<f32>(background_weight), mixed * source_weight);
        return vec4<f32>(color, select(bg.a, fma(1.0 - bg.a, max(0.0, fg.a * opacity), bg.a), use_alpha));
    }
    let t = opacity * fg.a;
    let combined = bg.a * (1.0 - t) + t;
    let premultiplied_copy = interpretation == 3u && mode == 0u;
    let alpha = select(bg.a, combined, use_alpha || interpretation == 2u || premultiplied_copy);
    var color = bg.rgb * (1.0 - t) + mixed * t;
    if interpretation == 1u {
        color = bg.rgb * (1.0 - opacity) + mixed * opacity;
    } else if interpretation == 2u {
        color = bg.rgb;
        if combined > 0.0 {
            let bounded = clamp(mixed, vec3f(0.0), vec3f(1.0));
            color = (bg.rgb * bg.a * (1.0 - t) + fg.rgb * t * (1.0 - bg.a) + bounded * bg.a * t) / combined;
        }
    } else if premultiplied_copy {
        color = bg.rgb * (1.0 - t) + fg.rgb * opacity;
    }
    return vec4f(color, alpha);
}

fn gradient_pixel(i: u32) -> vec4<f32> {
    let width = settings.parameters.x;
    let gray = gradient_intensity(i, settings.operation.y != 0u);
    let uv = (clamp(gray, 0.0, 1.0) * f32(width - 1u) + 0.5) / f32(width);
    let tap = axis(uv, width, false);
    let left = vec4<u32>(clamp(second(tap.x), vec4<f32>(0.0), vec4<f32>(1.0)) * 65535.0 + 0.5);
    let right = vec4<u32>(clamp(second(tap.y), vec4<f32>(0.0), vec4<f32>(1.0)) * 65535.0 + 0.5);
    let levels = (left * (256u - tap.z) + right * tap.z + 128u) / 256u;
    return vec4<f32>(unorm16[levels.x], unorm16[levels.y], unorm16[levels.z], unorm16[levels.w]);
}

// Native sqrt and division can be a few ulps off. Work in units of one
// significand bit, so the exact remainder fits in the low word of the
// products even though the products themselves need 48 bits.
fn normal_length(squared: f32) -> f32 {
    let bits = bitcast<u32>(squared);
    let exponent = (bits >> 23u) - 127u;
    let mantissa = (bits & 0x7fffffu) | 0x800000u;
    let shift = 23u + (exponent & 1u);
    var root = u32(round(sqrt(f32(mantissa) * f32(1u << shift))));
    // The squares of root +/- 0.5 lie a quarter unit past an integer.
    for (var k = 0u; k < 6u; k++) {
        let error = i32((mantissa << shift) - root * root);
        if error > i32(root) { root++; }
        else if error <= -i32(root) { root--; }
        else { break; }
    }
    return bitcast<f32>(((126u + (exponent >> 1u)) << 23u) + root);
}

fn normal_component(value: f32, divisor: f32) -> f32 {
    let bits = bitcast<u32>(abs(value));
    let denominator = bitcast<u32>(divisor);
    let a_mantissa = (bits & 0x7fffffu) | 0x800000u;
    let b_mantissa = (denominator & 0x7fffffu) | 0x800000u;
    let shift = 23u + u32(a_mantissa < b_mantissa);
    let exponent = i32(bits >> 23u) + 127 - i32(denominator >> 23u) - i32(shift - 23u);
    // Zero and subnormal components cannot affect the final bias of 0.5.
    if exponent <= 0 { return 0.0; }
    var q = u32(round(f32(a_mantissa) * f32(1u << shift) / f32(b_mantissa)));
    for (var k = 0u; k < 6u; k++) {
        let error = 2 * i32((a_mantissa << shift) - q * b_mantissa);
        if error > i32(b_mantissa) { q++; }
        else if error < -i32(b_mantissa) { q--; }
        else { break; }
    }
    let magnitude = bitcast<f32>((u32(exponent - 1) << 23u) + q);
    return select(magnitude, -magnitude, value < 0.0);
}

fn normal_pixel(pos: vec2<u32>, i: u32) -> vec4<f32> {
    let w = settings.size.x;
    let h = settings.size.y;
    let tile = settings.operation.z != 0u;
    let previous_x = select(pos.x - 1u, select(0u, w - 1u, tile), pos.x == 0u);
    let previous_y = select(pos.y - 1u, select(0u, h - 1u, tile), pos.y == 0u);
    let height = first_gray(i);
    let intensity = bitcast<f32>(settings.parameters.x);
    let nx = -(height - first_gray(pos.y * w + previous_x)) * intensity;
    let ny = (height - first_gray(previous_y * w + pos.x)) * intensity;
    // Round each square and their sum before adding the Z component.
    let squares = max(vec2f(nx, ny) * vec2f(nx, ny), vec2f(0.0));
    let length = normal_length(max(squares.x + squares.y, 0.0) + 1.0);
    let y = select(ny, -ny, settings.operation.y != 0u);
    let unit = vec3f(normal_component(nx, length), normal_component(y, length), normal_component(1.0, length));
    return vec4f(unit * 0.5 + 0.5, select(1.0, height, settings.operation.w != 0u));
}

@compute @workgroup_size(8, 8)
fn material(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= settings.size.xy) { return; }
    let i = id.y * settings.size.x + id.x;
    var pixel: vec4<f32>;
    switch settings.operation.x {
        case 0u: { pixel = blend_pixel(i); }
        case 1u: { pixel = gradient_pixel(i); }
        case 2u: { pixel = normal_pixel(id.xy, i); }
        case 3u: { pixel = levels_pixel(i); }
        case 5u: { pixel = grayscale_pixel(i); }
        case 6u: { pixel = shuffle_pixel(i); }
        case 20u: { pixel = text_pixel(id.xy, i); }
        case 7u: { pixel = sharpen_pixel(id.xy, i); }
        case 8u: { pixel = hsl_pixel(i); }
        case 9u: { pixel = material_warp_pixel(id.xy, i); }
        case 10u: {
            let uv = (vec2f(id.xy) + 0.5) / vec2f(settings.size.xy);
            let transform = bitcast<vec4f>(settings.parameters);
            let point = select(uv, uv.yx, (settings.operation.w & 2u) != 0u);
            let st = fma(point, transform.xy, vec2f(0.0)) + transform.zw;
            let repeat = vec2<bool>((settings.operation.w & 4u) != 0u, (settings.operation.w & 8u) != 0u);
            pixel = sample_material(st, settings.operation.yz, repeat, (settings.operation.w & 1u) != 0u);
        }
        case 15u: { pixel = first(i); }
        case 16u: {
            let uv = (vec2f(id.xy) + 0.5) / vec2f(settings.size.xy);
            let columns = bitcast<vec4f>(settings.parameters);
            // Match the CPU's rounded first column, fused second column and final translation
            let st = fma(columns.zw, vec2f(uv.y), columns.xy * uv.x) + bitcast<vec2f>(settings.operation.yz);
            let repeat = (vec2u(settings.operation.w) & vec2u(2u, 4u)) != vec2u(0u);
            pixel = transform_sample(st, settings.source_sizes.xy, repeat, (settings.operation.w & 1u) != 0u);
        }
        case 11u: { pixel = emboss_pixel(id.xy, i); }
        case 12u: { pixel = curve_pixel(i); }
        case 13u: { pixel = dynamic_gradient(i); }
        case 21u: { pixel = svg_pixel(i); }
        case 17u: { pixel = distance_pixel(id.xy, i); }
        case 19u: {
            pixel = sized_input(i, settings.operation.y != 0u, false);
            if settings.size.w == 1u && settings.inputs.x >= 2u && settings.inputs.x <= 4u {
                // Image::to_gray applies luminance after resizing. Preserve each rounded product.
                let rgb = max(pixel.rgb * vec3f(0.2126, 0.7152, 0.0722), vec3f(0.0));
                pixel.x = rgb.r + rgb.g + rgb.b;
            }
        }
        case 18u: {
            let uv = (vec2f(id.xy) + 0.5) * bitcast<vec2f>(settings.operation.yz);
            if settings.inputs.x == 0u {
                let cell = vec2u(uv * 8.0);
                let value = select(0.2, 0.8, (cell.x + cell.y) % 2u == 0u);
                pixel = vec4f(vec3f(value), 1.0);
            } else {
                if all(settings.source_sizes.xy == settings.size.xy) {
                    pixel = first(i);
                } else {
                    pixel = sample_material(uv, settings.source_sizes.xy, vec2<bool>(false), false);
                }
                // A bound RGB bitmap uses the arithmetic channel mean on its first gray level
                if settings.size.w == 1u && settings.inputs.x >= 2u && settings.inputs.x <= 4u {
                    let weight = 1.0 / 3.0;
                    pixel.x = fma(pixel.b, weight, fma(pixel.g, weight, pixel.r * weight));
                }
            }
        }
        case 14u: {
            let uv = (vec2f(id.xy) + 0.5) / vec2f(settings.size.xy);
            let weights = bitcast<vec4f>(settings.parameters);
            let tile = settings.operation.yz != vec2u(0);
            let before = sample_material(uv - weights.xy, settings.size.xy, tile, false);
            let after = sample_material(uv + weights.xy, settings.size.xy, tile, false);
            // Preserve the host tap order, including a reversed short horizontal projection
            pixel = fma(after, vec4f(weights.w), fma(first(i), vec4f(weights.z), before * weights.w));
        }
        default: { pixel = bitcast<vec4<f32>>(settings.parameters); }
    }
    let maximum = settings.size.z;
    if settings.size.w == 1u {
        destination[i] = bitcast<u32>(store_channel(pixel.x, maximum));
    } else {
        let r = store_code(pixel.r, maximum);
        let g = store_code(pixel.g, maximum);
        let b = store_code(pixel.b, maximum);
        let a = store_code(pixel.a, maximum);
        destination[2u * i] = r | (g << 16u);
        destination[2u * i + 1u] = b | (a << 16u);
    }
}
