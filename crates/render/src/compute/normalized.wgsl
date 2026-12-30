fn store_code(value: f32, maximum: u32) -> u32 {
    let v = clamp(value, 0.0, 1.0);
    if maximum == 255u {
        let fixed = u32(v * 4096.0);
        return ((fixed * 255u + 2047u) >> 12u) * 257u;
    }
    // Split fixed * 65535 as fixed * 65536 - fixed. The half-down
    // rounding of the 36-bit product then fits in a signed 32-bit correction.
    let fixed = u32(v * 1048576.0);
    let correction = (i32((fixed & 15u) << 16u) - i32(fixed) + 524287) >> 20u;
    return u32(i32(fixed >> 4u) + correction);
}

fn store_channel(value: f32, maximum: u32) -> f32 {
    return unorm16[store_code(value, maximum)];
}
