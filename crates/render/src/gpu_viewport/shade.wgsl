struct Shaded { color: vec3<f32>, opacity: f32, through: vec3<f32> }
struct Surface {
    n: vec3<f32>, v: vec3<f32>, bitangent: vec3<f32>, point: vec3<f32>, face: vec3<f32>,
    base: vec3<f32>, roughness: f32, metalness: f32, ao: f32,
    scattering: f32, scattering_color: vec3<f32>, coat_n: vec3<f32>, coat_bitangent: vec3<f32>,
}

fn env_direction(d: vec3<f32>) -> vec3<f32> {
    let sin_y = p[13].x;
    let cos_y = p[13].y;
    return vec3(d.x * cos_y + d.z * sin_y, d.y, -d.x * sin_y + d.z * cos_y);
}

fn environment_uv(d: vec3<f32>) -> vec2<f32> {
    let direction = env_direction(d);
    return vec2(atan2(direction.z, direction.x) / (2.0 * PI), acos(clamp(direction.y, -1.0, 1.0)) / PI);
}

fn environment(d: vec3<f32>, rough: f32) -> vec3<f32> {
    return textureSampleLevel(env_map, env_sampler, environment_uv(d), rough * p[31].w).rgb;
}

fn angular_light(normal: vec3<f32>, bands: vec2<f32>) -> vec3<f32> {
    let n = env_direction(normal);
    let x = n.x;
    let y = n.y;
    let z = n.z;
    let first = 0.488603 * bands.x;
    let second = 1.092548 * bands.y;
    let basis = array(0.282095, first * y, first * z, first * x, second * x * y, second * y * z,
        0.315392 * bands.y * (3.0 * z * z - 1.0), second * x * z, 0.546274 * bands.y * (x * x - y * y));
    var color = vec3(0.0);
    for (var i = 0u; i < 9u; i++) { color += p[17u + i].rgb * basis[i]; }
    return max(vec3(0.0), color);
}

fn irradiance(normal: vec3<f32>) -> vec3<f32> {
    return angular_light(normal, vec2(1.0));
}

fn reflectance(ior: f32) -> f32 {
    let i = max(ior, 1.0);
    let r = (i - 1.0) / (i + 1.0);
    return r * r;
}

fn fifth(x: f32) -> f32 { let x2 = x * x; return x2 * x2 * x; }

// Match preview/surface.rs, including the neutral range for quantized center texels.
fn orient_bitangent(tangent: vec3<f32>, bitangent: vec3<f32>, encoded: vec3<f32>, turns: f32) -> vec3<f32> {
    let xy = encoded.xy * 2.0 - 1.0;
    var axis = vec2(1.0, 0.0);
    if (dot(xy, xy) > 1e-4) { axis = normalize(xy); }
    if (turns != 0.0) {
        let theta = turns * 2.0 * PI;
        axis = axis * cos(theta) + vec2(-axis.y, axis.x) * sin(theta);
    }
    return bitangent * axis.x + tangent * axis.y;
}

fn direct(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, diffuse: vec3<f32>, f0: vec3<f32>, rough: f32, edge: vec3<f32>,
          bitangent: vec3<f32>, anisotropy: f32) -> vec3<f32> {
    let ndl = dot(n, l);
    if (ndl <= 0.0) { return vec3(0.0); }
    let ndv = max(dot(n, v), 1e-4);
    let midway = norm(v + l);
    let ndh = max(dot(n, midway), 0.0);
    let vdh = max(dot(v, midway), 0.0);
    let a2 = max(rough * rough * rough * rough, 1e-4);
    var denom = ndh * ndh * (a2 - 1.0) + 1.0;
    if (anisotropy > 0.0) {
        let tangent = norm(cross(bitangent, n));
        if (dot(tangent, tangent) > 0.0) {
            let aspect_squared = 1.0 - 0.9 * anisotropy;
            let x = dot(tangent, midway);
            let y = dot(cross(n, tangent), midway);
            denom = max(x * x * aspect_squared + y * y / aspect_squared + ndh * ndh * a2, 1e-6);
        }
    }
    let d = a2 / (PI * denom * denom);
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let g = ndl / (ndl * (1.0 - k) + k) * ndv / (ndv * (1.0 - k) + k);
    let f = f0 + (edge - f0) * fifth(1.0 - vdh);
    return ((1.0 - f) * diffuse / PI + f * (d * g / (4.0 * ndv * ndl))) * ndl;
}

fn arrived(surface: Surface, index: u32) -> vec3<f32> {
    let light = p[26u + index * 2u];
    let direction = norm(light.xyz - surface.point);
    if (light.w == 0.0 || dot(surface.face, direction) <= 0.0) { return vec3(0.0); }
    return direction;
}

/// The point light's color as much of it reaches the surface: a shadow takes the shadow opacity's share away
fn reaching(surface: Surface, index: u32, scatter: bool) -> vec3<f32> {
    let light = p[26u + index * 2u];
    let color = p[27u + index * 2u].rgb;
    let front = dot(surface.face, light.xyz - surface.point) > 0.0;
    if (light.w == 0.0 || (!front && !scatter)) { return vec3(0.0); }
    let side = select(-surface.face, surface.face, front);
    return color * (1.0 - p[40].w * (1.0 - light_open(surface.point, side, light.xyz)));
}

fn classic(surface: Surface, bounced: vec3<f32>) -> vec3<f32> {
    let s = surface;
    let highlights = q[5].w == 3.0;
    let env = select(0.0, 1.0, flag(6u));
    let gloss = q[5].z;

    // The path tracer samples the light from around the surface, bounced light included
    var around = irradiance(s.n) * env;
    if (path_mode()) { around = bounced; }
    var color = (around + p[14].rgb) * s.base * s.ao;
    if (highlights && flag(6u)) {
        color += environment(reflect(-s.v, s.n), 1.0 - gloss) * q[6].rgb * s.ao;
    }
    for (var index = 0u; index < 2u; index++) {
        let direction = arrived(s, index);
        let light = reaching(s, index, false);
        let facing = max(dot(s.n, direction), 0.0);
        color += s.base * light * facing / PI;
        if (highlights) { color += q[6].rgb * light * pow(max(dot(s.n, norm(s.v + direction)), 0.0), 2.0 + gloss * gloss * 256.0) * facing; }
    }
    return color;
}

struct LitSurface { color: vec3<f32>, through: vec3<f32> }

fn physical(s: Surface, bounced: vec3<f32>) -> LitSurface {
    let ndv = clamp(dot(s.n, s.v), 1e-4, 1.0);
    let metallic = s.metalness;
    let rough = s.roughness;
    let glossy = q[5].w == 4.0;
    let dielectric = reflectance(q[5].x) * (2.0 * q[6].w) * q[3].rgb * q[3].w;
    var f0 = select(mix(dielectric, s.base * q[3].w, metallic), q[6].rgb, glossy);
    if (q[13].x > 0.0) {
        let ior = max(q[13].z, 1.0);
        let inside = sqrt(max(1.0 - (1.0 - ndv * ndv) / (ior * ior), 0.0));
        let path = (2.0 * ior * max(q[13].y, 0.0) * inside) * 2.0 * PI;
        f0 *= mix(vec3(1.0), 1.0 + cos(path / vec3(0.65, 0.53, 0.46)), q[13].x);
    }
    let transmitted = q[12].w * (1.0 - metallic);
    let scattering = mix(s.base, s.scattering_color, s.scattering);
    let flattening = 1.0 + q[5].y * (0.5 * (1.0 - ndv) - 0.25);
    let diffuse = scattering * (1.0 - metallic) * (1.0 - transmitted) * flattening * select(1.0, 1.0 - max_channel(f0), glossy);
    var color = p[14].rgb * diffuse * s.ao;
    if (flag(6u)) {
        let across = cross(cross(s.bitangent, s.v), s.bitangent);
        let bent = norm(mix(s.n, across, q[8].w * min(rough * 5.0, 1.0)));
        let mirror = reflect(-s.v, bent);
        let r = rough * vec4(-1.0, -0.0275, -0.572, 0.022) + vec4(1.0, 0.0425, 1.04, -0.04);
        let a004 = min(r.x * r.x, exp2(-9.28 * ndv)) * r.x + r.y;
        let scale_bias = vec2(-1.04, 1.04) * a004 + r.zw;
        let specular = environment(mirror, rough) * (f0 * scale_bias.x + q[14].rgb * scale_bias.y * select(max(q[3].w, metallic), 1.0, glossy));
        let ambient = irradiance(s.n);

        // The path tracer samples the diffuse light instead, bounced light included (below)
        var diffuse_light = ambient;
        if (path_mode()) { diffuse_light = vec3(0.0); }
        color += (diffuse_light * diffuse + specular) * s.ao;
        if (s.scattering > 0.0) {
            let travel = 2.0 * q[15].x / (1.0 + q[15].x) * (1.0 - q[15].w * ndv);
            let tint = vec3(1.0, 1.0 - 0.5 * q[13].w, 1.0 - q[13].w);
            color += irradiance(-s.n) * s.scattering_color * q[8].rgb * tint * travel * s.scattering * 0.35 * (1.0 - metallic) * s.ao;
        }
        if (q[9].w > 0.0) {
            let edge = pow(1.0 - ndv, 1.0 + 4.0 * (1.0 - q[11].w));
            color += ambient * q[9].rgb * q[9].w * edge * s.ao;
        }
    }
    if (path_mode()) { color += bounced * diffuse * s.ao; }
    let scatter = scattering_medium(transmitted);
    let lights = array(reaching(s, 0u, scatter), reaching(s, 1u, scatter));
    var scattered = vec3(0.0);
    for (var index = 0u; index < 2u; index++) {
        let direction = arrived(s, index);
        color += direct(s.n, s.v, direction, diffuse, f0, rough, q[14].rgb, s.bitangent, q[8].w) * lights[index];
        if (scatter) {
            let toward = norm(p[26u + index * 2u].xyz - s.point);
            if (any(toward != vec3(0.0))) { scattered += lights[index] * phase(dot(toward, -s.v)); }
        }
    }
    let coat = q[10].w;
    if (coat > 0.0) {
        let coat_f0 = reflectance(q[11].x) * q[15].z;
        let coat_ndv = clamp(dot(s.coat_n, s.v), 1e-4, 1.0);
        let fresnel = (coat_f0 + (1.0 - coat_f0) * fifth(1.0 - coat_ndv)) * coat;
        let coat_rough = clamp(q[11].y, 0.02, 1.0);
        color *= mix(vec3(1.0), q[10].rgb, coat) * (1.0 - fresnel) * (1.0 - 0.18 * coat * q[11].z);
        if (flag(6u)) {
            let across = cross(cross(s.coat_bitangent, s.v), s.coat_bitangent);
            let bent = norm(mix(s.coat_n, across, q[16].w * min(coat_rough * 5.0, 1.0)));
            color += environment(reflect(-s.v, bent), coat_rough) * fresnel * s.ao;
        }
        for (var index = 0u; index < 2u; index++) {
            color += direct(s.coat_n, s.v, arrived(s, index), vec3(0.0), vec3(coat_f0), coat_rough, vec3(1.0),
                            s.coat_bitangent, q[16].w) * lights[index] * coat;
        }
    }
    let medium = slab(transmitted, s.n, s.v, rough, scattered);
    return LitSurface(color + medium.color, medium.through);
}

fn parallax(uv: vec2<f32>, view: vec3<f32>) -> vec2<f32> {
    if (p[31].x <= 0.0 || view.z <= 1e-3) { return uv; }
    let across = vec2(-view.x, view.y) / view.z * p[31].x * p[6].xy;
    var shifted = uv - across * (1.0 - clamp(p[31].y, 0.0, 1.0));
    for (var step = 0u; step < 24u; step++) {
        if (textureSampleLevel(height_map, map_sampler, shifted, 0.0).r >= 1.0 - f32(step) / 24.0) { break; }
        shifted += across / 24.0;
    }
    return shifted;
}

/// The shading normal: the normal map (or the material's constant normal) in the tangent frame, or the interpolated
/// normal where the result faces away from the viewer
fn shading_normal(uv: vec2<f32>, nrm: vec3<f32>, tan: vec3<f32>, bit: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    var stored = q[2].rgb;
    if (has_map(1u)) { stored = textureSampleLevel(normal_map, map_sampler, uv, 0.0).rgb; }
    let t = stored * 2.0 - 1.0;
    let n = norm(tan * t.x - bit * t.y * p[30].w + nrm * max(t.z, 0.05));
    return select(n, nrm, dot(n, v) < 0.0);
}

/// The path tracer's one diffuse bounce: the light arriving at `point` from one cosine-weighted direction about `n`, a
/// sample of what the diffuse term gathers. A surface it meets sends back its diffuse share of the environment's
/// irradiance, the ambient light and the point lights (shadowed), and its emission; the ground plane its sky light; the
/// open sky the environment
fn bounce(point: vec3<f32>, face: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let u = fract(shadow_seed + vec2(0.3819660, 0.5698403));
    let r = sqrt(u.x);
    let phi = u.y * 2.0 * PI;
    let side = norm(select(cross(n, vec3(0.0, 1.0, 0.0)), cross(n, vec3(1.0, 0.0, 0.0)), abs(n.y) > 0.9));
    let up = cross(n, side);
    let direction = norm(side * (r * cos(phi)) + up * (r * sin(phi)) + n * sqrt(max(1.0 - u.x, 0.0)));
    if (dot(direction, face) <= 0.0) { return vec3(0.0); }

    let step = p[5].w * 1e-4;
    var ray = Ray(point + face * step, direction);
    let floor_t = ground_distance(ray, 3.4e38);
    var reach = select(3.4e38, floor_t, floor_t > 0.0);

    // Secondary hits change q while the primary material still needs it
    let shading = q;
    var through = vec3(1.0);
    var accumulated = vec3(0.0);
    var layers = 0u;
    for (var visit = 0u; visit < MAX_PASSES; visit++) {
        let hit = closest(ray, reach);
        if (hit.triangle == MISSED) { break; }
        let shaded = bounce_layer(ray, hit);
        accumulated += shaded.color * shaded.opacity * through;
        through *= shaded.through;
        if (max_channel(through) < MIN_THROUGHPUT) { break; }
        if (shaded.opacity > 0.0) {
            layers += 1u;
            if (layers >= MAX_LAYERS) { break; }
        }
        ray.origin += direction * (hit.distance + step);
        reach -= hit.distance + step;
    }
    q = shading;
    if (max_channel(through) < MIN_THROUGHPUT) { return accumulated; }

    if (floor_t > 0.0) {
        var sky = p[14].rgb;
        if (flag(6u)) { sky += irradiance(vec3(0.0, 1.0, 0.0)); }
        return accumulated + through * sky * p[40].y;
    }

    if (flag(6u)) { accumulated += through * environment(direction, 0.0); }
    return accumulated;
}

// Match sample_stored's repeating texel centres and fixed-point weights. Interpolate
// differences so a constant plane remains exactly equal to its threshold.
fn sample_cutout(mask: texture_2d<f32>, uv: vec2<f32>, integer_sampling: bool) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(mask));
    let pos = fract(uv) * vec2<f32>(size) - vec2(0.5);
    let weight = floor(fract(pos) * 256.0 + vec2(0.5)) / 256.0;
    let lo = (vec2<i32>(floor(pos)) + size) % size;
    let hi = (lo + vec2(1)) % size;
    let a = textureLoad(mask, lo, 0).rgb;
    let b = textureLoad(mask, vec2(hi.x, lo.y), 0).rgb;
    let c = textureLoad(mask, vec2(lo.x, hi.y), 0).rgb;
    let d = textureLoad(mask, hi, 0).rgb;
    let top = a + (b - a) * weight.x;
    let bottom = c + (d - c) * weight.x;
    let value = top + (bottom - top) * weight.y;
    if (integer_sampling) { return floor(clamp(value, vec3(0.0), vec3(1.0)) * 65535.0 + vec3(0.5)) / 65535.0; }
    return value;
}

fn surface_alpha(base: vec4<f32>, uv: vec2<f32>) -> f32 {
    var alpha = base.a * q[1].z;
    if (q[20].w > 0.0) {
        let masks = u32(materials[0].w);
        if (has_map(6u) && (masks & 2u) != 0u) {
            // The CPU computes luminance after filtering and quantizing each stored channel.
            let sample = sample_cutout(opacity_cutout, uv, (masks & 8u) != 0u);
            alpha = select(sample.r, sample.r * 0.2126 + sample.g * 0.7152 + sample.b * 0.0722, (masks & 16u) != 0u);
        } else if (has_map(0u) && (masks & 1u) != 0u) {
            alpha = sample_cutout(base_cutout, uv, (masks & 4u) != 0u).r * q[1].z;
        }
        return select(1.0, 0.0, alpha < q[20].w);
    }
    if (has_map(6u)) { alpha = textureSampleLevel(opacity_map, map_sampler, uv, 0.0).r; }
    return clamp(alpha, 0.0, 1.0);
}

// A spare binding stays in its original texture format. Uniforms supply the
// destination row and component separately for the material of each hit.
fn layer_sample(slot: u32, uv: vec2<f32>) -> vec3<f32> {
    switch slot {
        case 0u: { return textureSampleLevel(base_map, map_sampler, uv, 0.0).rgb; }
        case 1u: { return textureSampleLevel(normal_map, map_sampler, uv, 0.0).rgb; }
        case 2u: { return textureSampleLevel(rough_map, map_sampler, uv, 0.0).rgb; }
        case 3u: { return textureSampleLevel(metal_map, map_sampler, uv, 0.0).rgb; }
        case 4u: { return textureSampleLevel(ao_map, map_sampler, uv, 0.0).rgb; }
        case 5u: { return textureSampleLevel(emissive_map, map_sampler, uv, 0.0).rgb; }
        case 6u: { return textureSampleLevel(opacity_map, map_sampler, uv, 0.0).rgb; }
        case 7u: { return textureSampleLevel(height_map, map_sampler, uv, 0.0).rgb; }
        case 8u: { return textureSampleLevel(scattering_map, map_sampler, uv, 0.0).rgb; }
        case 9u: { return textureSampleLevel(scattering_color_map, map_sampler, uv, 0.0).rgb; }
        default: { return vec3(0.0); }
    }
}

fn sample_layers(uv: vec2<f32>) {
    if (q[20].z == 0.0) { return; }
    for (var i = 0u; i < 10u; i++) {
        let code = u32(q[18u + i / 4u][i % 4u]);
        if (code == 0u) { continue; }
        let value = layer_sample(i, uv);
        let row = code / 8u;
        let component = code % 8u;
        if (component == 4u) {
            q[row] = vec4(clamp(value, vec3(0.0), vec3(1.0)), q[row].w);
        } else if (row == 21u) {
            q[row].w = clamp(value.r, -1.0, 1.0);
        } else if (row == 23u) {
            q[row].w = clamp(value.r, 9.0, 91.0);
        } else {
            let ior = (component == 0u && (row == 5u || row == 11u)) || (row == 13u && component == 2u);
            let distance_map = row == 15u && component <= 1u;
            let high = select(select(1.0, 10.0, distance_map), 3.0, ior);
            q[row][component] = clamp(value.r, select(0.0, 1.0, ior), high);
        }
    }
}

fn scattering_medium(weight: f32) -> bool {
    return weight > 0.0 && q[17].w == 0.0 && q[15].y > 0.0 && max_channel(q[21].rgb) > 0.0;
}

// Give a point light a finite Henyey-Greenstein lobe at either endpoint
fn phase(cosine: f32) -> f32 {
    let g = clamp(q[21].w, -0.999, 0.999);
    let d = 1.0 + g * g - 2.0 * g * clamp(cosine, -1.0, 1.0);
    return (1.0 - g * g) / (4.0 * PI * d * sqrt(d));
}

// Single scattering and dispersive environment refraction, as in preview/transmission.rs
fn slab(weight: f32, n: vec3<f32>, v: vec3<f32>, rough: f32, lamps: vec3<f32>) -> LitSurface {
    if (weight <= 0.0) { return LitSurface(vec3(0.0), vec3(0.0)); }
    let tint = q[12].rgb * q[17].rgb;
    if (q[17].w != 0.0) { return LitSurface(vec3(0.0), tint * weight); }
    var through = tint;
    var radiance = vec3(0.0);
    if (q[15].y > 0.0) {
        let path_length = 1.0 / (q[15].y * max(dot(n, v), 0.05));
        through = pow(tint, vec3(path_length));
        if (scattering_medium(weight)) {
            let epsilon = vec3(1.1920929e-7);
            let optical_depth = -log(max(tint, epsilon));
            let correction = max(0.0, max_channel(q[21].rgb - optical_depth));
            through *= exp(-correction * path_length);
            let albedo = q[21].rgb / max(optical_depth + correction, epsilon);
            var incident = lamps + p[14].rgb;
            if (flag(6u)) {
                // Remove the cosine convolution and apply the phase function's SH moments
                let g = q[21].w;
                incident += angular_light(-v, vec2(1.5 * g, 4.0 * g * g));
            }
            radiance = incident * albedo * (1.0 - through);
        }
    }
    if (q[22].w > 0.0 && flag(6u)) {
        // Fraunhofer C, d and F wavelengths in nanometers
        let inv_c = 1.0 / (656.3 * 656.3);
        let inv_d = 1.0 / (587.6 * 587.6);
        let inv_f = 1.0 / (486.1 * 486.1);
        let red_share = (inv_d - inv_c) / (inv_f - inv_c);
        let amplitude = sqrt(reflectance(q[5].x) * q[3].w);
        let ior = (1.0 + amplitude) / (1.0 - amplitude);
        let spread = (ior - 1.0) * q[22].w / max(9.0, q[23].w);
        let red = refract(-v, n, 1.0 / (ior - red_share * spread));
        let green = refract(-v, n, 1.0 / ior);
        let blue = refract(-v, n, 1.0 / (ior + (1.0 - red_share) * spread));
        let spectrum = vec3(environment(red, rough).r, environment(green, rough).g, environment(blue, rough).b);
        let separation = distance(red, blue);
        let resolved = separation / (separation + rough * rough);
        radiance += through * spectrum * resolved;
        through *= 1.0 - resolved;
    }
    return LitSurface(radiance * weight, through * weight);
}

/// One diffuse return without a recursive bounce.
fn bounce_layer(ray: Ray, hit: Hit) -> Shaded {
    load_look(hit.triangle);
    let direction = ray.direction;
    let corners = triangles[hit.triangle].xyz;
    let a = vertices[corners.x];
    let b = vertices[corners.y];
    let c = vertices[corners.z];
    let w = hit.weights;
    var normal = norm(a.normal.xyz * w.x + b.normal.xyz * w.y + c.normal.xyz * w.z);
    if (dot(normal, direction) > 0.0) { normal = -normal; }
    var facing = norm(cross(b.position.xyz - a.position.xyz, c.position.xyz - a.position.xyz));
    if (flag(1u) && dot(facing, direction) > 0.0) { return Shaded(vec3(0.0), 0.0, vec3(1.0)); }
    if (dot(facing, normal) < 0.0) { facing = -facing; }

    var uv = (a.uv.xy * w.x + b.uv.xy * w.y + c.uv.xy * w.z) * p[6].xy;
    if (has_map(7u)) {
        let tangent = norm(a.tangent.xyz * w.x + b.tangent.xyz * w.y + c.tangent.xyz * w.z);
        let tan = norm(tangent - normal * dot(normal, tangent));
        let bit = cross(normal, tan) * select(1.0, -1.0, a.tangent.w < 0.0);
        uv = parallax(uv, vec3(dot(-direction, tan), dot(-direction, bit), dot(-direction, normal)));
    }

    var base = vec4(q[0].rgb, 1.0);
    if (has_map(0u)) { base = textureSampleLevel(base_map, map_sampler, uv, 0.0); }
    var opacity = 1.0;
    if (flag(2u)) { opacity = surface_alpha(base, uv); }
    if (opacity == 0.0) { return Shaded(vec3(0.0), 0.0, vec3(1.0)); }

    var metalness = q[1].y;
    if (has_map(3u)) { metalness = textureSampleLevel(metal_map, map_sampler, uv, 0.0).r; }
    var emission = q[4].rgb * q[4].w;
    if (has_map(5u)) { emission = textureSampleLevel(emissive_map, map_sampler, uv, 0.0).rgb * select(1.0, q[4].w, q[4].w > 0.0); }
    sample_layers(uv);
    let dielectric = 1.0 - clamp(metalness, 0.0, 1.0);
    let transmitted = select(0.0, q[12].w * dielectric, q[5].w == 0.0 || q[5].w == 4.0);

    var radiance = base.rgb * q[0].w + emission;
    var scattered = vec3(0.0);
    if (q[5].w != 1.0) {
        let albedo = base.rgb * q[0].w * dielectric * (1.0 - transmitted);
        let at = ray.origin + direction * hit.distance;
        var arriving = p[14].rgb;
        if (flag(6u)) { arriving += irradiance(normal); }
        radiance = albedo * arriving + emission;
        for (var index = 0u; index < 2u; index++) {
            let lamp = p[26u + index * 2u];
            let toward = norm(lamp.xyz - at);
            let ndl = dot(normal, toward);
            let front = dot(facing, toward) > 0.0;
            let reflect_light = ndl > 0.0 && front;
            let scatter = scattering_medium(transmitted) && any(toward != vec3(0.0));
            if (lamp.w != 0.0 && (reflect_light || scatter)) {
                let shadowed = 1.0 - p[40].w * (1.0 - light_open(at, select(-facing, facing, front), lamp.xyz));
                if (reflect_light) { radiance += albedo / PI * ndl * p[27u + index * 2u].rgb * shadowed; }
                if (scatter) {
                    scattered += p[27u + index * 2u].rgb * shadowed * phase(dot(toward, direction));
                }
            }
        }
    }

    var rough = q[1].x;
    if (transmitted > 0.0 && q[22].w > 0.0 && has_map(2u)) {
        rough = textureSampleLevel(rough_map, map_sampler, uv, 0.0).r;
    }
    let medium = slab(transmitted, normal, -direction, clamp(rough, 0.02, 1.0), scattered);
    return Shaded(radiance + medium.color, opacity, vec3(1.0 - opacity) + medium.through * opacity);
}

/// A vertex color stored as red + 256 green + 65536 blue in 8 bits each, an exact float
fn vertex_color(stored: f32) -> vec3<f32> {
    let packed = u32(stored);
    return vec3(f32(packed & 255u), f32((packed >> 8u) & 255u), f32(packed >> 16u)) / 255.0;
}

/// A color per triangle (`index` as the mesh stores it), so neighbouring triangles differ; matches the CPU's hash
fn primitive_color(index: u32) -> vec3<f32> {
    // 0x25AA2643 is the CPU's second hash term, 0x5BD1E995 * 0x85EBCA77 wrapped to 32 bits
    var h = (index * 0x9E3779B1u) ^ 0x25AA2643u;
    h ^= h >> 15u;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12u;
    let hash = vec2(f32(h & 0xFFFFu), f32(h >> 16u)) / 65536.0;
    return 0.2 + 0.8 * vec3(hash.x, hash.y, 1.0 - hash.x * hash.y);
}

/// A color per UV tile, so neighbouring tiles differ; matches the CPU's `tile_color`
fn tile_color(tile: vec2<f32>) -> vec3<f32> {
    let index = bitcast<vec2<u32>>(vec2<i32>(tile));
    let hash = hash_pair(index.x, index.y);
    return 0.25 + 0.75 * vec3(hash.x, hash.y, 1.0 - hash.x * hash.y);
}

/// Display-encoded sRGB to linear, per channel
fn srgb_to_linear(x: vec3<f32>) -> vec3<f32> {
    return select(pow((x + 0.055) / 1.055, vec3(2.4)), x / 12.92, x <= vec3(0.04045));
}

/// The first model number of the Mesh Info shader; uniform.rs `model` adds what it shows
const MESH_INFO = 10.0;

fn shade(hit: Hit, ray: Ray) -> Shaded {
    load_look(hit.triangle);
    let indices = triangles[hit.triangle].xyz;
    let a = vertices[indices.x];
    let b = vertices[indices.y];
    let c = vertices[indices.z];
    let outward = cross(b.position.xyz - a.position.xyz, c.position.xyz - a.position.xyz);
    if (flag(1u) && dot(outward, ray.direction) > 0.0) { return Shaded(vec3(0.0), 0.0, vec3(1.0)); }
    let w = hit.weights;
    if (wireframe()) {
        // Distance to the nearest edge: each weight times the height of the triangle over that edge
        let doubled_area = length(outward);
        let sides = vec3(length(c.position.xyz - b.position.xyz), length(a.position.xyz - c.position.xyz), length(b.position.xyz - a.position.xyz));

        // Degenerate edges must not divide by zero
        const MIN_EDGE_LENGTH = 1e-12;
        let to_edges = w * doubled_area / max(sides, vec3(MIN_EDGE_LENGTH));
        let to_edge = min(to_edges.x, min(to_edges.y, to_edges.z));
        let camera_distance = wire_travelled + dot(ray.origin + ray.direction * hit.distance - wire_eye, ray.direction);
        if (to_edge > WIRE_HALF_WIDTH * (p[41].y + p[41].z * camera_distance)) { return Shaded(vec3(0.0), 0.0, vec3(1.0)); }
    }
    var nrm = norm(a.normal.xyz * w.x + b.normal.xyz * w.y + c.normal.xyz * w.z);
    let interpolated = nrm;
    if (dot(nrm, ray.direction) > 0.0) { nrm = -nrm; }
    let tangent = norm(a.tangent.xyz * w.x + b.tangent.xyz * w.y + c.tangent.xyz * w.z);
    let tan = norm(tangent - nrm * dot(nrm, tangent));
    let bit = cross(nrm, tan) * select(1.0, -1.0, a.tangent.w < 0.0);
    let v = -ray.direction;
    let mesh_uv = a.uv.xy * w.x + b.uv.xy * w.y + c.uv.xy * w.z;
    var uv = mesh_uv * p[6].xy;
    if (has_map(7u)) { uv = parallax(uv, vec3(dot(v, tan), dot(v, bit), dot(v, nrm))); }
    var base = vec4(q[0].rgb, 1.0);
    if (has_map(0u)) { base = textureSampleLevel(base_map, map_sampler, uv, 0.0); }
    let alpha = surface_alpha(base, uv);
    if (flag(0u)) { return Shaded(vec3(alpha), 1.0, vec3(0.0)); }
    let opacity = select(1.0, alpha, flag(2u));
    var emission = q[4].rgb * q[4].w;
    if (has_map(5u)) {
        emission = textureSampleLevel(emissive_map, map_sampler, uv, 0.0).rgb * select(1.0, q[4].w, q[4].w > 0.0);
    }
    let inspected = u32(p[17].w) % 100u;
    if (inspected != 0u) {
        var shown = emission;
        if (inspected == 2u) {
            shown = mat3x3(vertex_color(a.uv.z), vertex_color(b.uv.z), vertex_color(c.uv.z)) * w;
        } else if (inspected == 3u) {
            shown = vec3(fract(mesh_uv), 0.0);
        } else if (inspected == 4u) {
            shown = norm(outward) * 0.5 + 0.5;
        } else if (inspected == 5u) {
            shown = interpolated * 0.5 + 0.5;
        } else if (inspected == 6u) {
            shown = shading_normal(uv, nrm, tan, bit, v) * 0.5 + 0.5;
        } else if (inspected == 7u) {
            shown = tan * 0.5 + 0.5;
        } else if (inspected == 8u) {
            shown = bit * 0.5 + 0.5;
        } else if (inspected == 9u) {
            shown = primitive_color(triangles[hit.triangle].w & PRIMITIVE_MASK);
        }
        return Shaded(shown, 1.0, vec3(0.0));
    }

    if (q[5].w >= MESH_INFO) {
        let info = u32(q[5].w - MESH_INFO);
        var shown = nrm * 0.5 + 0.5;
        if (info == 1u) {
            shown = tan * 0.5 + 0.5;
        } else if (info == 2u) {
            shown = bit * 0.5 + 0.5;
        } else if (info == 3u) {
            shown = vec3(fract(mesh_uv), 0.0);
        } else if (info == 4u) {
            shown = tile_color(floor(mesh_uv));
        } else if (info == 5u) {
            shown = mat3x3(vertex_color(a.uv.z), vertex_color(b.uv.z), vertex_color(c.uv.z)) * w;
        } else if (info == 6u) {
            shown = (ray.origin + ray.direction * hit.distance - p[42].xyz) / (p[5].w * 2.0) + 0.5;
        }

        // A mixed frame encodes for display after compositing
        if (mixed_output()) { shown = srgb_to_linear(shown); }
        return Shaded(shown, 1.0, vec3(0.0));
    }

    if (q[5].w == 1.0) { return Shaded(base.rgb * q[0].w + emission, opacity, vec3(1.0 - opacity)); }
    sample_layers(uv);
    let base_weighted = base.rgb * q[0].w;
    var roughness = select(q[1].x, 1.0 - q[5].z, q[5].w == 3.0 || q[5].w == 4.0);
    var metalness = q[1].y;
    var ao = q[1].w;
    if (has_map(2u)) { roughness = textureSampleLevel(rough_map, map_sampler, uv, 0.0).r; }
    if (has_map(3u)) { metalness = textureSampleLevel(metal_map, map_sampler, uv, 0.0).r; }
    if (has_map(4u)) { ao = textureSampleLevel(ao_map, map_sampler, uv, 0.0).r; }

    // The renderer's occlusion opacity weakens the darkening
    ao = 1.0 - p[38].w * (1.0 - clamp(ao, 0.0, 1.0));
    let n = shading_normal(uv, nrm, tan, bit, v);
    var face = norm(outward);
    if (dot(face, nrm) < 0.0) { face = -face; }
    var scattering = q[7].w;
    var scattering_color = q[7].rgb;
    if (has_map(8u)) { scattering = textureSampleLevel(scattering_map, map_sampler, uv, 0.0).r; }
    if (has_map(9u)) { scattering_color = textureSampleLevel(scattering_color_map, map_sampler, uv, 0.0).rgb; }
    var grain = bit;
    var coat_grain = bit;
    if (q[8].w > 0.0) { grain = orient_bitangent(tan, bit, q[22].rgb, q[14].w); }
    if (q[16].w > 0.0) { coat_grain = orient_bitangent(tan, bit, q[23].rgb, 0.0); }
    var coat_n = face;
    if (q[10].w > 0.0 && any(q[16].rgb != vec3(0.5, 0.5, 1.0))) {
        let t = q[16].rgb * 2.0 - 1.0;
        let mapped = norm(tan * t.x - bit * t.y * p[30].w + face * max(t.z, 0.05));
        if (dot(mapped, v) >= 0.0) { coat_n = mapped; }
    }
    let surface = Surface(n, v, grain, ray.origin + ray.direction * hit.distance, face, base_weighted,
        clamp(roughness, 0.02, 1.0), clamp(metalness, 0.0, 1.0), clamp(ao, 0.0, 1.0), clamp(scattering, 0.0, 1.0), scattering_color, coat_n, coat_grain);

    // Share the secondary-ray loop between the two lighting models
    var bounced = vec3(0.0);
    if (path_mode()) { bounced = bounce(surface.point, surface.face, surface.n); }

    // Trace ambient occlusion with the CPU's ray origin and occlusion opacity
    // The path tracer's bounced light already sees the mesh, so it traces none
    var occluded = 1.0;
    if (p[41].x > 0.0 && !path_mode()) { occluded = 1.0 - p[38].w * (1.0 - ambient_open(surface.point + face * p[5].w * 2e-4, face)); }
    if (q[5].w == 2.0 || q[5].w == 3.0) {
        return Shaded(classic(surface, bounced) * occluded + emission, opacity, vec3(1.0 - opacity));
    }

    let lit = physical(surface, bounced);
    return Shaded(lit.color * occluded + emission, opacity, vec3(1.0 - opacity) + lit.through * opacity);
}
