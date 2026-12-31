// Emulate a single binary32 rounding on devices that split multiply and add
const FMA_SIGN: u32 = 0x80000000u;
const FMA_INFINITY: u32 = 0x7f800000u;
const FMA_NAN_BITS: u32 = 0x7fffffffu;
const FMA_HIDDEN: u32 = 1u << 23u;
const FMA_EXPONENT_BIAS: i32 = 127;
const FMA_MIN_POWER: i32 = 1 - FMA_EXPONENT_BIAS;

// Normalize the significand of a finite nonzero magnitude, including subnormals
fn fma_parts(bits: u32) -> vec2i {
    let field = bits >> 23u;
    let mantissa = (bits & (FMA_HIDDEN - 1u)) | select(0u, FMA_HIDDEN, field != 0u);
    let shift = countLeadingZeros(mantissa) - 8u;
    return vec2i(i32(mantissa << shift), i32(max(field, 1u)) - FMA_EXPONENT_BIAS - i32(shift));
}

// Keep the full 48-bit product in low and high words with the unit bit at 61
fn fma_product(a: u32, b: u32) -> vec2u {
    let low = (a & 65535u) * (b & 65535u);
    let middle = (a >> 16u) * (b & 65535u) + (b >> 16u) * (a & 65535u) + (low >> 16u);
    let high = (a >> 16u) * (b >> 16u) + (middle >> 16u);
    let word = (middle << 16u) | (low & 65535u);
    return vec2u(word << 15u, (high << 15u) | (word >> 17u));
}

// Keep a sticky bit when alignment discards any nonzero part
fn fma_align(words: vec2u, shift: u32) -> vec2u {
    if shift == 0u { return words; }
    if shift >= 64u { return vec2u(u32(any(words != vec2u(0u))), 0u); }
    if shift >= 32u {
        let count = shift - 32u;
        let sticky = words.x != 0u || (count != 0u && (words.y << (32u - count)) != 0u);
        return vec2u((words.y >> count) | u32(sticky), 0u);
    }

    let sticky = (words.x << (32u - shift)) != 0u;
    return vec2u((words.x >> shift) | (words.y << (32u - shift)) | u32(sticky), words.y >> shift);
}

fn fma_round(words: vec2u, exponent: i32, sign: u32) -> f32 {
    if all(words == vec2u(0u)) { return 0.0; }

    // Cancellation can move the leading bit into the low word
    let leading = select(countLeadingZeros(words.y), 32u + countLeadingZeros(words.x), words.y == 0u);
    let power = exponent + 2 - i32(leading);
    if power > FMA_EXPONENT_BIAS { return bitcast<f32>(sign | FMA_INFINITY); }

    var normalized = words;
    if leading >= 32u {
        normalized = vec2u(0u, words.x << (leading - 32u));
    } else if leading != 0u {
        normalized = vec2u(words.x << leading, (words.y << leading) | (words.x >> (32u - leading)));
    }

    // Align subnormals before rounding to nearest with ties to even
    let aligned = fma_align(normalized, u32(max(FMA_MIN_POWER - power, 0)));
    let mantissa = aligned.y >> 8u;
    let fraction = aligned.y & 255u;
    let round_up = fraction > 128u || (fraction == 128u && (aligned.x != 0u || (mantissa & 1u) != 0u));
    let field = u32(max(power - FMA_MIN_POWER, 0)) << 23u;
    return bitcast<f32>(sign | (field + mantissa + u32(round_up)));
}

fn pixel_fma1(a: f32, b: f32, c: f32) -> f32 {
    let bits = bitcast<vec3u>(vec3f(a, b, c));
    let magnitude = bits & vec3u(~FMA_SIGN);
    let product_sign = (bits.x ^ bits.y) & FMA_SIGN;
    let addend_sign = bits.z & FMA_SIGN;

    // A finite product cannot cancel an infinite addend, even if it would overflow on its own
    if any(magnitude > vec3u(FMA_INFINITY)) { return bitcast<f32>(FMA_NAN_BITS); }
    if any(magnitude.xy == vec2u(FMA_INFINITY)) {
        if any(magnitude.xy == vec2u(0u)) || (magnitude.z == FMA_INFINITY && addend_sign != product_sign) {
            return bitcast<f32>(FMA_NAN_BITS);
        }

        return bitcast<f32>(product_sign | FMA_INFINITY);
    }

    if magnitude.z == FMA_INFINITY { return c; }

    if magnitude.x == 0u || magnitude.y == 0u {
        if magnitude.z == 0u { return bitcast<f32>(product_sign & addend_sign); }
        return c;
    }

    let x = fma_parts(magnitude.x);
    let y = fma_parts(magnitude.y);
    let product = fma_product(u32(x.x), u32(y.x));
    let product_power = x.y + y.y;
    if magnitude.z == 0u { return fma_round(product, product_power, product_sign); }

    // The larger term sets the scale and leaves headroom for the sum
    let z = fma_parts(magnitude.z);
    let power = max(product_power, z.y);
    let left = fma_align(product, u32(power - product_power));
    let right = fma_align(vec2u(0u, u32(z.x) << 6u), u32(power - z.y));
    if product_sign == addend_sign {
        let low = left.x + right.x;
        let sum = vec2u(low, left.y + right.y + u32(low < left.x));
        return fma_round(sum, power, product_sign);
    }

    let swap = left.y < right.y || (left.y == right.y && left.x < right.x);
    let larger = select(left, right, swap);
    let smaller = select(right, left, swap);
    let difference = vec2u(larger.x - smaller.x, larger.y - smaller.y - u32(larger.x < smaller.x));
    return fma_round(difference, power, select(product_sign, addend_sign, swap));
}
