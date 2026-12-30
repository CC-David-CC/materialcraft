struct Settings {
    size: vec4<u32>,
    offsets: vec4<u32>,
    background: vec4<f32>,
    reserved: vec4<u32>,
}
struct Stamp {
    bounds: vec4<u32>,
    u: vec4<f32>,
    v: vec4<f32>,
    shape: vec4<u32>,
    tint: vec4<f32>,
    image: vec4<u32>,
    coordinates: u32,
}
@group(0) @binding(0) var<uniform> settings: Settings;
@group(0) @binding(2) var<storage, read> texels: array<f32>;
@group(0) @binding(3) var<storage, read_write> output: array<u32>;
@group(0) @binding(4) var<storage, read> unorm16: array<f32>;

fn words(i: u32) -> vec4<u32> { return vec4<u32>(metadata.items[i], metadata.items[i + 1u], metadata.items[i + 2u], metadata.items[i + 3u]); }
fn descriptor(slot: u32) -> vec4<u32> { return words(settings.offsets.y + slot * 4u); }
fn stamp_at(i: u32) -> Stamp {
    let start = i * 64u;
    return Stamp(words(start), bitcast<vec4<f32>>(words(start + 4u)), bitcast<vec4<f32>>(words(start + 8u)), words(start + 12u), bitcast<vec4<f32>>(words(start + 16u)), words(start + 20u), start + 24u);
}
fn wide_sum(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    let sum = a.x + b.x;
    let portion = sum - a.x;
    let error = ((a.x - (sum - portion)) + (b.x - portion)) + (a.y + b.y);
    let high = sum + error;
    return vec2<f32>(high, error - (high - sum));
}
fn wide_product(a: f32, b: f32) -> vec2<f32> { let high = a * b; return vec2<f32>(high, fma(a, b, -high)); }
fn coordinate_at(start: u32, pixel: vec2<u32>, aligned: bool) -> f32 {
    let origin = bitcast<vec4<f32>>(words(start));
    let pairs = bitcast<vec4<f32>>(words(start + 4u));
    let quantization = bitcast<vec4<f32>>(words(start + 8u));
    var value: vec2<f32>;
    if aligned {
        value = wide_sum(origin.xy, wide_product(f32(pixel.x), origin.z));
        value = wide_sum(value, wide_product(f32(pixel.y), origin.w));
        if value.x < 0.0 { value = wide_sum(value, vec2<f32>(quantization.x, 0.0)); }
    } else {
        let offset = vec2<f32>(pixel) + 0.5 - quantization.zw;
        let y_term = wide_sum(wide_product(offset.y, origin.w), vec2<f32>(pairs[2u + (pixel.y & 1u)], 0.0));
        value = wide_sum(origin.xy, wide_product(offset.x, origin.z));
        value = wide_sum(value, vec2<f32>(pairs[pixel.x & 1u], 0.0));
        value = wide_sum(value, y_term);
        let units = value * quantization.y;
        let high = trunc(units.x);
        let low = floor((units.x - high) + units.y);
        var integer = wide_sum(vec2<f32>(high, 0.0), vec2<f32>(low, 0.0));
        if value.x < 0.0 { integer = wide_sum(integer, vec2<f32>(1.0, 0.0)); }
        value = integer * quantization.x;
    }
    let rounded = value.x + value.y;
    let remainder = (value.x - rounded) + value.y;
    if (rounded > 0.0 && remainder < 0.0) || (rounded < 0.0 && remainder > 0.0) { return bitcast<f32>(bitcast<u32>(rounded) - 1u); }
    return rounded;
}
fn local_at(stamp: Stamp, p: vec2<f32>) -> vec2<f32> {
    if stamp.image.w == 1u { return vec2<f32>(fixed_coordinate(stamp.coordinates, vec2<u32>(p)), fixed_coordinate(stamp.coordinates + 16u, vec2<u32>(p))); }
    let aligned = (stamp.shape.w & 1u) != 0u;
    return vec2<f32>(coordinate_at(stamp.coordinates, vec2<u32>(p), aligned), coordinate_at(stamp.coordinates + 12u, vec2<u32>(p), aligned));
}

// Large projected spans use pattern-space coverage. An aligned shared edge belongs to the preceding stamp
fn footprint_local(stamp: Stamp, p: vec2<f32>) -> vec3<f32> {
    let region = bitcast<vec4<f32>>(words(stamp.coordinates));
    let frame = bitcast<vec4<f32>>(words(stamp.coordinates + 4u));
    let axes = bitcast<vec4<f32>>(words(stamp.coordinates + 8u));
    let point = region.xy + (p + 0.5) / vec2<f32>(settings.size.xy) * region.zw;
    let delta = point - frame.xy;
    let local = vec2<f32>(delta.x * axes.x + delta.y * axes.y, -delta.x * axes.y + delta.y * axes.x) * 2.0 / frame.zw;
    var inside = all(local > vec2<f32>(-1.0)) && all(local <= vec2<f32>(1.0));
    if axes.x == 0.0 || axes.y == 0.0 {
        inside = all(point > frame.xy - axes.zw) && all(delta <= axes.zw);
    }
    return vec3<f32>(local, select(0.0, 1.0, inside));
}

fn add_words(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> { let low = a.x + b.x; return vec2<u32>(low, a.y + b.y + u32(low < a.x)); }
fn negate_words(a: vec2<u32>) -> vec2<u32> { return add_words(~a, vec2<u32>(1u, 0u)); }
fn multiply_words(a: vec2<u32>, b: u32) -> vec2<u32> {
    let first = (a.x & 65535u) * (b & 65535u);
    let second = (a.x >> 16u) * (b & 65535u) + (first >> 16u);
    let third = (a.x & 65535u) * (b >> 16u) + (second & 65535u);
    let high = (a.x >> 16u) * (b >> 16u) + (second >> 16u) + (third >> 16u) + a.y * b;
    return vec2<u32>((third << 16u) | (first & 65535u), high);
}
fn signed_word(value: u32) -> vec2<u32> { return vec2<u32>(value, select(0u, 0xffffffffu, (value & 0x80000000u) != 0u)); }
fn half_steps(step: vec2<u32>, pixel: u32, origin: u32) -> vec2<u32> {
    let distance = i32(pixel) * 2 + 1 - i32(origin) * 2;
    let product = multiply_words(step, u32(abs(distance)));
    if distance < 0 { return negate_words(product); }
    return product;
}
// Match each CPU addition at 53 significant bits, rounding ties to even
fn round_plane(value: vec2<u32>) -> vec2<u32> {
    var high = value.y;
    if (high & 0x80000000u) != 0u { high = negate_words(value).y; }
    if high < (1u << 21u) { return value; }
    let shift = 11u - countLeadingZeros(high);
    let halfway = 1u << (shift - 1u);
    let bias = halfway - 1u + ((value.x >> shift) & 1u);
    let rounded = add_words(value, vec2<u32>(bias, 0u));
    return vec2<u32>(rounded.x & (0xffffffffu << shift), rounded.y);
}
fn fixed_coordinate(start: u32, pixel: vec2<u32>) -> f32 {
    let a = words(start); let b = words(start + 4u); let c = words(start + 8u);
    let x_pair = signed_word(b[2u + (pixel.x & 1u)]);
    let y_pair = signed_word(c[pixel.y & 1u]);
    var value: vec2<u32>;
    if (c.w & 512u) != 0u {
        let origin = words(start + 12u);
        let x = round_plane(add_words(a.xy, half_steps(a.zw, pixel.x, origin.x)));
        let y = round_plane(add_words(half_steps(b.xy, pixel.y, origin.y), y_pair));
        value = round_plane(add_words(round_plane(add_words(x, x_pair)), y));
    } else {
        value = add_words(add_words(a.xy, multiply_words(a.zw, pixel.x)), multiply_words(b.xy, pixel.y));
        value = add_words(add_words(value, x_pair), y_pair);
    }
    let shift = c.w & 255u;
    let negative = (value.y & 0x80000000u) != 0u;
    if (c.w & 256u) == 0u {
        if shift != 0u { value = vec2<u32>((value.x >> shift) | (value.y << (32u - shift)), bitcast<u32>(bitcast<i32>(value.y) >> shift)); }
        if negative { value = add_words(value, vec2<u32>(1u, 0u)); }
        if shift != 0u { value = vec2<u32>(value.x << shift, (value.y << shift) | (value.x >> (32u - shift))); }
    } else if negative { value = add_words(value, vec2<u32>(1u << shift, 0u)); }
    let sign = value.y & 0x80000000u;
    if sign != 0u { value = negate_words(value); }
    if all(value == vec2<u32>(0u)) { return 0.0; }
    var leading = 31u - countLeadingZeros(value.x);
    if value.y != 0u { leading = 63u - countLeadingZeros(value.y); }
    var mantissa = value.x;
    if leading > 23u {
        let remove = leading - 23u;
        if remove >= 32u { mantissa = value.y >> (remove - 32u); }
        else { mantissa = (value.x >> remove) | (value.y << (32u - remove)); }
    } else { mantissa <<= 23u - leading; }
    let exponent = bitcast<i32>(c.z) + i32(leading);
    if exponent < -126 {
        let remove = u32(-126 - exponent);
        return bitcast<f32>(sign | select(mantissa >> min(remove, 31u), 0u, remove >= 32u));
    }
    return bitcast<f32>(sign | (u32(exponent + 127) << 23u) | (mantissa & 0x7fffffu));
}
fn image_sample(stamp: Stamp, local: vec2<f32>, pixel: vec2<u32>) -> vec4<f32> {
    var image = descriptor(stamp.image.x);
    if image.w == 0u { return vec4<f32>(0.0); }
    if stamp.image.y == 0u {
        var level: u32;
        if stamp.image.w == 2u {
            let gradients = bitcast<vec4<f32>>(words(stamp.coordinates + 12u));
            level = image_mip(image.yz, gradients.xy, gradients.zw);
        } else {
            let quad = vec2<f32>(pixel & vec2<u32>(0xfffffffeu));
            let origin = local_at(stamp, quad) * 0.5 + 0.5;
            let dx = local_at(stamp, quad + vec2<f32>(1.0, 0.0)) * 0.5 + 0.5 - origin;
            let dy = local_at(stamp, quad + vec2<f32>(0.0, 1.0)) * 0.5 + 0.5 - origin;
            level = image_mip(image.yz, dx, dy);
        }
        for (var i = 0u; i < level && any(image.yz > vec2<u32>(1u)); i++) {
            image.x += image.y * image.z * (image.w & 7u);
            image.y = (image.y + 1u) / 2u;
            image.z = (image.z + 1u) / 2u;
        }
    }
    let uv = local * 0.5 + 0.5;
    if stamp.image.y == 2u {
        if any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) { return vec4<f32>(0.0); }
        return input_texel(image, vec2<i32>(uv * vec2<f32>(image.yz)), 0u, false);
    }
    return filtered_input(image, uv, 0u, true);
}

@compute @workgroup_size(8, 8)
fn cook_fx_map(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) group_id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    if any(id.xy >= settings.size.xy) { return; }
    let bin = settings.offsets.x;
    let tile = group_id.y * groups.x + group_id.x;
    var result = settings.background;
    let background = descriptor(0u);
    if background.w != 0u { result = input_texel(background, vec2<i32>(id.xy), 0u, false); }
    for (var i = metadata.items[bin + tile]; i < metadata.items[bin + tile + 1u]; i++) {
        let stamp = stamp_at(metadata.items[bin + i]);
        if any(id.xy < stamp.bounds.xy) || any(id.xy >= stamp.bounds.zw) { continue; }
        var uv: vec2<f32>;
        if stamp.image.w == 2u {
            let point = footprint_local(stamp, vec2<f32>(id.xy));
            if point.z == 0.0 { continue; }
            uv = point.xy;
        } else {
            let local = local_at(stamp, vec2<f32>(id.xy));
            if (stamp.shape.w & 1u) == 0u && any(abs(local) > vec2<f32>(1.0)) { continue; }
            uv = clamp(local, vec2<f32>(-1.0), vec2<f32>(1.0));
        }
        let pattern = stamp.shape.x;
        var foreground: vec4<f32>;
        if pattern >= 256u {
            let sample = image_sample(stamp, uv, id.xy);
            if settings.size.w == 1u {
                foreground = vec4<f32>(bitmap_coverage(sample.x, settings.reserved.x) * stamp.tint.a);
            } else {
                let alpha = select(bitmap_coverage(sample.a, settings.reserved.x), 1.0, stamp.image.z != 0u);
                foreground = sample * alpha * stamp.tint;
                foreground.a = sample.a * stamp.tint.a;
            }
        } else {
            let radius_squared = fma(uv.y, uv.y, uv.x * uv.x);
            if circular_shape(pattern) && radius_squared > 1.0 { continue; }
            let variation = bitcast<f32>(stamp.shape.y);
            let half_bell_span = stamp.shape.w >> 1u;
            var positive_u = uv.x > 0.0;
            if half_bell_span != 0u {
                let column = id.x - stamp.bounds.x;
                let row = id.y - stamp.bounds.y;
                let start = bin + metadata.items[bin + groups.x * groups.y] + half_bell_span - 1u;
                let span = metadata.items[start + row * 2u + (column & 1u)];
                positive_u = (column >> 1u) >= (span & 65535u) && (column >> 1u) < (span >> 16u);
            }
            let coverage = shape_coverage(pattern, uv.x, uv.y, radius_squared, variation, bitcast<f32>(stamp.shape.z), positive_u);
            foreground = coverage * stamp.tint;
            if pattern == 17u || pattern == 18u { foreground = fma(vec4<f32>(coverage), stamp.tint, vec4<f32>(variation)); }
        }
        // The CPU stores the tinted foreground before blending, including signed zero
        let bits = bitcast<vec4u>(foreground);
        foreground = select(bitcast<vec4f>(bits & vec4u(0x80000000u)), foreground, (bits & vec4u(0x7f800000u)) != vec4u(0u));
        let mode = bitcast<u32>(stamp.v.w);
        let previous = result;
        if settings.size.w == 1u {
            if mode == 0u { if foreground.x != 0.0 { result.x += foreground.x; } }
            else { result.x = max(result.x, foreground.x); }
        } else if mode == 0u {
            result = vec4<f32>(result.rgb + foreground.rgb, fma(foreground.a, 1.0 - result.a, result.a));
        } else {
            result = fma(result, vec4<f32>(1.0 - foreground.a), foreground);
        }
        result = check_accumulator(previous, result, settings.size.w);
    }
    let pixel = id.y * settings.size.x + id.x;
    let maximum = settings.size.z;
    if maximum <= 16u {
        for (var channel = 0u; channel < settings.size.w; channel++) { output[pixel * settings.size.w + channel] = bitcast<u32>(fx_store(result[channel], maximum)); }
    } else if settings.size.w == 1u {
        output[pixel] = bitcast<u32>(store_channel(result.x, maximum));
    } else {
        let r = store_code(result.r, maximum); let g = store_code(result.g, maximum);
        let b = store_code(result.b, maximum); let a = store_code(result.a, maximum);
        output[2u * pixel] = r | (g << 16u); output[2u * pixel + 1u] = b | (a << 16u);
    }
}
