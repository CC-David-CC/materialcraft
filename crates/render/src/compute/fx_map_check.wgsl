// Prefix the existing stamp buffer so validation still fits four storage bindings.
struct CheckedStamps {
    overflow: atomic<u32>,
    items: array<u32>,
}
@group(0) @binding(1) var<storage, read_write> metadata: CheckedStamps;

fn check_accumulator(previous: vec4f, value: vec4f, channels: u32) -> vec4f {
    var stored = value;
    for (var channel = 0u; channel < channels; channel++) {
        let magnitude = bitcast<u32>(value[channel]) & 0x7fffffffu;
        // The CPU preserves an undefined background channel as a canonical NaN
        if magnitude > 0x7f800000u && (bitcast<u32>(previous[channel]) & 0x7fffffffu) > 0x7f800000u {
            stored[channel] = bitcast<f32>(0x7fffffffu);
        } else if magnitude >= 0x7f800000u {
            atomicStore(&metadata.overflow, 1u);
        }
    }
    return stored;
}
