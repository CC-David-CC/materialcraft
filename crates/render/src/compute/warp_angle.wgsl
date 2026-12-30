// WarpSampling truncates a double sine toward zero after rounding each phase to f32
// Native f32 sine can move a sample across a texel boundary, especially at quarter turns
// Little-endian base 2^16 digits leave room for a product, an addend and a carry
alias Phase = array<u32, 6>;
const DIGIT_MASK = 65535u;
const PHASE_PI = Phase(0x1319u, 0x08d3u, 0x85a3u, 0x6a88u, 0x243fu, 3u);

fn phase_subtract(a: Phase, b: Phase) -> Phase {
    var result: Phase;
    var borrow = 0u;
    for (var i = 0u; i < 6u; i++) {
        let digit = a[i] - b[i] - borrow;
        result[i] = digit & DIGIT_MASK;
        borrow = digit >> 31u;
    }
    return result;
}

fn phase_product(a: Phase, b: Phase) -> Phase {
    var product: array<u32, 12>;
    for (var i = 0u; i < 6u; i++) {
        var carry = 0u;
        for (var j = 0u; j < 6u; j++) {
            let digit = a[i] * b[j] + product[i+j] + carry;
            product[i+j] = digit & DIGIT_MASK;
            carry = digit >> 16u;
        }
        product[i+6u] = carry;
    }
    return Phase(product[5], product[6], product[7], product[8], product[9], product[10]);
}

fn warp_sine(phase: f32) -> f32 {
    let magnitude = abs(phase);
    // Below this threshold the cubic correction rounds away even in double precision
    if magnitude < 2.149119332890821e-8f { return phase; }
    let bits = bitcast<u32>(magnitude);
    let exponent = i32(bits >> 23u) - 127;
    let significand = 0x800000u | (bits & 0x7fffffu);
    var x: Phase;
    for (var i = 0u; i < 6u; i++) {
        let shift = exponent - 23 + (5 - i32(i)) * 16;
        if shift >= 0 && shift < 16 { x[i] = (significand << u32(shift)) & DIGIT_MASK; }
        if shift < 0 && shift > -24 { x[i] = (significand >> u32(-shift)) & DIGIT_MASK; }
    }

    var sign = bitcast<u32>(phase) & 0x80000000u;
    // The node's hard limits bound the number of half turns
    while x[5] >= 3u {
        let next = phase_subtract(x, PHASE_PI);
        if next[5] == DIGIT_MASK { break; }
        x = next;
        sign ^= 0x80000000u;
    }
    if x[5] >= 2u || (x[5] == 1u && x[4] >= 0x9220u) {
        x = phase_subtract(PHASE_PI, x);
    }

    // Evaluate the sine series backwards on [0, pi/2] with 80 fractional bits
    let square = phase_product(x, x);
    var result = x;
    for (var k = 15u; k > 0u; k--) {
        var term = phase_product(result, square);
        let divisor = (2u * k) * (2u * k + 1u);
        var remainder = 0u;
        for (var i = 6u; i > 0u; i--) {
            let numerator = (remainder << 16u) | term[i-1u];
            term[i-1u] = numerator / divisor;
            remainder = numerator % divisor;
        }
        result = phase_subtract(x, term);
    }

    // The closest nonzero f32 phases to a multiple of pi still have over 24 significant bits here
    var top = (result[5] << 16u) | result[4];
    var power = 16;
    for (var i = 4u; i > 0u && top < 65536u; i--) {
        top = (top << 16u) | result[i-1u];
        power -= 16;
    }
    if top == 0u { return bitcast<f32>(sign); }
    let shift = countLeadingZeros(top);
    var mantissa = top << shift;
    if shift != 0u && power >= -32 {
        let next = result[u32(2 + power / 16)];
        mantissa |= next >> (16u - shift);
    }
    let biased = u32(127 + power - 1 - i32(shift));
    return bitcast<f32>(sign | (biased << 23u) | ((mantissa >> 8u) & 0x7fffffu));
}

@compute @workgroup_size(1)
fn warp_angle() {
    let angle = evaluate_function(vec2f(0.5)).x;
    let params = filter_settings[FILTER_PARAMETERS];
    let size = vec2f(filter_settings[0].xy);
    let strength = bitcast<f32>(params.x) * bitcast<f32>(params.y);
    // Preserve the intermediate f32 rounding before adding a quarter turn
    let radians = bitcast<f32>(bitcast<u32>(angle * 6.283185307179586f) ^ bitcast<u32>(parameters[0].x));
    var direction = vec2f(1.0, 0.0);
    if radians != 0.0 {
        direction = vec2f(warp_sine(radians + 1.5707963267948966f), warp_sine(radians));
    }
    let step = direction * strength * (min(size.x, size.y) / size);
    filter_settings[FILTER_PARAMETERS] = vec4u(bitcast<vec2u>(step), params.zw);
    filter_settings[OPERATION].w = 0u;
}
