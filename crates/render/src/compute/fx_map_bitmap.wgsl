// The source and its mip levels share the logical address space used by the general rasterizer.
@group(0) @binding(13) var<storage, read> original: array<f32>;
@group(0) @binding(14) var<storage, read> mips: array<f32>;

fn atlas_texel(index: u32) -> f32 {
    let split = settings.bitmap.y * settings.bitmap.z;
    if index < split { return original[index]; }
    return mips[index - split];
}

fn bitmap_sample(stamp: Stamp, uv: vec2f, pixel: vec2u, filter_mode: u32) -> f32 {
    var image = settings.bitmap;
    let point = uv * 0.5 + 0.5;
    if filter_mode == 2u {
        if any(point >= vec2f(1.0)) { return 0.0; }
        return input_texel(image, vec2i(point * vec2f(image.yz)), 0u, false).x;
    }
    if filter_mode == 0u && settings.base_only == 0u {
        let quad = pixel & vec2u(0xfffffffeu);
        let origin = stamp_uv(stamp.projection, quad) * 0.5 + 0.5;
        let dx = stamp_uv(stamp.projection, quad + vec2u(1u, 0u)) * 0.5 + 0.5 - origin;
        let dy = stamp_uv(stamp.projection, quad + vec2u(0u, 1u)) * 0.5 + 0.5 - origin;
        let level = image_mip(image.yz, dx, dy);
        for (var i = 0u; i < level && any(image.yz > vec2u(1u)); i++) {
            image.x += image.y * image.z;
            image.y = (image.y + 1u) / 2u;
            image.z = (image.z + 1u) / 2u;
        }
    }
    return filtered_input(image, point, 0u, true).x;
}

fn contribution(stamp: Stamp, uv: vec2f, pixel: vec2u, prior: f32) -> f32 {
    let mode = firstTrailingBit(atomicLoad(&state.draw_modes));
    let sampled = bitmap_sample(stamp, uv, pixel, mode >> 1u);

    // The single resident bitmap always starts at atlas offset zero
    let value = bitmap_coverage(sampled, settings.bitmap.x) * stamp.tint;
    if (mode & 1u) != 0u { return max(prior, value); }
    return select(prior, prior + value, value != 0.0);
}
