// Observe the rounded distance to white before the driver can cancel the offsets
fn bitmap_coverage(sampled: f32, zero: u32) -> f32 {
    let distance = bitcast<f32>(bitcast<u32>(sampled - 1.0) ^ zero);
    return distance + 1.0;
}

fn input_texel(image: vec4<u32>, point: vec2<i32>, tiling: u32, border: bool) -> vec4<f32> {
    let size = vec2<i32>(image.yz);
    if border && (any(point < vec2<i32>(0)) || any(point >= size)) { return vec4<f32>(0.0); }
    var p = clamp(point, vec2<i32>(0), size - 1);
    if (tiling & 1u) != 0u { p.x = ((point.x % size.x) + size.x) % size.x; }
    if (tiling & 2u) != 0u { p.y = ((point.y % size.y) + size.y) % size.y; }
    let channels = image.w & 7u;
    let offset = image.x + (u32(p.y) * image.y + u32(p.x)) * channels;
    if channels == 1u { return vec4<f32>(vec3<f32>(atlas_texel(offset)), 1.0); }
    return vec4<f32>(atlas_texel(offset), atlas_texel(offset + 1u), atlas_texel(offset + 2u), atlas_texel(offset + 3u));
}

// Align the four significands to the largest exponent, keeping four guard bits.
// Split the signed 36-bit sum at the binary point of the eight-bit weights.
fn filter_f32(bits: vec4u, weights: vec4u, largest: u32) -> f32 {
    let exponent = i32(largest >> 23u);
    let normalize = select(0, i32(countLeadingZeros(largest)) - 8, exponent == 0);
    let shared_exp = max(exponent, 1) - normalize;
    var high = 0;
    var low = 0;
    for (var i = 0u; i < 4u; i++) {
        if weights[i] == 0u { continue; }
        let source = i32((bits[i] >> 23u) & 255u);
        let shift = shared_exp - max(source, 1) - 4;
        if shift >= 24 { continue; }
        let fraction = (bits[i] & 0x7fffffu) | select(0u, 0x800000u, source != 0);
        let aligned = (fraction << u32(max(-shift, 0))) >> u32(max(shift, 0));
        let weight = select(i32(weights[i]), -i32(weights[i]), bits[i] >= 0x80000000u);
        high += i32(aligned >> 8u) * weight;
        low += i32(aligned & 255u) * weight;
    }
    high += low >> 8u;
    low &= 255;
    let sign = select(0u, 0x80000000u, high < 0);
    if high < 0 {
        high = -high - i32(low != 0);
        low = (-low) & 255;
    }
    if high == 0 && low == 0 { return 0.0; }

    // Round once, ties away from zero. A subnormal uses the minimum F32 unit
    let top = select(31 - i32(countLeadingZeros(u32(low))), 39 - i32(countLeadingZeros(u32(high))), high != 0);
    let shift = max(max(top - 23, 13 - shared_exp), 0);
    var rounded: u32;
    if shift >= 8 {
        let carry = u32(shift == 8 && low >= 128);
        let rounding = select(0u, 1u << u32(max(shift - 9, 0)), shift > 8);
        rounded = ((u32(high) + rounding) >> u32(shift - 8)) + carry;
    } else {
        let value = (u32(high) << 8u) | u32(low);
        let rounding = select(0u, 1u << u32(max(shift - 1, 0)), shift > 0);
        rounded = (value + rounding) >> u32(shift);
    }
    if rounded == 0u { return bitcast<f32>(sign); }
    let left = min(i32(countLeadingZeros(rounded)) - 8, shared_exp + shift - 13);
    let significand = rounded << u32(max(left, 0));
    let biased = shared_exp + shift - 13 - max(left, 0);
    return bitcast<f32>(sign | ((u32(biased) << 23u) + significand));
}

fn filter_values(image: vec4<u32>, a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, d: vec4<f32>, weights: vec4<u32>) -> vec4<f32> {
    if (image.w & 8u) != 0u {
        // Match the source sampler's f32 accumulation, including its rounding before division
        let av = floor(clamp(a, vec4<f32>(0.0), vec4<f32>(1.0)) * 65535.0 + 0.5);
        let bv = floor(clamp(b, vec4<f32>(0.0), vec4<f32>(1.0)) * 65535.0 + 0.5);
        let cv = floor(clamp(c, vec4<f32>(0.0), vec4<f32>(1.0)) * 65535.0 + 0.5);
        let dv = floor(clamp(d, vec4<f32>(0.0), vec4<f32>(1.0)) * 65535.0 + 0.5);
        let sum = ((av * f32(weights.x) + bv * f32(weights.y)) + cv * f32(weights.z)) + dv * f32(weights.w);
        let code = vec4<u32>(floor(sum / 256.0 + 0.5));
        return vec4<f32>(unorm16[code.x], unorm16[code.y], unorm16[code.z], unorm16[code.w]);
    }
    if weights.x == 256u { return a; }
    if weights.y == 256u { return b; }
    if weights.z == 256u { return c; }
    if weights.w == 256u { return d; }
    {
        var result: vec4<f32>;
        for (var channel = 0u; channel < 4u; channel++) {
            let values = vec4<f32>(a[channel], b[channel], c[channel], d[channel]);
            let taps = select(vec4<f32>(0.0), values, weights != vec4<u32>(0u));
            let bits = bitcast<vec4u>(taps);
            let absolute_bits = bits & vec4u(0x7fffffffu);
            let largest = max(max(absolute_bits.x, absolute_bits.y), max(absolute_bits.z, absolute_bits.w));
            if largest >= 0x7f800000u {
                let products = taps * (vec4f(weights) / 256.0);
                result[channel] = ((products.x + products.y) + products.z) + products.w;
                continue;
            }
            if largest == 0u {
                let negative = (bitcast<vec4<u32>>(values) & vec4<u32>(0x80000000u)) != vec4<u32>(0u);
                result[channel] = bitcast<f32>(select(0u, 0x80000000u, all(negative | (weights == vec4<u32>(0u)))));
                continue;
            }
            if (image.w >> 4u) != 1u {
                result[channel] = filter_f32(bits, weights, largest);
                continue;
            }
            // Half precision taps fit their four guard bits and eight-bit weights in a signed word
            let exponent = i32(largest >> 23u) - 127;
            let scale = exp2(f32(14 - exponent));
            let fixed = vec4<i32>(trunc(taps * scale)) * vec4<i32>(weights);
            let sum = ((fixed.x + fixed.y) + fixed.z) + fixed.w;
            let absolute = u32(abs(sum));
            if absolute == 0u { result[channel] = 0.0; continue; }
            let shift = u32(max(max(i32(31u - countLeadingZeros(absolute)) - 10, -2 - exponent), 0));
            var stored = absolute;
            if shift != 0u { stored = ((absolute + (1u << (shift - 1u))) >> shift) << shift; }
            result[channel] = select(1.0, -1.0, sum < 0) * (f32(stored) / (256.0 * scale));
        }
        return result;
    }
}

fn filter_axis(uv: f32, extent: u32, tile: bool) -> vec2<i32> {
    let bounded = select(clamp(uv, -1.0, 2.0), uv - trunc(uv), tile);
    let scaled = bounded * f32(extent * 256u);
    let whole = i32(scaled);
    let tail = scaled - f32(whole);
    let q = whole + i32(tail >= 0.5) - i32(tail < -0.5) - 128;
    return vec2<i32>(q >> 8u, q & 255);
}

fn filtered_input(image: vec4<u32>, uv: vec2<f32>, tiling: u32, border: bool) -> vec4<f32> {
    let x = filter_axis(uv.x, image.y, (tiling & 1u) != 0u);
    let y = filter_axis(uv.y, image.z, (tiling & 2u) != 0u);
    let diagonal = (u32(x.y * y.y) + 128u) / 256u;
    let bottom = u32(y.y) - diagonal;
    let weights = vec4<u32>(256u - u32(x.y) - bottom, u32(x.y) - diagonal, bottom, diagonal);
    return filter_values(image,
        input_texel(image, vec2<i32>(x.x, y.x), tiling, border), input_texel(image, vec2<i32>(x.x + 1, y.x), tiling, border),
        input_texel(image, vec2<i32>(x.x, y.x + 1), tiling, border), input_texel(image, vec2<i32>(x.x + 1, y.x + 1), tiling, border), weights);
}

fn derivative_truncate(value: f32) -> f32 { return bitcast<f32>(bitcast<u32>(value) & 0xffffc000u); }
fn derivative_parts(value: f32) -> vec2<f32> {
    let bits = bitcast<u32>(value);
    return vec2<f32>(f32(512u + ((bits >> 14u) & 511u)), bitcast<f32>(bits & 0x7f800000u) / 512.0);
}
fn axis_footprint(v: vec2<f32>) -> f32 {
    let minor = derivative_parts(min(abs(v.x), abs(v.y)));
    return max(abs(v.x), abs(v.y)) + f32((11u * u32(minor.x) + 4u) >> 5u) * minor.y;
}
fn diagonal_align(value: f32, shared_exponent: u32) -> f32 {
    let gap = shared_exponent - ((bitcast<u32>(value) >> 23u) & 255u);
    if gap <= 1u { return value; }
    if gap <= 10u { return bitcast<f32>(bitcast<u32>(value) & (0xffffffffu << (13u + gap))); }
    return 0.0;
}
fn diagonal_pair(a: f32, b: f32) -> vec2<f32> {
    let shared_exponent = max((bitcast<u32>(a) >> 23u) & 255u, (bitcast<u32>(b) >> 23u) & 255u);
    let x = diagonal_align(a, shared_exponent); let y = diagonal_align(b, shared_exponent);
    return vec2<f32>(x + y, x - y);
}
fn diagonal_footprint(u: f32, v: f32) -> f32 {
    let major = max(abs(u), abs(v));
    let unit = derivative_parts(major).y;
    let minor = derivative_parts(min(abs(u), abs(v)));
    let weighted_major = derivative_truncate(derivative_truncate(major) * (11.0 / 16.0) + unit * 0.25);
    return weighted_major + f32((121u * u32(minor.x) + 32u) >> 9u) * minor.y;
}
fn image_mip(size: vec2<u32>, dx: vec2<f32>, dy: vec2<f32>) -> u32 {
    let x = vec2<f32>(derivative_truncate(dx.x * f32(size.x)), derivative_truncate(dx.y * f32(size.y)));
    let y = vec2<f32>(derivative_truncate(dy.x * f32(size.x)), derivative_truncate(dy.y * f32(size.y)));
    let u = diagonal_pair(x.x, y.x); let v = diagonal_pair(x.y, y.y);
    let diagonal = max(diagonal_footprint(u.x, v.x), diagonal_footprint(u.y, v.y));
    let bits = bitcast<u32>(max(max(axis_footprint(x), axis_footprint(y)), max(diagonal, 1.0)));
    return min((bits >> 23u) - 127u + u32((bits & 0x7fffffu) >= (53u << 16u)), 13u);
}
