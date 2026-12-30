fn fx_store(value: f32, maximum: u32) -> f32 {
    if maximum > 16u { return store_channel(value, maximum); }
    if maximum == 0u || (bitcast<u32>(value) & 0x7fffffffu) >= 0x7f800000u { return value; }
    let bounded = clamp(value, -65504.0, 65504.0);
    var code = pack2x16float(vec2<f32>(bounded, 0.0)) & 65535u;
    if abs(unpack2x16float(code).x) > abs(bounded) { code -= 1u; }
    return unpack2x16float(code).x;
}
