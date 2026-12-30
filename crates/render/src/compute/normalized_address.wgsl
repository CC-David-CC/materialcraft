fn address(i: i32, extent: u32, tile: bool) -> u32 {
    return select(u32(clamp(i, 0, i32(extent) - 1)), u32(i) & (extent - 1u), tile);
}

// Round the signed subtexel to the nearest 1/256, with ties toward positive infinity.
// Scaling the coordinate by powers of two before subtracting the integer half-texel
// preserves the CPU sampler's f64 half-texel shift even for negative coordinates.
fn subtexel(uv: f32, extent: u32, tile: bool) -> i32 {
    let bounded = select(clamp(uv, -1.0, 2.0), uv - trunc(uv), tile);
    let scaled = bounded * f32(extent * 256u);
    let whole = i32(scaled);
    let tail = scaled - f32(whole);
    return whole + i32(tail >= 0.5) - i32(tail < -0.5) - 128;
}

fn axis(uv: f32, extent: u32, tile: bool) -> vec3<u32> {
    let q = subtexel(uv, extent, tile);
    let first = q >> 8u;
    return vec3<u32>(address(first, extent, tile), address(first + 1, extent, tile), u32(q) & 255u);
}
