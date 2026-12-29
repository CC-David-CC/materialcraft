struct BoxNode { lo: vec4<f32>, hi: vec4<f32>, span: vec4<u32> }
struct Vertex { position: vec4<f32>, normal: vec4<f32>, tangent: vec4<f32>, uv: vec4<f32> }
struct Ray { origin: vec3<f32>, direction: vec3<f32> }
struct Hit { distance: f32, triangle: u32, weights: vec3<f32> }
struct Layers { color: vec3<f32>, through: vec3<f32> }
struct GroundSurface { color: vec3<f32>, shown: f32 }

@group(0) @binding(0) var<uniform> p: array<vec4<f32>, 43>;
@group(0) @binding(1) var<storage, read> boxes: array<BoxNode>;
@group(0) @binding(2) var<storage, read> vertices: array<Vertex>;
@group(0) @binding(3) var<storage, read> triangles: array<vec4<u32>>;
@group(0) @binding(4) var frame: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(5) var map_sampler: sampler;
@group(0) @binding(6) var env_sampler: sampler;
@group(0) @binding(7) var env_map: texture_2d<f32>;
@group(0) @binding(8) var base_map: texture_2d<f32>;
@group(0) @binding(9) var normal_map: texture_2d<f32>;
@group(0) @binding(10) var rough_map: texture_2d<f32>;
@group(0) @binding(11) var metal_map: texture_2d<f32>;
@group(0) @binding(12) var ao_map: texture_2d<f32>;
@group(0) @binding(13) var emissive_map: texture_2d<f32>;
@group(0) @binding(14) var opacity_map: texture_2d<f32>;
@group(0) @binding(15) var height_map: texture_2d<f32>;
@group(0) @binding(16) var scattering_map: texture_2d<f32>;
@group(0) @binding(17) var scattering_color_map: texture_2d<f32>;
// Load-only masks keep f32 precision without requiring a filterable R32Float adapter.
@group(0) @binding(18) var base_cutout: texture_2d<f32>;
@group(0) @binding(19) var opacity_cutout: texture_2d<f32>;

// After the header and look rows, uniform.rs packs four group slots per row
@group(0) @binding(20) var<storage, read> materials: array<vec4<f32>>;

// The path tracer's running sum per pixel: RGB and the rays in it (a tiny stand-in outside a path tracer pass)
@group(0) @binding(21) var<storage, read_write> accumulation: array<vec4<f32>>;
@group(0) @binding(22) var backdrop_map: texture_2d<f32>;

const PI = 3.141592653589793;

// Must match GROUND_RAYS, GROUND_FADE and GROUND_REACH in preview.rs
const GROUND_RAYS = 8u;
const GROUND_FADE = vec2(1.5, 4.0);
const GROUND_REACH = 1.5;
const MISSED = 0xffffffffu;

// Bound both visible layers and skipped transparent or culled hits as in preview.rs
const MAX_LAYERS = 8u;
const MAX_PASSES = 96u;
const MIN_THROUGHPUT = 1e-3;

// Must match LOOK_ROWS in uniform.rs and PRIMITIVE_BITS in geometry.rs
const LOOK_ROWS = 24u;
const PRIMITIVE_BITS = 22u;
const PRIMITIVE_MASK = 0x3FFFFFu;

/// The look of the material that paints the surface being shaded (`load_look`), row for row as uniform.rs
/// `look_rows` writes it
var<private> q: array<vec4<f32>, LOOK_ROWS>;

// Must match LIGHT_SIZE in preview.rs
const LIGHT_SIZE = 0.1;

/// Rotates the shadow ray pattern per pixel
var<private> shadow_seed: vec2<f32>;

// Must match the reach and WIRE_HALF_WIDTH of the CPU renderer in preview.rs
const AO_REACH = 0.3;
const WIRE_HALF_WIDTH = 0.75;

/// Rotates the ambient occlusion ray pattern per camera ray, from the same seed as the CPU renderer
var<private> ao_seed: vec2<f32>;

/// Where the camera ray started before clipping and how far it had come there, for the wireframe's line width
var<private> wire_eye: vec3<f32>;
var<private> wire_travelled: f32;

fn flag(bit: u32) -> bool { return (u32(p[7].w) & (1u << bit)) != 0u; }

// Mixed shader outputs composite after the lit contributions have been tone mapped
fn mixed_output() -> bool { return flag(7u); }

/// Draw only the triangles' edges: the rest of each triangle lets the ray through
fn wireframe() -> bool { return flag(8u); }

/// The material shows its color as it is (unlit) or mesh data, without the scene's exposure
fn shown_as_is() -> bool { return q[5].w == 1.0 || q[5].w >= MESH_INFO; }

/// A pass of the path tracer: rays add to the frame's running sum, with one diffuse bounce and the ground's reflections
fn path_mode() -> bool { return p[18].w > 0.5; }

/// The frame shows numbers as they are, without exposure, tone curve or display encoding: the alpha view, or a
/// diagnostic mode that shows data (its number is 100 more)
fn raw() -> bool { return flag(0u) || p[17].w >= 100.0; }

fn has_map(bit: u32) -> bool { return (u32(q[2].w) & (1u << bit)) != 0u; }

/// Make `q` the look of the material that paints `triangle`: the slot its material group is given, else the default
fn load_look(triangle: u32) {
    let group = triangles[triangle].w >> PRIMITIVE_BITS;
    let header = materials[0];
    var slot = 0u;
    if (group < u32(header.z)) {
        slot = u32(materials[u32(header.y) + group / 4u][group % 4u]);
    }
    slot = min(slot, u32(header.x) - 1u);
    for (var row = 0u; row < LOOK_ROWS; row++) {
        q[row] = materials[1u + slot * LOOK_ROWS + row];
    }
}

fn norm(value: vec3<f32>) -> vec3<f32> {
    let square = dot(value, value);
    if (square > 1e-20) { return value * inverseSqrt(square); }
    return vec3(0.0);
}

fn max_channel(c: vec3<f32>) -> f32 { return max(c.r, max(c.g, c.b)); }

fn camera_ray(ndc: vec2<f32>) -> Ray {
    let inverse = mat4x4(p[0], p[1], p[2], p[3]);
    let a = inverse * vec4(ndc, 0.0, 1.0);
    let b = inverse * vec4(ndc, 1.0, 1.0);
    return Ray(a.xyz / a.w, norm(b.xyz / b.w - a.xyz / a.w));
}

/// The direction's reciprocal per axis; an axis the ray runs parallel to gets a huge value of its
/// sign, which `enter` reads as parallel
fn reciprocal(direction: vec3<f32>) -> vec3<f32> {
    let parallel = select(vec3(1e30), vec3(-1e30), direction < vec3(0.0));
    return select(1.0 / direction, parallel, abs(direction) < vec3(1e-12));
}

/// Where the ray enters the node's box within `reach`, or -1 where it misses it. Along an axis the ray runs parallel
/// to, an origin inside the slab (its faces included) leaves that axis open and one outside misses
fn enter(node: BoxNode, origin: vec3<f32>, inverse: vec3<f32>, reach: f32) -> f32 {
    let parallel = abs(inverse) >= vec3(1e30);
    if (any(parallel & ((origin < node.lo.xyz) | (origin > node.hi.xyz)))) { return -1.0; }
    let a = (node.lo.xyz - origin) * inverse;
    let b = (node.hi.xyz - origin) * inverse;
    let low = select(min(a, b), vec3(-3.4e38), parallel);
    let high = select(max(a, b), vec3(3.4e38), parallel);
    let near = max(max(low.x, low.y), max(low.z, 0.0));
    let far = min(min(high.x, high.y), min(high.z, reach));
    return select(-1.0, near, near <= far);
}

/// The leaf's triangles tested against the ray, keeping the nearer of them and `hit`
fn leaf(node: BoxNode, ray: Ray, closest_so_far: Hit) -> Hit {
    var hit = closest_so_far;
    for (var t = node.span.x; t < node.span.y; t++) {
        let corner = triangles[t].xyz;
        let a = vertices[corner.x].position.xyz;
        let ab = vertices[corner.y].position.xyz - a;
        let ac = vertices[corner.z].position.xyz - a;
        let cross_dir = cross(ray.direction, ac);
        let det = dot(ab, cross_dir);
        if (abs(det) < 1e-12) { continue; }
        let away = ray.origin - a;
        let u = dot(away, cross_dir) / det;

        // Match the CPU ray test so adjacent triangles meet at a shared edge
        let edge = 1e-5;
        if (u < -edge || u > 1.0 + edge) { continue; }
        let cross_away = cross(away, ab);
        let v = dot(ray.direction, cross_away) / det;
        if (v < -edge || u + v > 1.0 + edge) { continue; }
        let distance = dot(ac, cross_away) / det;
        if (distance > 0.0 && distance < hit.distance) {
            hit = Hit(distance, t, vec3(1.0 - u - v, u, v));
        }
    }
    return hit;
}

/// Boxes the nearer-first walk can hold back; a deeper tree takes the walk in stored order
const HELD = 48u;
override FORCE_STORED_ORDER: bool = false;

fn closest(ray: Ray, reach: f32) -> Hit {
    var hit = Hit(reach, MISSED, vec3(0.0));
    let count = u32(p[31].z);
    let inverse = reciprocal(ray.direction);
    if (count == 0u || enter(boxes[0], ray.origin, inverse, reach) < 0.0) { return hit; }

    // Walk in stored order when the pipeline requires it or the tree is too deep for the held boxes
    if (FORCE_STORED_ORDER || boxes[0].span.w == 0u) {
        var i = 0u;
        while (i < count) {
            let node = boxes[i];
            if (enter(node, ray.origin, inverse, hit.distance) < 0.0) {
                i = node.span.z;
                continue;
            }

            i += 1u;
            hit = leaf(node, ray, hit);
        }
        return hit;
    }

    // Visit the nearer child first and find its sibling by skipping the first subtree
    var held: array<u32, HELD>;
    var depth = 0u;
    var i = 0u;
    loop {
        let node = boxes[i];
        if (node.span.x < node.span.y) {
            hit = leaf(node, ray, hit);
        } else {
            let first = i + 1u;
            let second = boxes[first].span.z;
            let to_first = enter(boxes[first], ray.origin, inverse, hit.distance);
            let to_second = enter(boxes[second], ray.origin, inverse, hit.distance);
            if (to_first >= 0.0 && to_second >= 0.0) {
                let first_nearer = to_first <= to_second;
                held[depth] = select(first, second, first_nearer);
                depth += 1u;
                i = select(second, first, first_nearer);
                continue;
            }

            if (to_first >= 0.0) { i = first; continue; }
            if (to_second >= 0.0) { i = second; continue; }
        }

        // The nearest held box the ray still reaches before the hit so far
        var next = MISSED;
        while (depth > 0u) {
            depth -= 1u;
            let candidate = held[depth];
            if (enter(boxes[candidate], ray.origin, inverse, hit.distance) >= 0.0) {
                next = candidate;
                break;
            }
        }
        if (next == MISSED) { break; }
        i = next;
    }
    return hit;
}

/// Whether anything of the mesh lies on the ray within `reach`: every box in stored order, skipping missed subtrees,
/// until the first triangle it meets
fn blocked(ray: Ray, reach: f32) -> bool {
    let count = u32(p[31].z);
    let inverse = reciprocal(ray.direction);
    var i = 0u;
    while (i < count) {
        let node = boxes[i];
        if (enter(node, ray.origin, inverse, reach) < 0.0) {
            i = node.span.z;
            continue;
        }

        i += 1u;
        if (node.span.x < node.span.y && leaf(node, ray, Hit(reach, MISSED, vec3(0.0))).triangle != MISSED) { return true; }
    }
    return false;
}

/// The share of the point light at `light` that reaches `point` (raised off its surface along `face`) past the mesh:
/// its shadow rays toward points spread over the light's disc that nothing blocks. Always 1 with shadows off
fn light_open(point: vec3<f32>, face: vec3<f32>, light: vec3<f32>) -> f32 {
    let rays = u32(p[40].z);
    if (rays == 0u) { return 1.0; }
    let radius = p[5].w;
    let start = point + face * radius * 1e-4;
    let toward = norm(light - start);
    let side = norm(select(cross(toward, vec3(0.0, 1.0, 0.0)), cross(toward, vec3(1.0, 0.0, 0.0)), abs(toward.y) > 0.9));
    let up = cross(toward, side);
    var open = 0.0;
    for (var i = 0u; i < rays; i++) {
        let u = fract(vec2((f32(i) + 0.5) / f32(rays), f32(reverseBits(i)) * 2.3283064e-10) + shadow_seed);
        let r = sqrt(u.x) * LIGHT_SIZE * radius;
        let phi = u.y * 2.0 * PI;
        let to = light + side * (r * cos(phi)) + up * (r * sin(phi)) - start;
        let distance = length(to);
        if (distance <= 0.0 || !blocked(Ray(start, to / distance), distance)) { open += 1.0; }
    }
    return open / f32(rays);
}

/// The CPU renderer's integer hash to a pair of 0..1 values (`jitter` in preview.rs)
fn hash_pair(x: u32, y: u32) -> vec2<f32> {
    var h = (x * 0x9E3779B1u) ^ (y * 0x85EBCA77u);
    h ^= h >> 15u;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12u;
    return vec2(f32(h & 0xFFFFu), f32(h >> 16u)) / 65536.0;
}

// Cosine-weighted open hemisphere within AO_REACH scene radii, matching the CPU rays
fn ambient_open(point: vec3<f32>, n: vec3<f32>) -> f32 {
    let rays = u32(p[41].x);

    // Match glam's any_orthonormal_pair used by the CPU renderer
    // Reading the sign bit preserves the tangent pair of flipped axis-aligned faces
    let flip = select(1.0, -1.0, (bitcast<u32>(n.z) >> 31u) != 0u);
    let a = -1.0 / (flip + n.z);
    let b = n.x * n.y * a;
    let side = vec3(1.0 + flip * n.x * n.x * a, flip * b, -flip * n.x);
    let up = vec3(b, flip + n.y * n.y * a, -n.y);
    let reach = p[5].w * AO_REACH;
    var open = 0.0;
    for (var i = 0u; i < rays; i++) {
        let u = fract(vec2(f32(i) / f32(rays), f32(reverseBits(i)) * 2.3283064e-10) + ao_seed);
        let r = sqrt(u.x);
        let phi = u.y * 2.0 * PI;
        let direction = side * (r * cos(phi)) + up * (r * sin(phi)) + n * sqrt(max(1.0 - u.x, 0.0));
        if (!blocked(Ray(point, direction), reach)) { open += 1.0; }
    }
    return open / f32(rays);
}

fn tone(x: vec3<f32>) -> vec3<f32> {
    if (!flag(5u)) { return clamp(x, vec3(0.0), vec3(1.0)); }
    let y = x * 0.6;
    return clamp((y * (y * 2.51 + 0.03)) / (y * (y * 2.43 + 0.59) + 0.14), vec3(0.0), vec3(1.0));
}

fn srgb(x: vec3<f32>) -> vec3<f32> {
    let c = clamp(x, vec3(0.0), vec3(1.0));
    return select(1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, 12.92 * c, c <= vec3(0.0031308));
}

fn background(ndc: vec2<f32>, ray: Ray) -> vec3<f32> {
    if (p[15].w == 1.0) { return p[15].rgb; }
    var color = vec3(0.0);
    if (p[15].w == 0.0) {
        let edge = clamp(length(ndc) * 0.75, 0.0, 1.0);
        color = vec3(mix(p[16].x, p[16].y, edge * edge * (3.0 - 2.0 * edge)));
    } else {
        color = textureSampleLevel(backdrop_map, env_sampler, environment_uv(ray.direction), 0.0).rgb * p[4].w;
    }
    if (raw()) { return srgb(tone(color)); }
    if (mixed_output() || p[16].w == 1.0) { return tone(color); }
    return color;
}

/// Where the ray meets the ground plane within `reach`, or -1
fn ground_distance(ray: Ray, reach: f32) -> f32 {
    if (p[39].x < 0.5 || ray.direction.y > -1e-6) { return -1.0; }
    let t = (p[39].y - ray.origin.y) / ray.direction.y;
    return select(-1.0, t, t > 0.0 && t < reach);
}

fn ease(low: f32, high: f32, value: f32) -> f32 {
    let t = clamp((value - low) / (high - low), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

/// The ground plane at `point`: matte, lit by the environment and the ambient light,
/// darkened where the mesh blocks the sky above it, with coverage fading away from the mesh
fn ground(point: vec3<f32>, seed: vec2<f32>) -> GroundSurface {
    let radius = p[5].w;
    let distance = length(vec2(point.x - p[39].w, point.z - p[40].x)) / radius;
    let shown = 1.0 - ease(GROUND_FADE.x, GROUND_FADE.y, distance);
    if (shown <= 0.0) { return GroundSurface(vec3(0.0), 0.0); }

    let start = point + vec3(0.0, radius * 1e-4, 0.0);
    var open = 0.0;
    for (var i = 0u; i < GROUND_RAYS; i++) {
        let u = fract(vec2((f32(i) + 0.5) / f32(GROUND_RAYS), f32(reverseBits(i)) * 2.3283064e-10) + seed);
        let r = sqrt(u.x);
        let phi = u.y * 2.0 * PI;
        let direction = vec3(r * cos(phi), sqrt(max(1.0 - u.x, 0.0)), r * sin(phi));
        if (closest(Ray(start, direction), radius * GROUND_REACH).triangle == MISSED) { open += 1.0; }
    }
    open /= f32(GROUND_RAYS);
    var sky = p[14].rgb;
    if (flag(6u)) { sky += irradiance(vec3(0.0, 1.0, 0.0)); }
    var light = sky * (1.0 - p[39].z * (1.0 - open));
    for (var index = 0u; index < 2u; index++) {
        let lamp = p[26u + index * 2u];
        let direction = norm(lamp.xyz - start);
        if (flag(9u) && lamp.w != 0.0 && direction.y > 0.0) {
            let reaching = 1.0 - p[39].z * (1.0 - light_open(start, vec3(0.0, 1.0, 0.0), lamp.xyz));
            light += p[27u + index * 2u].rgb * direction.y * reaching;
        }
    }
    var lit = light * p[40].y * p[4].w;
    if (mixed_output()) { lit = tone(lit); }

    return GroundSurface(lit, shown);
}

/// Construct a ground reflection ray with the path tracer's roughness sample.
fn mirror_ray(point: vec3<f32>, seed: vec2<f32>, incoming: vec3<f32>) -> Ray {
    let roughness = p[22].w;
    var direction = reflect(incoming, vec3(0.0, 1.0, 0.0));
    if (roughness > 0.0) {
        let u = fract(seed + vec2(0.7548777, 0.5698403));
        let r = sqrt(u.x) * roughness;
        let phi = u.y * 2.0 * PI;
        direction = norm(direction + vec3(r * cos(phi), (u.x - 0.5) * roughness, r * sin(phi)));
        direction.y = max(direction.y, 1e-3);
    }
    return Ray(point + vec3(0.0, p[5].w * 1e-4, 0.0), direction);
}

/// Camera and mirror rays share the same surface visibility and transmission rules.
fn trace_layers(start: Ray, limit: f32) -> Layers {
    var ray = start;
    var reach = limit;
    let step = p[5].w * 1e-4;
    var accumulated = vec3(0.0);
    var through = vec3(1.0);
    var layers = 0u;
    for (var visit = 0u; visit < MAX_PASSES; visit++) {
        let hit = closest(ray, reach);
        if (hit.triangle == MISSED) { break; }
        let shaded = shade(hit, ray);
        var color = shaded.color;
        if (!raw() && !shown_as_is()) {
            color *= p[4].w;
            if (mixed_output()) { color = tone(color); }
        }

        accumulated += color * shaded.opacity * through;
        through *= shaded.through;
        if (max_channel(through) < MIN_THROUGHPUT) { break; }
        if (shaded.opacity > 0.0) {
            layers += 1u;
            if (layers >= MAX_LAYERS) { break; }
        }
        ray.origin += ray.direction * (hit.distance + step);
        reach -= hit.distance + step;
    }
    return Layers(accumulated, through);
}

fn trace(ndc: vec2<f32>) -> vec3<f32> {
    shadow_seed = fract(ndc * vec2(12.9898, 78.233) * 43.758);
    var ray = camera_ray(ndc);
    wire_eye = ray.origin;
    wire_travelled = 0.0;
    let miss = background(ndc, ray);
    var reach = 3.4e38;
    if (flag(4u)) {
        let near = max(0.0, p[6].z);
        let far = max(near, p[6].w);
        if (flag(3u)) {
            let forward = p[5].xyz;
            ray.origin += forward * (near - dot(ray.origin - p[4].xyz, forward));
            reach = far - near;
        } else {
            let along = max(dot(ray.direction, p[5].xyz), 1e-4);
            ray.origin = p[4].xyz + ray.direction * (near / along);
            reach = (far - near) / along;
        }
    }

    // The floor in front of the ray hides what lies beyond it and shows where the mesh does not
    let floor_t = ground_distance(ray, reach);
    let floor_point = ray.origin + ray.direction * floor_t;

    // A mesh surface that lies on the floor (a plane at the floor's height) stays in front of it
    if (floor_t > 0.0) { reach = floor_t + p[5].w * 1e-4; }
    var primary: Layers;
    var floor: GroundSurface;
    var reflected = false;
    var reflected_color = miss;

    // Keep one layered shading call site so software DX12 need not compile two copies of the nested ray loops
    loop {
        let layers = trace_layers(ray, reach);
        if (reflected) {
            var seen = layers.color;
            if (max_channel(layers.through) >= MIN_THROUGHPUT) {
                var behind = floor.color;
                if (flag(6u)) {
                    behind = environment(ray.direction, p[22].w) * p[4].w;
                    if (mixed_output()) { behind = tone(behind); }
                }
                seen += behind * layers.through;
            }
            let lit = mix(floor.color, seen, p[21].w);
            reflected_color = mix(miss, lit, floor.shown);
            break;
        }

        if (max_channel(layers.through) < MIN_THROUGHPUT) { return layers.color; }
        if (floor_t <= 0.0) { return layers.color + miss * layers.through; }

        floor = ground(floor_point, shadow_seed);
        if (floor.shown <= 0.0 || !path_mode() || p[21].w <= 0.0) {
            return layers.color + mix(miss, floor.color, floor.shown) * layers.through;
        }

        primary = layers;
        wire_travelled += dot(floor_point - wire_eye, ray.direction);
        wire_eye = floor_point;
        ray = mirror_ray(floor_point, shadow_seed, ray.direction);
        reach = 3.4e38;
        reflected = true;
    }

    return primary.color + reflected_color * primary.through;
}

@compute @workgroup_size(8, 8)
fn render_viewport(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = p[7].xy;
    if (any(id.xy >= vec2<u32>(size))) { return; }

    // A square count of rays fills a grid in rows; any other count follows a Hammersley set
    let samples = max(u32(p[7].z), 1u);
    let side = u32(round(sqrt(f32(samples))));
    let grid = side * side == samples;

    // A path tracer pass takes the next rays of one Hammersley set over all the rays the frame gathers
    let path = path_mode();
    let done = u32(p[19].w);
    let total = max(u32(p[20].w), 1u);
    var accumulated = vec3(0.0);
    for (var sample = 0u; sample < samples; sample++) {
        var subpixel = vec2((f32(sample) + 0.5) / f32(samples), f32(reverseBits(sample)) * 2.3283064e-10);
        if (grid) { subpixel = (vec2<f32>(f32(sample % side), f32(sample / side)) + 0.5) / f32(side); }
        if (path) {
            let index = done + sample;
            subpixel = vec2((f32(index) + 0.5) / f32(total), f32(reverseBits(index)) * 2.3283064e-10);
        }

        // The ambient occlusion seed of this ray as the CPU renderer numbers it
        var seed = vec2(id.x * samples + sample, id.y);
        if (grid) { seed = id.xy * side + vec2(sample % side, sample / side); }
        ao_seed = hash_pair(seed.x, seed.y);
        let ndc = ((vec2<f32>(id.xy) + subpixel) / size * 2.0 - 1.0) * vec2(1.0, -1.0);
        accumulated += trace(ndc);
    }
    var color = accumulated / f32(samples);
    if (path) {
        // The running sum: the first pass of a view starts it over
        let at = id.y * u32(size.x) + id.x;
        var sum = vec4(accumulated, f32(samples));
        if (done > 0u) { sum += accumulation[at]; }
        accumulation[at] = sum;
        color = sum.rgb / max(sum.w, 1.0);
    }
    if (!raw()) {
        if (!mixed_output() && p[16].w != 1.0) { color = tone(color); }
        color = srgb(color);
    }
    let channel = u32(p[16].z);
    if (channel != 0u) { color = vec3(color[channel - 1u]); }
    textureStore(frame, vec2<i32>(id.xy), vec4(color, 1.0));
}
