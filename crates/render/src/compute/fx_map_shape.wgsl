@group(0) @binding(6) var<uniform> exponentials: array<vec4i, 64>;

// Gaussian exponents are in [-17, 0]. Use the CPU's fixed-point pixel exponential
fn gaussian_exp2(value: f32) -> f32 {
    var fixed = i32(value * 8388608.0);
    if value < 0.0 && (fixed & 0x7fffff) != 0 { fixed -= 1; }
    let exponent = (fixed >> 23u) + 126;
    let bin = exponentials[(u32(fixed) >> 17u) & 63u];
    let fraction = u32(fixed) & 131071u;
    // Split the 17-bit fraction at the constant's scale to keep both products in i32
    let low = bin.y * i32(fraction & 8191u) + bin.z * i32(square_fraction(fraction >> 1u));
    let high = bin.x + bin.y * i32(fraction >> 13u);
    let significand = (high + ((low + 16384 - 2078) >> 13u)) >> 2u;
    return bitcast<f32>((u32(exponent) << 23u) + u32(significand));
}

fn bell(radius_squared: f32) -> f32 {
    let t = min(radius_squared, 1.0);
    return fma(fma(fma(t - 4.0, t, 6.0), t, -4.0), t, 1.0);
}

fn brick_edge(coordinate: f32, inverse_width: f32) -> f32 {
    let t = clamp((1.0 - abs(coordinate)) * inverse_width, 0.0, 1.0);
    let square = t * t;
    return fma(-2.0, square * t, 3.0 * square);
}

fn descending_fade(position: f32, inverse_width: f32) -> f32 {
    var t = f32(position > 0.0);
    if inverse_width != 0.0 {
        t = clamp(position * inverse_width, 0.0, 1.0);
    }
    return fma(t * t, fma(2.0, t, -3.0), 1.0);
}

fn shape_coverage(pattern: u32, u: f32, v: f32, radius_squared: f32, variation: f32, extra: f32, positive_u: bool) -> f32 {
    let radial = max(0.0, 1.0 - radius_squared);
    switch pattern {
        case 2u, 3u: { return 1.0; }
        case 4u: { return radial; }
        case 5u: { return bell(radius_squared); }
        case 6u: {
            const falloff = 11.1f * 1.4426950408889634f;
            return max(0.0, gaussian_exp2(-falloff * radius_squared) - 0.0000151);
        }
        case 7u: {
            let taper = max(0.0, 1.0 - sqrt(radius_squared));
            let square = taper * taper;
            return square * square;
        }
        case 8u: { return 1.0 - max(abs(u), abs(v)); }
        case 9u: {
            if variation <= 0.0 { return 1.0; }
            return brick_edge(u, extra) * brick_edge(v, extra);
        }
        case 10u: { return (u + 1.0) * 0.5 * (1.0 - max(0.0, variation)); }
        case 11u: { return radial * wave_coverage(u, extra); }
        case 12u: {
            if extra == 0.0 {
                return select(bell(radius_squared), 0.0, positive_u);
            }
            return bell(radius_squared) * descending_fade(u, extra);
        }
        case 13u: {
            let taper = 1.0 - abs(u);
            return bell(radius_squared) * (taper * taper);
        }
        case 14u: {
            let t = min(radius_squared, 1.0);
            let ring = fma(fma(6.75, t, -13.5), t, 6.75) * t;
            return ring * descending_fade((u + 1.0) * 0.5, extra);
        }
        case 15u: {
            let tip = max(0.0, abs(u) - 0.77 * max(0.0, variation));
            return max(0.0, fma(-20.0, fma(v, v, tip * tip), 1.0));
        }
        case 16u: { return max(0.0, 1.0 - sqrt(radius_squared)); }
        case 17u: { return (u + 1.0) * 0.5; }
        case 18u: { return sqrt(radial); }
        default: { return 0.0; }
    }
}

fn circular_shape(pattern: u32) -> bool {
    return (pattern >= 3u && pattern <= 7u) ||
        (pattern >= 11u && pattern <= 14u) || pattern == 16u || pattern == 18u;
}
