// Match PixelPlanes::new for each positive extent after swapping the axes
fn resident_scale(size: vec2f) -> vec2f {
    let bins = (bitcast<vec2u>(size) >> vec2u(16u)) & vec2u(127u);
    return 2.0 * vec2f(
        pixel_reciprocal(size.x, reciprocals[bins.x]),
        pixel_reciprocal(size.y, reciprocals[bins.y]),
    );
}
