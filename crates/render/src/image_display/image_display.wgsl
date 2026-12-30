// The 2D view's display pixels of a resident material plane, in the integer steps of the host path
struct Settings {
    // Source width and height, layout (0 scalar, 1 packed RGBA16, 2 RGBA32F), the isolated channel (4 for none)
    source: vec4<u32>,
    // Picture width and height, source pixels per picture texel along each axis, flags
    picture: vec4<u32>,
    // Background size (zero when absent), composite width and height
    background: vec4<u32>,
}

const SRGB_VALUES: u32 = 1u;
const PREMULTIPLIED: u32 = 2u;
const BLACK_BACKDROP: u32 = 4u;
const ALL_CHANNELS: u32 = 4u;
// The background's share in thousandths sits above the flag bits
const MIX_SHIFT: u32 = 8u;
const MIX_ONE: u32 = 1000u;

@group(0) @binding(0) var<uniform> settings: Settings;
@group(0) @binding(1) var<storage, read> source: array<u32>;
@group(0) @binding(2) var<storage, read> background: array<u32>;
@group(0) @binding(3) var picture: texture_storage_2d<rgba8unorm, write>;

// A NaN by its bits: WGSL lets a compiler assume no float is NaN, so `value != value` may fold to false
fn is_nan(value: f32) -> bool {
    return (bitcast<u32>(value) & 0x7fffffffu) > 0x7f800000u;
}

// The host quantizes NaN to zero and clamps everything else into the displayable range
fn stored_byte(value: f32) -> u32 {
    if is_nan(value) { return 0u; }
    return u32(clamp(value, 0.0, 1.0) * 255.0 + 0.5);
}

// The host encodes NaN as zero
fn linear_to_srgb(value: f32) -> f32 {
    if is_nan(value) { return 0.0; }
    if value <= 0.0031308 { return value * 12.92; }
    return 1.055 * pow(value, 1.0 / 2.4) - 0.055;
}

fn display_byte(value: f32) -> u32 {
    if (settings.picture.w & SRGB_VALUES) != 0u { return stored_byte(value); }
    return stored_byte(linear_to_srgb(value));
}

// A 16-bit code to its 8-bit level without a float round trip; equal to rounding code / 65535 * 255
fn code_byte(code: u32) -> u32 {
    return (code * 255u + 32767u) / 65535u;
}

fn code_display_byte(code: u32) -> u32 {
    if (settings.picture.w & SRGB_VALUES) != 0u { return code_byte(code); }
    return stored_byte(linear_to_srgb(f32(code) / 65535.0));
}

// The display bytes of one source pixel: the chosen channel, and brighter when values are read as linear light
fn display_pixel(x: u32, y: u32) -> vec4<u32> {
    let i = y * settings.source.x + x;
    if settings.source.z == 0u {
        let level = display_byte(bitcast<f32>(source[i]));
        return vec4<u32>(level, level, level, 255u);
    }
    var bytes: vec4<u32>;
    if settings.source.z == 2u {
        let j = 4u * i;
        let rgba = bitcast<vec4<f32>>(vec4(source[j], source[j+1u], source[j+2u], source[j+3u]));
        bytes = vec4(display_byte(rgba.r), display_byte(rgba.g), display_byte(rgba.b), stored_byte(rgba.a));
    } else {
        let rg = source[2u * i];
        let ba = source[2u * i + 1u];
        bytes = vec4(code_display_byte(rg & 65535u), code_display_byte(rg >> 16u), code_display_byte(ba & 65535u), code_byte(ba >> 16u));
    }
    let channel = settings.source.w;
    if channel >= ALL_CHANNELS { return bytes; }
    let value = bytes[channel];
    return vec4<u32>(value, value, value, 255u);
}

fn premultiply(channel: u32, alpha: u32) -> u32 {
    return (channel * alpha + 127u) / 255u;
}

// The background's premultiplied colour over black, stretched over the whole image
fn background_at(x: u32, y: u32) -> vec3<u32> {
    let size = settings.background.xy;
    if any(size == vec2<u32>(0u)) { return vec3<u32>(0u); }
    let bx = min(x * size.x / settings.background.z, size.x - 1u);
    let by = min(y * size.y / settings.background.w, size.y - 1u);
    let packed = background[by * size.x + bx];
    let alpha = packed >> 24u;
    return vec3<u32>(premultiply(packed & 255u, alpha), premultiply((packed >> 8u) & 255u, alpha), premultiply((packed >> 16u) & 255u, alpha));
}

// The premultiplied colour of source pixel (x, y) over the backdrop
fn picture_texel(x: u32, y: u32) -> vec4<u32> {
    var at = vec2(x, y);
    let extent = settings.background.zw;
    if any(extent != settings.source.xy) {
        at = ((2u * at + vec2(1u)) * settings.source.xy) / (2u * extent);
    }
    let pixel = display_pixel(at.x, at.y);
    let alpha = pixel.a;
    if alpha == 255u { return pixel; }
    var rgb = pixel.rgb;
    if (settings.picture.w & PREMULTIPLIED) == 0u {
        rgb = vec3<u32>(premultiply(rgb.r, alpha), premultiply(rgb.g, alpha), premultiply(rgb.b, alpha));
    }
    if (settings.picture.w & BLACK_BACKDROP) == 0u { return vec4<u32>(rgb, alpha); }
    return vec4<u32>(rgb, 255u);
}

// The picture cross-faded with the background image, which is opaque over black
fn texel(x: u32, y: u32) -> vec4<u32> {
    let picture_color = picture_texel(x, y);
    let mix_share = settings.picture.w >> MIX_SHIFT;
    if mix_share == 0u { return picture_color; }
    let under = vec4<u32>(background_at(x, y), 255u);
    return (picture_color * (MIX_ONE - mix_share) + under * mix_share + vec4<u32>(MIX_ONE / 2u)) / MIX_ONE;
}

// Each picture texel is the rounded mean of the source pixels its block covers inside the image
@compute @workgroup_size(8, 8)
fn display_picture(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= settings.picture.xy) { return; }
    let factor = settings.picture.z;
    let first = id.xy * factor;
    let last = min(first + vec2<u32>(factor), settings.background.zw);
    var sum = vec4<u32>(0u);
    for (var y = first.y; y < last.y; y++) {
        for (var x = first.x; x < last.x; x++) {
            sum += texel(x, y);
        }
    }
    let count = (last.x - first.x) * (last.y - first.y);
    let mean = min((sum + vec4<u32>(count / 2u)) / count, vec4<u32>(255u));
    textureStore(picture, vec2<i32>(id.xy), vec4<f32>(mean) / 255.0);
}
