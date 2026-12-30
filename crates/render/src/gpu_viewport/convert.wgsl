// x, y: map size; z: stored layout; w: scalar staging row stride, or the base-alpha flag for cutouts
@group(0) @binding(0) var<uniform> map_info: vec4<u32>;
@group(0) @binding(1) var<storage, read> pixels: array<u32>;
@group(0) @binding(2) var map: texture_storage_2d<rgba16float, write>;
// Two halves per word, rows padded for copy_buffer_to_texture
@group(0) @binding(3) var<storage, read_write> packed: array<u32>;
@group(0) @binding(4) var cutout: texture_storage_2d<r32float, write>;
@group(0) @binding(5) var color_cutout: texture_storage_2d<rgba32float, write>;

// Must match LUMINANCE in map_texture.rs
const LUMINANCE = vec3(0.2126, 0.7152, 0.0722);
const HALF_MAX = 65504.0;

fn texel(index: u32) -> vec4<f32> {
    if (map_info.z == 0u) {
        return vec4(vec3(bitcast<f32>(pixels[index])), 1.0);
    } else if (map_info.z == 2u) {
        let i = index * 4u;
        return bitcast<vec4<f32>>(vec4(pixels[i], pixels[i+1u], pixels[i+2u], pixels[i+3u]));
    }

    return vec4(unpack2x16unorm(pixels[index * 2u]), unpack2x16unorm(pixels[index * 2u + 1u]));
}

@compute @workgroup_size(8, 8)
fn unpack_map(@builtin(global_invocation_id) p: vec3<u32>) {
    if (any(p.xy >= map_info.xy)) { return; }
    let rgba = texel(p.y * map_info.x + p.x);
    textureStore(map, vec2<i32>(p.xy), clamp(rgba, vec4(-HALF_MAX), vec4(HALF_MAX)));
}

// The viewport reads a scalar map's first channel: a gray source keeps its value, a color source gives its luminance
fn scalar_value(x: u32, y: u32) -> f32 {
    if (x >= map_info.x) { return 0.0; }
    let index = y * map_info.x + x;
    if (map_info.z == 0u) { return clamp(bitcast<f32>(pixels[index]), -HALF_MAX, HALF_MAX); }
    if (map_info.z == 2u) {
        // Signed HDR components can cancel in luminance, so clamp the scalar instead of the components
        let i = index * 4u;
        let rgb = bitcast<vec3<f32>>(vec3(pixels[i], pixels[i + 1u], pixels[i + 2u]));
        return clamp(rgb.r * LUMINANCE.r + rgb.g * LUMINANCE.g + rgb.b * LUMINANCE.b, -HALF_MAX, HALF_MAX);
    }

    return clamp(dot(texel(index).rgb, LUMINANCE), -HALF_MAX, HALF_MAX);
}

@compute @workgroup_size(8, 8)
fn unpack_scalar_map(@builtin(global_invocation_id) p: vec3<u32>) {
    if (p.x >= map_info.w || p.y >= map_info.y) { return; }
    let x = p.x * 2u;
    packed[p.y * map_info.w + p.x] = pack2x16float(vec2(scalar_value(x, p.y), scalar_value(x + 1u, p.y)));
}

@compute @workgroup_size(8, 8)
fn unpack_cutout(@builtin(global_invocation_id) p: vec3<u32>) {
    if (any(p.xy >= map_info.xy)) { return; }
    let rgba = texel(p.y * map_info.x + p.x);
    textureStore(cutout, vec2<i32>(p.xy), vec4(select(rgba.r, rgba.a, map_info.w != 0u)));
}

@compute @workgroup_size(8, 8)
fn unpack_color_cutout(@builtin(global_invocation_id) p: vec3<u32>) {
    if (any(p.xy >= map_info.xy)) { return; }
    textureStore(color_cutout, vec2<i32>(p.xy), texel(p.y * map_info.x + p.x));
}
