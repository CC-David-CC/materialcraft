fn square_fraction(fraction: u32) -> u32 {
    var square = 0u;
    for (var bit = 1u; bit <= 7u; bit++) {
        if (fraction & (1u << (16u - bit))) != 0u {
            let width = 16u - 2u * bit;
            square += (1u << (width - 1u)) + ((fraction >> bit) & ((1u << width) - 1u));
        }
    }
    return square;
}

// Negative fractional arguments use the one's complement of the fractional magnitude
fn pixel_exp2_argument(value: f32) -> i32 {
    var fixed = i32(value * 8388608.0);
    if value < 0.0 && (fixed & 0x7fffff) != 0 { fixed -= 1; }
    return fixed;
}

fn pixel_exp2(fixed: i32, bin: vec4i) -> f32 {
    let exponent = (fixed >> 23u) + 126;
    let fraction = u32(fixed) & 131071u;
    // Split the 17-bit fraction at the constant's scale to keep both products in i32
    let low = bin.y * i32(fraction & 8191u) + bin.z * i32(square_fraction(fraction >> 1u));
    let high = bin.x + bin.y * i32(fraction >> 13u);
    let significand = (high + ((low + 16384 - 2078) >> 13u)) >> 2u;
    return bitcast<f32>((u32(exponent) << 23u) + u32(significand));
}

// Split a signed product into base-32768 words so no intermediate needs 64-bit WGSL integers.
fn reciprocal_product(coefficient: i32, fraction: u32) -> vec2<i32> {
    let low = (coefficient & 32767) * i32(fraction);
    return vec2<i32>((coefficient >> 15u) * i32(fraction) + (low >> 15u), low & 32767);
}

fn pixel_reciprocal(value: f32, bin: vec4i) -> f32 {
    let bits = bitcast<u32>(value);
    let exponent = (bits >> 23u) & 255u;
    let fraction = bits & 65535u;
    let constant = bin.x;
    let slope = reciprocal_product(bin.y, fraction);
    let curve = reciprocal_product(bin.z, square_fraction(fraction));
    let low = ((constant & 3) << 13u) + slope.y + curve.y + 18407;
    let significand = (constant >> 2u) + slope.x + curve.x + (low >> 15u);
    return bitcast<f32>((bits & 0x80000000u) | (((252u - exponent) << 23u) + u32(significand)));
}

// Evaluate the same integer polynomial as pixel_sqrt. Split the slope term so its
// high product fits in i32 and keep all low bits through the final rounding step.
fn pixel_sqrt(value: f32, bin: vec4i) -> f32 {
    if value == 0.0 { return 0.0; }
    let bits = bitcast<u32>(value);
    let exponent = i32(bits >> 23u) - 127;
    let parity = u32(exponent & 1);
    let fraction = bits & 131071u;
    let square = i32(square_fraction(fraction >> 1u));
    let high = (bin.y * i32(fraction >> 10u)) << parity;
    let low = (bin.y * i32(fraction & 1023u)) << parity;
    let tail = ((bin.x & 3) << 15u) + ((high & 127) << 10u) + low + 2 * bin.z * square;
    let significand = (bin.x >> 2u) + (high >> 7u) + ((tail + 65535) >> 17u);
    return bitcast<f32>((u32((exponent >> 1u) + 126) << 23u) + u32(significand));
}
