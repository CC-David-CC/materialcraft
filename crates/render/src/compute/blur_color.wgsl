@group(0) @binding(0) var<uniform> settings: vec4u;
@group(0) @binding(1) var<storage, read> source: array<u32>;
@group(0) @binding(2) var<storage, read_write> destination: array<u32>;
@group(0) @binding(3) var<storage, read> unorm16: array<f32>;

// Output samples have already been rounded to the destination depth by the last blur pass
@compute @workgroup_size(8, 8)
fn blur_color(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= settings.xy) { return; }
    let pixel = id.y * settings.x + id.x;
    for (var pair = 2u * pixel; pair < 2u * pixel + 2u; pair++) {
        if settings.z != 0u {
            let lo = u32(bitcast<f32>(source[2u * pair]) * 65535.0 + 0.5);
            let hi = u32(bitcast<f32>(source[2u * pair + 1u]) * 65535.0 + 0.5);
            destination[pair] = lo | (hi << 16u);
        } else {
            let word = source[pair];
            destination[2u * pair] = bitcast<u32>(unorm16[word & 65535u]);
            destination[2u * pair + 1u] = bitcast<u32>(unorm16[word >> 16u]);
        }
    }
}
