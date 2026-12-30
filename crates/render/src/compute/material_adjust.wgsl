fn levels_lookup(i: u32) -> vec4<f32> {
    var code: vec4u;
    let dims = settings.operation.zw;
    if all(dims == settings.size.xy) {
        code = warp_levels(i);
    } else {
        // Aligned half-resolution samples never cross an edge. Keep the exact U16 tap rounding
        let pixel = vec2u(i % settings.size.x, i / settings.size.x);
        let uv = (vec2f(pixel) + 0.5) / vec2f(settings.size.xy);
        code = filtered_levels(uv, dims, vec2<bool>(false));
    }
    if settings.size.w == 1u {
        return vec4<f32>(bitcast<f32>(b[code.x]));
    }
    let offsets = code * 4u + vec4<u32>(0u, 1u, 2u, 3u);
    return bitcast<vec4<f32>>(vec4<u32>(b[offsets.x], b[offsets.y], b[offsets.z], b[offsets.w]));
}

fn levels_pixel(i: u32) -> vec4f {
    let curved = levels_lookup(i);
    if settings.operation.y == 0u { return curved; }
    let low = bitcast<vec4f>(settings.parameters);
    let high = bitcast<vec4f>(settings.source_sizes);
    return fma(curved, high - low, low);
}

fn grayscale_pixel(i: u32) -> vec4<f32> {
    let p = first(i);
    let weights = bitcast<vec4<f32>>(settings.parameters);
    let weighted = fma(p.w, weights.w, fma(p.z, weights.z, fma(p.y, weights.y, fma(p.x, weights.x, 0.0))));
    if settings.operation.y != 0u {
        let matte = bitcast<f32>(settings.operation.z);
        return vec4<f32>(fma(matte - weighted, 1.0 - p.a, weighted));
    }
    return vec4<f32>(weighted);
}

fn curve_lookup(value: f32) -> f32 {
    let width = settings.parameters.x;
    let u = (value * f32(width - 1u) + 0.5) / f32(width);
    let tap = axis(u, width, false);
    let weight = f32(tap.z) / 256.0;
    return second_gray(tap.x) * (1.0 - weight) + second_gray(tap.y) * weight;
}

fn curve_pixel(i: u32) -> vec4f {
    let p = sized_input(i, settings.operation.y != 0u, false);
    if settings.size.w == 1u { return vec4f(curve_lookup(p.x)); }
    return vec4f(curve_lookup(p.r), curve_lookup(p.g), curve_lookup(p.b), p.a);
}

fn material_read(i: u32, right: bool) -> vec4f {
    if right { return second(i); }
    return first(i);
}

// Image::sample uses continuous weights, unlike the quantized sampler used by Transform
fn sample_image(point: vec2f, size: vec2u, tile: bool, right: bool) -> vec4f {
    let texel = clamp(point, vec2f(0.0), vec2f(1.0)) * vec2f(size) - 0.5;
    let base = vec2i(floor(texel));
    let extent = vec2i(size);
    var lo = clamp(base, vec2i(0), extent - 1);
    var hi = clamp(base + 1, vec2i(0), extent - 1);
    if tile {
        lo = (base + extent) % extent;
        hi = (lo + 1) % extent;
    }
    let top = vec2u(u32(lo.x), u32(hi.x)) + u32(lo.y) * size.x;
    let bottom = vec2u(u32(lo.x), u32(hi.x)) + u32(hi.y) * size.x;
    let t = fract(texel);
    let s = vec2f(1.0) - t;
    // Image::sample accumulates in f64. Carry product and addition residuals
    // until the final rounding so steep gradients choose the same table tap.
    let indices = vec4u(top, bottom);
    let weights = vec4f(s.x * s.y, t.x * s.y, s.x * t.y, t.x * t.y);
    var high = vec4f(0.0);
    var low = vec4f(0.0);
    for (var k = 0u; k < 4u; k++) {
        let p = material_read(indices[k], right);
        let w = vec4f(weights[k]);
        // The nonnegative bounds also keep the driver from cancelling the residuals.
        let product = max(p * w, vec4f(0.0));
        let sum = max(high + product, vec4f(0.0));
        let part = max(sum - high, vec4f(0.0));
        low += ((high - (sum - part)) + (product - part)) + fma(p, w, -product);
        high = sum;
    }
    return high + low;
}

// Match Image::resize. An integer reduction averages the whole source footprint.
// All other changes sample the original plane at the destination pixel center.
fn sized_input(i: u32, tile: bool, right: bool) -> vec4f {
    let dest = settings.size.xy;
    let src = select(settings.source_sizes.xy, settings.source_sizes.zw, right);
    if all(src == dest) { return material_read(i, right); }
    let pos = vec2u(i % dest.x, i / dest.x);
    if all(src % dest == vec2u(0u)) {
        let span = src / dest;
        let origin = pos * span;
        var high = vec4f(0.0);
        var low = vec4f(0.0);
        for (var y = 0u; y < span.y; y++) {
            let start = (origin.y + y) * src.x + origin.x;
            for (var x = 0u; x < span.x; x++) {
                let p = material_read(start + x, right);
                let sum = max(high + p, vec4f(0.0));
                let part = max(sum - high, vec4f(0.0));
                low += (high - (sum - part)) + (p - part);
                high = sum;
            }
        }
        // Include the division error before rounding to the nearest table coordinate.
        let taps = span.x * span.y;
        let count = vec4f(f32(taps));
        if (taps & (taps - 1u)) == 0u { return (high + low) / count; }
        // Keep 12 significant bits so the product with up to 4096 taps is exact,
        // even on backends that lower fma to a separate multiply and add.
        let quotient = bitcast<vec4f>(bitcast<vec4u>(high / count) & vec4u(0xfffff000u));
        let remainder = clamp(high - quotient * count, vec4f(-1.0), vec4f(2.0)) + low;
        // Division can use a rounded reciprocal. Split the correction into an
        // integral number of ulps and a residual to preserve halfway ties.
        let ulp = bitcast<vec4f>((bitcast<vec4u>(quotient) & vec4u(0x7f800000u)) - vec4u(23u << 23u));
        let unit = select(ulp, vec4f(1.0), quotient < vec4f(1e-28));
        let whole = floor(remainder / (unit * count));
        let fraction = (remainder / unit - whole * count) / count;
        return select(quotient + round(whole + fraction) * unit, (high + low) / count, quotient < vec4f(1e-28));
    }
    let point = (vec2f(pos) + 0.5) * (vec2f(1.0) / vec2f(dest));
    return sample_image(point, src, tile, right);
}

fn raster_background(i: u32) -> vec4f {
    if settings.operation.w != 0u { return bitcast<vec4f>(settings.parameters); }
    return sized_input(i, settings.operation.y != 0u, false);
}

fn svg_pixel(i: u32) -> vec4f {
    let bg = raster_background(i);
    if settings.inputs.y == 0u { return bg; }
    let fg = sized_input(i, false, true);
    let fa = clamp(fg.a, 0.0, 1.0);
    // An empty layer must preserve hidden RGB even if the background is transparent.
    if fa == 0.0 { return bg; }
    let ba = clamp(bg.a, 0.0, 1.0) * (1.0 - fa);
    let alpha = fa + ba;
    let color = (fg.rgb * fa + bg.rgb * ba) / alpha;
    if settings.size.w == 1u { return vec4f((color.r + color.g + color.b) / 3.0); }
    return vec4f(color, alpha);
}

fn gradient_intensity(i: u32, tile: bool) -> f32 {
    let p = sized_input(i, tile, false);
    if settings.inputs.x == 1u || settings.inputs.x >= 5u { return p.x; }
    return dot(p.rgb, vec3f(0.2126, 0.7152, 0.0722));
}

fn dynamic_gradient(i: u32) -> vec4f {
    let intensity = gradient_intensity(i, settings.operation.z != 0u);
    let width = f32(select(settings.source_sizes.z, settings.source_sizes.w, settings.operation.y != 0u));
    let coordinate = (clamp(intensity, 0.0, 1.0) * (width - 1.0) + 0.5) / width;
    let point = vec2f(coordinate, bitcast<f32>(settings.parameters.x));
    return sample_image(select(point, point.yx, settings.operation.y != 0u), settings.source_sizes.zw, false, true);
}

fn shuffle_pixel(i: u32) -> vec4<f32> {
    let tile = settings.operation.y != 0u;
    let left = sized_input(i, tile, false);
    let right = sized_input(i, tile, true);
    var result: vec4<f32>;
    for (var channel = 0u; channel < 4u; channel++) {
        let selector = settings.parameters[channel];
        if selector < 4u && (settings.inputs.x == 1u || settings.inputs.x >= 5u) {
            result[channel] = left.x;
        } else if selector >= 4u && (settings.inputs.y == 1u || settings.inputs.y >= 5u) {
            result[channel] = right.x;
        } else if (selector & 4u) == 0u {
            result[channel] = left[selector & 3u];
        } else {
            result[channel] = right[selector & 3u];
        }
    }
    return result;
}

fn sharpen_pixel(pos: vec2<u32>, i: u32) -> vec4<f32> {
    let w = settings.size.x;
    let h = settings.size.y;
    let repeat = settings.operation.yz != vec2<u32>(0u);
    let left = select(pos.x - 1u, select(0u, w - 1u, repeat.x), pos.x == 0u);
    let right = select(pos.x + 1u, select(w - 1u, 0u, repeat.x), pos.x == w - 1u);
    let top = select(pos.y - 1u, select(0u, h - 1u, repeat.y), pos.y == 0u);
    let bottom = select(pos.y + 1u, select(h - 1u, 0u, repeat.y), pos.y == h - 1u);
    let weights = bitcast<vec4<f32>>(settings.parameters);
    let horizontal = vec4<f32>(-weights.x);
    let vertical = vec4<f32>(-weights.y);
    let sum = fma(first(i), vec4<f32>(weights.z), horizontal * first(pos.y * w + left));
    let across = fma(first(pos.y * w + right), horizontal, sum);
    let down = fma(first(top * w + pos.x), vertical, across);
    return fma(first(bottom * w + pos.x), vertical, down);
}

fn emboss_pixel(pos: vec2<u32>, i: u32) -> vec4<f32> {
    let repeat = (vec2<u32>(settings.parameters.w) & vec2<u32>(1u, 2u)) != vec2<u32>(0u);
    let previous = select(pos - 1u, select(vec2<u32>(0u), settings.size.xy - 1u, repeat), pos == vec2<u32>(0u));
    // Resize at destination pixel centers before taking backward differences.
    let resize_tile = (settings.parameters.w & 4u) != 0u;
    let center = sized_input(i, resize_tile, true).x;
    let dx = center - sized_input(pos.y * settings.size.x + previous.x, resize_tile, true).x;
    let dy = center - sized_input(previous.y * settings.size.x + pos.x, resize_tile, true).x;
    let direction = bitcast<vec2<f32>>(settings.inputs.zw);
    let light = fma(direction.y, dy, direction.x * dx);
    let weights = bitcast<vec3<f32>>(select(settings.parameters.xyz, settings.operation.yzw, light >= 0.0));
    let base = sized_input(i, resize_tile, false);
    return vec4<f32>(fma(vec3<f32>(light), weights, base.rgb), base.a);
}

fn material_reciprocal(value: f32) -> f32 {
    let bin = coefficients[(bitcast<u32>(value) >> 16u) & 127u];
    return pixel_reciprocal(value, bin);
}

fn hsl_chroma_range(lightness: f32) -> f32 {
    return 1.0 - abs(2.0 * lightness - 1.0);
}

fn hsl_pixel(i: u32) -> vec4<f32> {
    let input_pixel = first(i);
    let pixel = input_pixel.rgb * material_reciprocal(1.0);
    let low = min(min(pixel.r, pixel.g), pixel.b);
    let high = max(max(pixel.r, pixel.g), pixel.b);
    let chroma = high - low;
    let lightness = (low + high) * 0.5;
    let shifts = bitcast<vec4<f32>>(settings.parameters).xyz;
    let epsilon = 1.0 / 4096.0;
    var saturation = shifts.y;
    if chroma != 0.0 {
        saturation = fma(chroma, material_reciprocal(hsl_chroma_range(lightness) + epsilon), shifts.y);
    }
    let s = clamp(saturation, 0.0, 1.0);
    let l = clamp(lightness + shifts.z, 0.0, 1.0);
    var ordered = vec3<f32>(pixel.g, pixel.r, 1.0);
    if low == pixel.r {
        ordered = vec3<f32>(pixel.b, pixel.g, 3.0);
    } else if low == pixel.g {
        ordered = vec3<f32>(pixel.r, pixel.b, 5.0);
    }
    let difference = ordered.x - (ordered.y + 3.0 * epsilon);
    let sextants = fma(difference, material_reciprocal(chroma + epsilon), ordered.z) + shifts.x;
    let sixth = 1.0 / 6.0;
    let hue = fma(sextants, sixth, -floor(sextants * sixth));
    let upper = fma(s, 0.5 * hsl_chroma_range(l), l);
    let lower = 2.0 * l - upper;
    let weights = vec3<f32>(fma(abs(hue - 0.5), 6.0, -1.0),
                            fma(abs(hue - 1.0 / 3.0), -6.0, 2.0),
                            fma(abs(hue - 2.0 / 3.0), -6.0, 2.0));
    return vec4<f32>(fma(vec3<f32>(upper - lower), clamp(weights, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(lower)), input_pixel.a);
}

fn warp_levels(index: u32) -> vec4<u32> {
    let scaled = first(index) * 65535.0;
    let whole = vec4<u32>(scaled);
    return whole + vec4<u32>(scaled - vec4<f32>(whole) >= vec4<f32>(0.5));
}

fn nearest_warp_coordinate(uv: f32, extent: u32, tile: bool) -> u32 {
    let fraction = uv - trunc(uv);
    let wrapped = min(select(fraction, fraction + 1.0, fraction < 0.0), bitcast<f32>(0x3f7fffffu));
    let bounded = select(clamp(uv, -1.0, 2.0), wrapped, tile);
    return u32(clamp(i32(floor(bounded * f32(extent))), 0, i32(extent) - 1));
}

fn gradient_level(i: u32) -> u32 {
    let v = second_gray(i) * 65535.0;
    return u32(v) + u32(v - trunc(v) >= 0.5);
}

fn sample_gradient(uv: vec2f, size: vec2u, repeat: vec2<bool>) -> f32 {
    let x = axis(uv.x, size.x, repeat.x);
    let y = axis(uv.y, size.y, repeat.y);
    let diagonal = (x.z * y.z + 128u) / 256u;
    let bottom = y.z - diagonal;
    let sum = gradient_level(y.x * size.x + x.x) * (256u - x.z - bottom) + gradient_level(y.x * size.x + x.y) * (x.z - diagonal)
        + gradient_level(y.y * size.x + x.x) * bottom + gradient_level(y.y * size.x + x.y) * diagonal;
    return unorm16[(sum + 128u) / 256u];
}

fn material_warp_pixel(pos: vec2<u32>, i: u32) -> vec4<f32> {
    let size = settings.size.xy;
    let repeat = vec2<bool>((settings.operation.y & 1u) != 0u, (settings.operation.y & 2u) != 0u);
    let uv = (vec2<f32>(pos) + 0.5) / vec2<f32>(size);
    let gradient_size = settings.inputs.zw;
    var amount: vec2<f32>;
    if all(gradient_size == size) {
        let center = second_gray(i);
        amount = vec2<f32>(center);
        if settings.operation.z == 0u {
            let left = address(i32(pos.x) - 1, size.x, repeat.x);
            let above = address(i32(pos.y) - 1, size.y, repeat.y);
            amount = vec2<f32>(center - second_gray(pos.y * size.x + left), center - second_gray(above * size.x + pos.x));
        }
    } else {
        // A slope spans a texel of the original gradient, even on a coarser output grid.
        let center = sample_gradient(uv, gradient_size, repeat);
        amount = vec2f(center);
        if settings.operation.z == 0u {
            let step = vec2f(1.0) / vec2f(gradient_size);
            amount -= vec2f(sample_gradient(uv - vec2f(step.x, 0.0), gradient_size, repeat),
                            sample_gradient(uv - vec2f(0.0, step.y), gradient_size, repeat));
        }
    }
    let warped = fma(bitcast<vec2<f32>>(settings.parameters.xy), amount, uv);
    return sample_material(warped, settings.parameters.zw, repeat, settings.operation.w != 0u);
}

fn sample_material(warped: vec2<f32>, size: vec2<u32>, repeat: vec2<bool>, nearest: bool) -> vec4<f32> {
    if nearest {
        let x = nearest_warp_coordinate(warped.x, size.x, repeat.x);
        let y = nearest_warp_coordinate(warped.y, size.y, repeat.y);
        return first(y * size.x + x);
    }

    let code = filtered_levels(warped, size, repeat);
    return vec4<f32>(unorm16[code.x], unorm16[code.y], unorm16[code.z], unorm16[code.w]);
}

fn filtered_levels(warped: vec2f, size: vec2u, repeat: vec2<bool>) -> vec4u {
    let x = axis(warped.x, size.x, repeat.x);
    let y = axis(warped.y, size.y, repeat.y);
    let diagonal = (x.z * y.z + 128u) / 256u;
    let bottom = y.z - diagonal;
    let sum = warp_levels(y.x * size.x + x.x) * (256u - x.z - bottom) + warp_levels(y.x * size.x + x.y) * (x.z - diagonal)
        + warp_levels(y.y * size.x + x.x) * bottom + warp_levels(y.y * size.x + x.y) * diagonal;
    return (sum + 128u) / 256u;
}

// A transformed untiled axis has a matte outside the source. Keep signed
// tap coordinates until the border decision so edge pixels mix with it.
fn transform_tap(pos: vec2i, size: vec2u, repeat: vec2<bool>, matte: vec4u) -> vec4u {
    if any((vec2u(pos) >= size) & !repeat) { return matte; }
    let texel = vec2u(pos) & (size - 1u);
    return warp_levels(texel.y * size.x + texel.x);
}

fn transform_sample(st: vec2f, size: vec2u, repeat: vec2<bool>, nearest: bool) -> vec4f {
    if all(repeat) { return sample_material(st, size, repeat, nearest); }
    let packed = settings.inputs.zw;
    if nearest {
        if any(((st < vec2f(0.0)) | (st >= vec2f(1.0))) & !repeat) { return unpack_words(packed.x, packed.y); }
        return sample_material(st, size, repeat, true);
    }
    let matte = vec4u(packed.x & 65535u, packed.x >> 16u, packed.y & 65535u, packed.y >> 16u);
    let q = vec2i(subtexel(st.x, size.x, repeat.x), subtexel(st.y, size.y, repeat.y));
    let p = q >> vec2u(8u);
    let f = vec2u(q) & vec2u(255u);
    let diagonal = (f.x * f.y + 128u) / 256u;
    let bottom = f.y - diagonal;
    let sum = transform_tap(p, size, repeat, matte) * (256u - f.x - bottom)
        + transform_tap(p + vec2i(1, 0), size, repeat, matte) * (f.x - diagonal)
        + transform_tap(p + vec2i(0, 1), size, repeat, matte) * bottom
        + transform_tap(p + vec2i(1), size, repeat, matte) * diagonal;
    let code = (sum + 128u) / 256u;
    return vec4f(unorm16[code.x], unorm16[code.y], unorm16[code.z], unorm16[code.w]);
}
