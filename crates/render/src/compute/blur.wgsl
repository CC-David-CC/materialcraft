// A pass reduces one axis into successive nonoverlapping regions of the pyramid.
// Pixel values use the host's exact normalized floats, including between the two axes.
// Level zero comes from `base_value`, which the device appends for its storage slot count
// With a fifth slot, level zero is a read-only source binding and the pyramid starts at level one
// With four slots, level zero is copied into the pyramid and `base_elements` is zero
struct Settings {
    width: u32, height: u32, channels: u32, horizontal: u32,
    level: u32, reduce: u32, maximum: u32, scale: f32,
    sheared: u32, base_elements: u32, pad2: u32, pad3: u32,
}
@group(0) @binding(0) var<uniform> s: Settings;
@group(0) @binding(1) var<storage, read_write> pyramid: array<f32>;
@group(0) @binding(2) var<storage, read_write> output_plane: array<f32>;
@group(0) @binding(3) var<storage, read> windows: array<u32>;
@group(0) @binding(4) var<storage, read> unorm16: array<f32>;

fn index(level: u32, along: u32, across: u32, channel: u32) -> u32 {
    let doubled = 2u * s.width * s.height;
    let base = doubled - (doubled >> level);
    let pixel = select(along * s.width + across, across * (s.width >> level) + along, s.horizontal != 0u);
    return (base + pixel) * s.channels + channel;
}

fn level_value(level: u32, along: u32, across: u32, channel: u32) -> f32 {
    let element = index(level, along, across, channel);
    if level == 0u { return base_value(element); }
    return pyramid[element - s.base_elements];
}

fn texel_level(value: f32) -> u32 {
    let scaled = clamp(value, 0.0, 1.0) * 65535.0;
    let whole = u32(scaled);
    return whole + u32(scaled - f32(whole) >= 0.5);
}

const DIRECT_TEXEL = 0xffffffffu;
const ACROSS_SEAM = 0xfffffffeu;

fn read_tap(offset: u32, across: u32, channel: u32) -> f32 {
    let level = windows[offset];
    let along = windows[offset + 1u];
    let fraction = windows[offset + 3u];
    if fraction == ACROSS_SEAM {
        let lines = select(s.width, s.height, s.horizontal != 0u);
        let uv = (f32(across) + 0.5) / f32(lines) + bitcast<f32>(windows[offset + 2u]);
        let tap = axis(uv, lines, true);
        let a = texel_level(level_value(level, along, tap.x, channel));
        let b = texel_level(level_value(level, along, tap.y, channel));
        return unorm16[(a * (256u - tap.z) + b * tap.z + 128u) >> 8u];
    }
    let a = level_value(level, along, across, channel);
    if fraction == DIRECT_TEXEL { return a; }
    let b = level_value(level, windows[offset + 2u], across, channel);
    return unorm16[(texel_level(a) * (256u - fraction) + texel_level(b) * fraction + 128u) >> 8u];
}

@compute @workgroup_size(8, 8)
fn blur(@builtin(global_invocation_id) id: vec3<u32>) {
    let along = select(id.y, id.x, s.horizontal != 0u);
    let across = select(id.x, id.y, s.horizontal != 0u);
    let length = select(s.height, s.width, s.horizontal != 0u);
    let lines = select(s.width, s.height, s.horizontal != 0u);
    if along >= (length >> s.level) || across >= lines { return; }

    for (var channel = 0u; channel < s.channels; channel++) {
        if s.reduce != 0u {
            let a = texel_level(level_value(s.level - 1u, 2u * along, across, channel));
            let b = texel_level(level_value(s.level - 1u, 2u * along + 1u, across, channel));
            let average = unorm16[(a + b + 1u) >> 1u];
            pyramid[index(s.level, along, across, channel) - s.base_elements] = store_channel(average, s.maximum);
        } else {
            var tap = windows[along];
            let end = windows[along + 1u];
            var sum = read_tap(tap, across, channel) * bitcast<f32>(windows[tap + 4u]);
            for (tap += 5u; tap < end; tap += 5u) {
                sum = fma(read_tap(tap, across, channel), bitcast<f32>(windows[tap + 4u]), sum);
            }
            var value = sum * s.scale;
            if s.sheared != 0u {
                let storage_offset = select(0.4 / 65535.0, 0.5 / 256.0, s.maximum == 255u);
                value = fma(sum, s.scale, storage_offset);
            }
            output_plane[index(0u, along, across, channel)] = store_channel(value, s.maximum);
        }
    }
}
