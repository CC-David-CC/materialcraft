@group(0) @binding(12) var<uniform> quarter_wave: array<vec4i, 64>;

// Keep the low product word before shifting, matching the 25-bit pixel phase
fn rotation_phase(angle: f32) -> u32 {
    let product = axis_product(axis_mantissa(angle), 10680707u);
    let word = (product.y << 16u) | (product.x >> 16u);
    let shift = axis_exponent(angle) - 127 - 8;
    if abs(shift) >= 32 { return 0u; }
    let shifted = (word << u32(max(shift, 0))) >> u32(max(-shift, 0));
    return shifted & 0x1ffffffu;
}

fn rotation_component(phase: u32, reverse: bool) -> f32 {
    let half_turn = phase & 0xffffffu;
    let quarter = min(half_turn, 0xffffffu - half_turn);
    let bin = quarter_wave[quarter >> 17u];
    let fraction = quarter & 0x1ffffu;
    let square = square_fraction(fraction >> 1u);

    // The constant carries 12 implicit zero columns in the 37-bit fraction
    let constant = vec2u(u32(bin.x) << 12u, u32(bin.x) >> 20u);
    let linear = axis_product(u32(bin.y), fraction);
    let curved = axis_product(u32(abs(bin.z)), square);
    let fixed = axis_add(axis_add(constant, linear), select(curved, axis_negate(curved), bin.z < 0));
    let magnitude = axis_wide_float(fixed, -37);
    let negative = ((phase & 0x1000000u) != 0u) != reverse;
    return select(magnitude, -magnitude, negative);
}

// Zero padding forces a separate f32 rounding before adding each odd power
fn rotation_term(power: vec2f, row: u32) -> vec2f {
    let product = power * bitcast<f32>(quarter_wave[row].w);
    return bitcast<vec2f>(bitcast<vec2u>(product) ^ vec2u(u32(quarter_wave[4].w)));
}

fn rotation_bounds(turns: f32) -> vec2f {
    let shifted = vec2f(turns) + vec2f(0.25, 0.5);
    let x = 4.0 * abs(shifted - round(shifted)) - 1.0;
    let square = x * x;
    let cube = x * square;
    let fifth = cube * square;
    let seventh = fifth * square;
    return rotation_term(x, 0u) + rotation_term(cube, 1u) + rotation_term(fifth, 2u) + rotation_term(seventh, 3u);
}

// Sampling and footprint bounds use different phases for evaluated rotations
fn fx_rotation(turns: f32) -> vec4f {
    if turns == 0.0 { return vec4f(turns, 1.0, turns, 1.0); }
    let radians = turns * 6.283185307179586f;
    let phase = rotation_phase(radians);
    let sine = rotation_component(phase, bitcast<u32>(radians) >= 0x80000000u);
    let cosine = rotation_component(phase + 0x800000u, false);
    return vec4f(sine, cosine, rotation_bounds(turns));
}
