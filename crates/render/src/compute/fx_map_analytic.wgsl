fn contribution(stamp: Stamp, uv: vec2f, pixel: vec2u, prior: f32) -> f32 {
    let squared = fma(uv.y, uv.y, uv.x * uv.x);
    if circular_shape(settings.pattern) && squared > 1.0 { return prior; }
    let coverage = shape_coverage(settings.pattern, uv.x, uv.y, squared, settings.variation, stamp.extra, uv.x > 0.0);
    let value = flush(coverage * stamp.tint);
    if settings.mode != 0u { return max(prior, value); }
    if value != 0.0 { return prior + value; }
    return prior;
}
