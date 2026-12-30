@group(0) @binding(0) var<storage, read> parameters: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> output_plane: array<f32>;
@group(0) @binding(2) var<storage, read> unorm16: array<f32>;

@compute @workgroup_size(8, 8)
fn cook_pixels(@builtin(global_invocation_id) id: vec3u) {
    let settings = parameters[0];
    let size = vec2u(settings.xy);
    if any(id.xy >= size) {
        return;
    }

    // Graph sides are powers of two. Scale exactly as the CPU's half-texel coordinates.
    let position = ldexp(vec2f(id.xy) + vec2f(0.5), -vec2i(firstTrailingBit(size)));
    output_plane[id.y * size.x + id.x] = store_channel(evaluate_pixel(position), u32(settings.z));
}
