struct Preparation { source: vec4<u32>, destination: vec4<u32>, options: vec4<u32> }
@group(0) @binding(0) var<uniform> preparation: Preparation;
@group(0) @binding(1) var<storage, read> base_plane: array<u32>;
@group(0) @binding(2) var<storage, read_write> texels: array<f32>;
@group(0) @binding(3) var<storage, read> unorm16: array<f32>;

fn atlas_texel(i: u32) -> f32 {
    if preparation.options.w != 0u { return bitcast<f32>(base_plane[i]); }
    return texels[i];
}

@compute @workgroup_size(8, 8)
fn unpack_input(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= preparation.source.xy) { return; }
    let i = id.y * preparation.source.x + id.x;
    let lo = base_plane[2u * i]; let hi = base_plane[2u * i + 1u];
    let offset = preparation.source.z + 4u * i;
    texels[offset] = unorm16[lo & 65535u]; texels[offset + 1u] = unorm16[lo >> 16u];
    texels[offset + 2u] = unorm16[hi & 65535u]; texels[offset + 3u] = unorm16[hi >> 16u];
}

@compute @workgroup_size(8, 8)
fn reduce_input(@builtin(global_invocation_id) id: vec3<u32>) {
    let destination = preparation.destination;
    if any(id.xy >= destination.yz) { return; }
    var value: vec4<f32>;
    if preparation.options.y != 0u {
        let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(destination.yz);
        value = filtered_input(preparation.source, uv, preparation.options.z, false);
    } else {
        let p = vec2<i32>(id.xy * 2u);
        value = filter_values(preparation.source,
            input_texel(preparation.source, p, 0u, false), input_texel(preparation.source, p + vec2<i32>(1, 0), 0u, false),
            input_texel(preparation.source, p + vec2<i32>(0, 1), 0u, false), input_texel(preparation.source, p + vec2<i32>(1, 1), 0u, false), vec4<u32>(64u));
    }
    let channels = destination.w & 7u;
    let offset = destination.x + (id.y * destination.y + id.x) * channels;
    for (var channel = 0u; channel < channels; channel++) { texels[offset + channel] = fx_store(value[channel], preparation.options.x); }
}
