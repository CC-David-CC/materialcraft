@group(0) @binding(0) var<storage, read> parameters: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> output_plane: array<u32>;
@group(0) @binding(2) var<storage, read> unorm16: array<f32>;

fn pixel_fma2(a: vec2f, b: vec2f, c: vec2f) -> vec2f {
    return vec2f(pixel_fma1(a.x, b.x, c.x), pixel_fma1(a.y, b.y, c.y));
}

fn pixel_fma3(a: vec3f, b: vec3f, c: vec3f) -> vec3f {
    return vec3f(pixel_fma2(a.xy, b.xy, c.xy), pixel_fma1(a.z, b.z, c.z));
}

fn pixel_fma4(a: vec4f, b: vec4f, c: vec4f) -> vec4f {
    return vec4f(pixel_fma2(a.xy, b.xy, c.xy), pixel_fma2(a.zw, b.zw, c.zw));
}

fn function_divide(numerator: f32, denominator: f32) -> f32 {
    let bits = bitcast<u32>(denominator);
    let exponent = (bits >> 23u) & 255u;
    if exponent == 0u || exponent > 252u {
        return value_flush1(value_flush1(numerator) / value_flush1(denominator));
    }

    let index = arrayLength(&parameters) - 256u + ((bits >> 16u) & 127u);
    let inverse = pixel_reciprocal(denominator, bitcast<vec4i>(parameters[index]));
    return value_flush1(value_flush1(numerator) * inverse);
}

fn function_sqrt(value: f32) -> f32 {
    let bits = bitcast<u32>(value);
    if bits < 0x00800000u { return 0.0; }
    let parity = ((bits >> 23u) - 127u) & 1u;
    let index = arrayLength(&parameters) - 128u + parity * 64u + ((bits >> 17u) & 63u);
    return pixel_sqrt(value, bitcast<vec4i>(parameters[index]));
}

fn function_ln(value: f32) -> f32 {
    let bits = bitcast<u32>(value);
    if (bits & 0x7fffffffu) < 0x00800000u { return bitcast<f32>(0xff800000u); }
    if bits == 0x3f800000u { return 0.0; }
    if bits >= 0x7f800000u { return select(bitcast<f32>(0x7fc00000u), value, bits == 0x7f800000u); }

    let index = arrayLength(&parameters) - 384u + ((bits >> 17u) & 63u);
    let bin = bitcast<vec4i>(parameters[index]);
    let fraction = bits & 131071u;
    let exponent = i32(bits >> 23u) - 127;

    // Split the CPU's 38 fractional bits across a signed high word and 15 low bits
    let coarse = bin.x + bin.y * i32(fraction >> 12u);
    let high = (exponent << 23u) + (coarse >> 3u);
    let low = ((coarse & 7) << 12u) + bin.y * i32(fraction & 4095u) + bin.z * i32(square_fraction(fraction >> 1u));

    // Match binary_exponential::log2's rounding bias before discarding two bits
    let rounded = (low + 837 + select(0, 4, high + (low >> 15u) < 0)) & ~3;
    let negative = high + (rounded >> 15u) < 0;
    let tail = select(rounded, -rounded, negative);
    let magnitude = u32(select(high, -high, negative) + (tail >> 15u));

    // Truncate to 24 significant bits before float conversion, including near one
    let zeros = i32(countLeadingZeros(magnitude));
    let upper = magnitude & (0xffffffffu << u32(max(8 - zeros, 0)));
    let lower = (u32(tail) & 32767u) & (0xffffffffu << u32(max(23 - zeros, 0)));
    let logarithm = f32(upper) * 0x1p-23f + f32(lower) * 0x1p-38f;
    const ln2 = 0.6931471805599453f;
    return logarithm * select(ln2, -ln2, negative);
}

fn function_exp2(value: f32) -> f32 {
    if value < -126.0 { return 0.0; }
    if value >= 128.0 { return bitcast<f32>(0x7f800000u); }
    if (bitcast<u32>(value) & 0x7fffffffu) > 0x7f800000u { return value; }
    let fixed = pixel_exp2_argument(value);
    let index = arrayLength(&parameters) - 320u + ((u32(fixed) >> 17u) & 63u);
    return pixel_exp2(fixed, bitcast<vec4i>(parameters[index]));
}

// Invalid coordinates sample the seam, except clamped positive infinity
fn pixel_axis(value: f32, repeat: bool) -> f32 {
    let bits = bitcast<u32>(value);
    if (bits & 0x7fffffffu) < 0x7f800000u { return value; }
    return select(0.0, 1.0, !repeat && bits == 0x7f800000u);
}

// Quantize the diagonal first and round once at the stored 16-bit channel precision
fn pixel_filter(a: vec4f, b: vec4f, c: vec4f, d: vec4f, dx: u32, dy: u32) -> vec4f {
    let diagonal = (dx * dy + 128u) / 256u;
    let bottom = dy - diagonal;
    let sum = vec4u(round(a * 65535.0)) * (256u - dx - bottom)
            + vec4u(round(b * 65535.0)) * (dx - diagonal)
            + vec4u(round(c * 65535.0)) * bottom
            + vec4u(round(d * 65535.0)) * diagonal;
    let result = (sum + vec4u(128u)) / vec4u(256u);
    return vec4f(unorm16[result.x], unorm16[result.y], unorm16[result.z], unorm16[result.w]);
}

@compute @workgroup_size(8, 8)
fn cook_function(@builtin(global_invocation_id) id: vec3u) {
    let settings = parameters[0];
    let size = vec2u(settings.xy);
    if any(id.xy >= size) {
        return;
    }

    let maximum = u32(settings.z);
    if maximum == 0u {
        let value = bitcast<vec4u>(evaluate_function(vec2f(0.0)));
        output_plane[0] = value.x;
        output_plane[1] = value.y;
        output_plane[2] = value.z;
        output_plane[3] = value.w;
        return;
    }

    // Power-of-two dimensions give the same half-texel coordinates as the CPU
    let position = ldexp(vec2f(id.xy) + vec2f(0.5), -vec2i(firstTrailingBit(size)));
    let pixel = evaluate_function(position);
    let index = id.y * size.x + id.x;
    const gray_f32 = 65536u;
    if maximum == gray_f32 {
        // Pixel Processor uses a single NaN payload in float textures
        let bits = bitcast<u32>(pixel.x);
        output_plane[index] = select(bits, 0x7fffffffu, (bits & 0x7fffffffu) > 0x7f800000u);
        return;
    }

    if settings.w == 1.0 {
        output_plane[index] = bitcast<u32>(store_channel(pixel.x, maximum));
    } else {
        let r = store_code(pixel.r, maximum);
        let g = store_code(pixel.g, maximum);
        let b = store_code(pixel.b, maximum);
        let a = store_code(pixel.a, maximum);
        output_plane[index * 2u] = r | (g << 16u);
        output_plane[index * 2u + 1u] = b | (a << 16u);
    }
}
