struct ShearSettings {
    size: vec2<u32>, horizontal: u32, forward: u32,
    slope: f32, maximum: u32, channels: u32, padding: u32,
}
@group(0) @binding(0) var<uniform> s: ShearSettings;
@group(0) @binding(1) var<storage, read> source: array<f32>;
@group(0) @binding(2) var<storage, read_write> destination: array<f32>;
@group(0) @binding(3) var<storage, read> unorm16: array<f32>;

fn shear_level(value: f32) -> u32 {
    let scaled = clamp(value, 0.0, 1.0) * 65535.0;
    let whole = u32(scaled);
    return whole + u32(scaled - f32(whole) >= 0.5);
}

@compute @workgroup_size(8, 8)
fn shear(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= s.size) { return; }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(s.size);
    let translation = s.slope * 0.5;
    var index_a: u32;
    var index_b: u32;
    var fraction: u32;
    if s.horizontal != 0u {
        var v = (s.slope * uv.x + uv.y) - translation;
        if s.forward != 0u { v = fma(-s.slope, 1.0 - uv.x, uv.y) + translation; }
        let tap = axis(v, s.size.y, true);
        index_a = tap.x * s.size.x + id.x;
        index_b = tap.y * s.size.x + id.x;
        fraction = tap.z;
    } else {
        let tap = axis(fma(s.slope, uv.y, uv.x) - translation, s.size.x, true);
        index_a = id.y * s.size.x + tap.x;
        index_b = id.y * s.size.x + tap.y;
        fraction = tap.z;
    }
    let pixel = id.y * s.size.x + id.x;
    for (var channel = 0u; channel < s.channels; channel++) {
        let a = shear_level(source[index_a * s.channels + channel]);
        let b = shear_level(source[index_b * s.channels + channel]);
        let filtered = unorm16[(a * (256u - fraction) + b * fraction + 128u) >> 8u];
        destination[pixel * s.channels + channel] = store_channel(filtered, s.maximum);
    }
}
