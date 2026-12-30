// Match pattern/coordinates/oblique.rs. Each stage discards different low
// columns, so a single inverse rotation at the pixel center is insufficient
fn plane_half_span(end: f32, start: f32) -> f32 {
    let exponent = max(axis_exponent(end), axis_exponent(start));
    if exponent == 0 { return 0.0; }
    let power = exponent - 127 - 24;
    let inverse = bitcast<f32>(u32(127 - power) << 23u);
    let delta = i32(end * inverse) - i32(start * inverse);
    let value = axis_float(u32(abs(delta)), power - 1);
    return select(value, -value, delta < 0);
}

fn plane_shift_right(value: vec2u, shift: u32) -> vec2u {
    if shift == 0u { return value; }
    if shift >= 64u { return vec2u(0u); }
    if shift >= 32u { return vec2u(value.y >> (shift - 32u), 0u); }
    return vec2u((value.x >> shift) | (value.y << (32u - shift)), value.y >> shift);
}

fn plane_shift_left(value: vec2u, shift: u32) -> vec2u {
    if shift == 0u { return value; }
    if shift >= 64u { return vec2u(0u); }
    if shift >= 32u { return vec2u(0u, value.x << (shift - 32u)); }
    return vec2u(value.x << shift, (value.y << shift) | (value.x >> (32u - shift)));
}

fn plane_align(value: vec2u, shift: i32) -> vec2u {
    if shift < 0 { return plane_shift_right(value, u32(-shift)); }
    return plane_shift_left(value, u32(shift));
}

fn plane_signed(value: vec2u, negative: bool) -> vec2u {
    return select(value, axis_negate(value), negative);
}

fn plane_float(value: vec2u, power: i32) -> f32 {
    let negative = i32(value.y) < 0;
    let magnitude = axis_wide_float(plane_signed(value, negative), power);
    return select(magnitude, -magnitude, negative);
}

// At an opposite square corner both slopes share the anchor. Keep two
// guard bits through the subtraction before truncating to the stored gradient
fn shared_slope(basis: f32, span: f32, exponent: i32) -> i32 {
    if span == 0.0 { return 0; }
    let product = gradient_product(basis, abs(span));
    let units = plane_shift_right(product, u32(21 + exponent - axis_exponent(span)));
    return select(i32(units.x), -i32(units.x), span < 0.0);
}

fn plane_gradient(basis: f32, start: f32, end: f32, anchor: f32, shared_anchor: bool) -> f32 {
    if shared_anchor {
        let a = plane_half_span(end, anchor);
        let b = plane_half_span(start, anchor);
        let exponent = max(axis_exponent(a), axis_exponent(b));
        let delta = shared_slope(basis, a, exponent) - shared_slope(basis, b, exponent);
        let value = axis_float(u32(abs(delta)), axis_exponent(basis) + exponent - 254 - 25);
        return select(value, -value, delta < 0);
    }

    let span = plane_half_span(end, start);
    let gradient = axis_gradient(basis, abs(span));
    return select(gradient, -gradient, span < 0.0);
}

fn plane_integer(value: i32) -> vec2u {
    return vec2u(u32(value), select(0u, 0xffffffffu, value < 0));
}

fn plane_origin(vertex: f32, offset: vec2i, gradient: vec2f) -> f32 {
    var scale = axis_exponent(vertex);
    for (var i = 0u; i < 2u; i++) {
        if offset[i] != 0 && gradient[i] != 0.0 {
            let leading = 31 - i32(countLeadingZeros(u32(abs(offset[i]))));
            scale = max(scale, axis_exponent(gradient[i]) + leading);
        }
    }
    if scale == 0 { return 0.0; }

    let power = scale - 127 - 28;
    let inverse = bitcast<f32>(u32(127 - power) << 23u);
    var sum = plane_integer(i32(vertex * inverse));
    for (var i = 0u; i < 2u; i++) {
        sum = axis_add(sum, plane_integer(offset_term(offset[i], gradient[i], scale)));
    }
    return plane_float(sum, power);
}

fn oblique_vertex(x: f32, y: f32, scale: vec2f, axes: vec2f) -> vec2f {
    return vec2f(fma(y, axes.x, x * axes.y), fma(y, axes.y, -x * axes.x)) * scale;
}

fn oblique_projection(first: vec2u, offset: vec2i, anchor: u32, square: bool,
                      low: vec2f, high: vec2f, basis: vec2f, scale: vec2f, axes: vec2f) -> Projection {
    let start = oblique_vertex(low.x, low.y, scale, axes);
    let right = oblique_vertex(high.x, low.y, scale, axes);
    let bottom = oblique_vertex(low.x, high.y, scale, axes);
    let vertex = select(select(start, right, anchor == 1u), bottom, anchor == 2u);
    var projection: Projection;
    projection.first = first | vec2u(ROTATED_PLANE, 0u);
    for (var i = 0u; i < 2u; i++) {
        let dx = plane_gradient(basis.x, start[i], right[i], vertex[i], square && anchor == 2u);
        let dy = plane_gradient(basis.y, start[i], bottom[i], vertex[i], square && anchor == 1u);
        projection.gradient[i] = select(dx, dy, i == 1u);
        projection.cross_gradient[i] = select(dy, dx, i == 1u);
        projection.origin_value[i] = plane_origin(vertex[i], offset, vec2f(dx, dy));
    }
    return projection;
}

// Reject a whole bin only if one signed coordinate stays outside [-1, 1].
// The margin covers F32 evaluation, paired lanes and fixed-point truncation.
// Use absolute terms before cancellation, especially for thin rotated marks.
fn outside_oblique_bin(proj: Projection, bin: vec2u) -> bool {
    let origin = proj.first & vec2u(FIRST_PIXEL & 0xfffffffcu);
    let extent = vec2f(vec2u(1u) << settings.bin_shift);
    let midpoint = (vec2f(bin) + 0.5) * extent - vec2f(origin);
    let direct = midpoint * proj.gradient;
    let cross = midpoint.yx * proj.cross_gradient;
    let center = proj.origin_value + direct + cross;
    let spread = 0.5 * (extent * abs(proj.gradient) + extent.yx * abs(proj.cross_gradient));
    let magnitude = abs(proj.origin_value) + abs(direct) + abs(cross) + spread;
    let margin = (1.0 + magnitude) * 0.000002;
    return any(abs(center) > vec2f(1.0) + spread + margin);
}

// Adjacent samples share a midpoint. Half of the low gradient bits below
// one quarter of the dominant slope's ulp shift the two lanes oppositely
fn plane_step(slope: f32, distance: u32, exponent: i32) -> vec2u {
    if slope == 0.0 { return vec2u(0u); }
    let gap = exponent - axis_exponent(slope);
    let mantissa = axis_mantissa(slope);
    let width = u32(clamp(gap - 2, 0, 24));
    let correction = mantissa & ((1u << width) - 1u);
    let product = axis_product(2u * distance + 1u, mantissa);
    let adjusted = axis_add(product, plane_signed(vec2u(correction, 0u), (distance & 1u) != 0u));
    let shift = 5 - gap;
    let aligned = plane_align(adjusted, shift);
    if slope >= 0.0 { return aligned; }
    // Only the smaller slope can have a fractional quantum, so floor it before summation
    let tail = shift < 0 && any(plane_align(aligned, -shift) != adjusted);
    return axis_negate(axis_add(aligned, vec2u(u32(tail), 0u)));
}

fn oblique_sample(base: f32, slopes: vec2f, distance: vec2u) -> f32 {
    let exponent = max(axis_exponent(slopes.x), axis_exponent(slopes.y));
    if exponent == 0 { return base; }
    let quantum = exponent - 127 - 23 - 6;
    let mantissa = select(axis_mantissa(base), 0u, base == 0.0);
    let origin = plane_align(vec2u(mantissa, 0u), axis_exponent(base) - exponent + 6);
    var value = plane_signed(origin, base < 0.0);
    value = axis_add(value, plane_step(slopes.x, distance.x, exponent));
    value = axis_add(value, plane_step(slopes.y, distance.y, exponent));
    if i32(value.y) < 0 { value = axis_add(value, vec2u(1u, 0u)); }
    return plane_float(value, quantum);
}
