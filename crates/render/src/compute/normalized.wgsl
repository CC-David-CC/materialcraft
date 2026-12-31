fn store_code(value: f32, maximum: u32) -> u32 {
    // Match CPU storage before clamp or integer conversion can consume NaN
    let nan = (bitcast<u32>(value) & 0x7fffffffu) > 0x7f800000u;
    let v = clamp(select(value, 0.0, nan), 0.0, 1.0);
    if maximum == 255u {
        let fixed = u32(v * 4096.0);
        return ((fixed * 255u + 2047u) >> 12u) * 257u;
    }

    // Split fixed * 65535 as fixed * 65536 - fixed to fit the correction in i32
    let fixed = u32(v * 1048576.0);
    let correction = (i32((fixed & 15u) << 16u) - i32(fixed) + 524287) >> 20u;
    return u32(i32(fixed >> 4u) + correction);
}

fn store_channel(value: f32, maximum: u32) -> f32 {
    return unorm16[store_code(value, maximum)];
}
