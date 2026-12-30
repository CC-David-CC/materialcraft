// Device implementation of ReliefMesh::raise and BvhLayout::refit

struct Vertex { position: vec4<f32>, normal: vec4<f32>, tangent: vec4<f32>, uv: vec4<f32> }
struct BoxNode { lo: vec4<f32>, hi: vec4<f32>, span: vec4<u32> }

// Must match the rows relief.rs writes
struct Params {
    // Vertices, spots, triangles and tree nodes
    counts: vec4<u32>,
    // Table offsets for vertex spots, sampler ranges, samplers and four-word spot directions
    spots: vec4<u32>,
    // Table offsets for spot corner ranges, corners, triangle vertices and inner nodes by level
    faces: vec4<u32>,
    // Where `scratch` holds each spot's offset, each triangle's face normal and each spot's normal
    scratch: vec4<u32>,
    // The reduced height's width and height
    height_size: vec4<u32>,
    // Depth, level, and the repeats along U and V
    shape: vec4<f32>,
}

@group(0) @binding(0) var<uniform> p: Params;
// The inner nodes one fit_inner dispatch fits: where they start in the level table, and how many
@group(0) @binding(1) var<uniform> level: vec4<u32>;
@group(0) @binding(2) var<storage, read> tables: array<u32>;
@group(0) @binding(3) var<storage, read> base: array<Vertex>;
@group(0) @binding(4) var<storage, read> height: array<f32>;
@group(0) @binding(5) var<storage, read> triangles: array<vec4<u32>>;
@group(0) @binding(6) var<storage, read_write> scratch: array<vec4<f32>>;
@group(0) @binding(7) var<storage, read_write> vertices: array<Vertex>;
@group(0) @binding(8) var<storage, read_write> nodes: array<BoxNode>;
// The lowest corner as the order keys' complements, then the highest corner as order keys
@group(0) @binding(9) var<storage, read_write> bounds: array<atomic<u32>, 6>;

// Must match WORKGROUP in relief.rs
const WORKGROUP = 64u;
// The largest float below one, where Image::sample wraps a coordinate of one
const BELOW_ONE_BITS = 0x3f7fffffu;
// f32::MAX, where the host's box fit starts
const LARGEST_BITS = 0x7f7fffffu;

var<workgroup> group_bounds: array<atomic<u32>, 6>;

/// The item of an invocation: the dispatch spreads over rows of workgroups when one row cannot hold them
fn item(id: vec3<u32>, groups: vec3<u32>) -> u32 {
    return id.x + id.y * groups.x * WORKGROUP;
}

fn finite(value: f32) -> bool {
    return (bitcast<u32>(value) & 0x7f800000u) != 0x7f800000u;
}

/// glam's `try_normalize`: the unit vector with 1 in w, or zero where there is none
fn unit(value: vec3<f32>) -> vec4<f32> {
    let magnitude = sqrt(dot(value, value));
    if (magnitude > 0.0 && finite(magnitude)) {
        let reciprocal = 1.0 / magnitude;
        if (finite(reciprocal)) {
            return vec4(value * reciprocal, 1.0);
        }
    }
    return vec4(0.0);
}

/// glam's `any_orthonormal_vector`
fn any_orthonormal(n: vec3<f32>) -> vec3<f32> {
    let flip = select(1.0, -1.0, (bitcast<u32>(n.z) >> 31u) != 0u);
    let a = -1.0 / (flip + n.z);
    return vec3(n.x * n.y * a, flip + n.y * n.y * a, -n.y);
}

/// Image::sample's wrap of a coordinate into [0, 1)
fn wrapped(t: f32) -> f32 {
    var r = t - trunc(t);
    if (r < 0.0) {
        r += 1.0;
    }
    return min(r, bitcast<f32>(BELOW_ONE_BITS));
}

/// The reduced height's texel, wrapped around
fn texel(x: i32, y: i32) -> f32 {
    let size = vec2<i32>(p.height_size.xy);
    let at = ((vec2(x, y) % size) + size) % size;
    return height[u32(at.y) * p.height_size.x + u32(at.x)];
}

/// Image::sample_gray of the reduced height, tiled: bilinear between texel centers
fn height_at(u: f32, v: f32) -> f32 {
    if (!finite(u) || !finite(v)) {
        return 0.0;
    }

    let f = vec2(wrapped(u) * f32(p.height_size.x), wrapped(v) * f32(p.height_size.y)) - 0.5;
    let corner = floor(f);
    let t = f - corner;
    let x = i32(corner.x);
    let y = i32(corner.y);

    // Sum at half scale so rounded weights adding to more than one cannot overflow finite taps
    let weights = 0.5 * vec4((1.0 - t.x) * (1.0 - t.y), t.x * (1.0 - t.y), (1.0 - t.x) * t.y, t.x * t.y);

    // A zero-weight neighbor must not contaminate a finite sample with infinity or NaN
    var half_total = 0.0;
    if weights.x != 0.0 { half_total += weights.x * texel(x, y); }
    if weights.y != 0.0 { half_total += weights.y * texel(x + 1, y); }
    if weights.z != 0.0 { half_total += weights.z * texel(x, y + 1); }
    if weights.w != 0.0 { half_total += weights.w * texel(x + 1, y + 1); }

    // Clamp rounding overshoot before restoring the scale, preserving nonfinite contributing taps
    if (finite(half_total)) {
        let half_largest = 0.5 * bitcast<f32>(LARGEST_BITS);
        return 2.0 * clamp(half_total, -half_largest, half_largest);
    }

    return half_total;
}

/// A float's bits in an order that compares like the float: negative values below positive ones
fn ordered(value: f32) -> u32 {
    let bits = bitcast<u32>(value);
    return select(bits | 0x80000000u, ~bits, (bits & 0x80000000u) != 0u);
}

// Each spot moves along its direction by depth times the mean height less the level
// Spots without samplers stay in place
@compute @workgroup_size(64)
fn spot_offsets(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let spot = item(id, groups);
    if (spot >= p.counts.y) {
        return;
    }

    let first = tables[p.spots.y + spot];
    let end = tables[p.spots.y + spot + 1u];
    var offset = vec3(0.0);
    if (first < end) {
        var sum = 0.0;
        for (var i = first; i < end; i++) {
            let uv = base[tables[p.spots.z + i]].uv.xy;
            sum += height_at(uv.x * p.shape.z, uv.y * p.shape.w);
        }
        let at = p.spots.w + 4u * spot;
        let direction = bitcast<vec3<f32>>(vec3(tables[at], tables[at + 1u], tables[at + 2u]));
        offset = direction * p.shape.x * (sum / f32(end - first) - p.shape.y);
    }
    scratch[p.scratch.x + spot] = vec4(offset, 0.0);
}

/// Each vertex moved by its spot's offset, its other attributes as they are, and the raised bounds
@compute @workgroup_size(64)
fn raise_vertices(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let index = item(id, groups);
    if (index < p.counts.x) {
        var row = base[index];
        let position = row.position.xyz + scratch[p.scratch.x + tables[p.spots.x + index]].xyz;
        row.position = vec4(position, 0.0);
        vertices[index] = row;
        for (var axis = 0u; axis < 3u; axis++) {
            atomicMax(&group_bounds[axis], ~ordered(position[axis]));
            atomicMax(&group_bounds[axis + 3u], ordered(position[axis]));
        }
    }

    // One update of the shared bounds per workgroup
    workgroupBarrier();
    if (lane < 6u) {
        let value = atomicLoad(&group_bounds[lane]);
        if (value != 0u) {
            atomicMax(&bounds[lane], value);
        }
    }
}

/// Each triangle's face normal on the raised surface, its length twice its area
@compute @workgroup_size(64)
fn face_normals(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let triangle = item(id, groups);
    if (triangle >= p.counts.z) {
        return;
    }

    let at = p.faces.z + 3u * triangle;
    let a = vertices[tables[at]].position.xyz;
    let b = vertices[tables[at + 1u]].position.xyz;
    let c = vertices[tables[at + 2u]].position.xyz;
    scratch[p.scratch.y + triangle] = vec4(cross(b - a, c - a), 0.0);
}

/// Each spot's normal: the unit sum of the faces around it, in triangle order
@compute @workgroup_size(64)
fn spot_normals(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let spot = item(id, groups);
    if (spot >= p.counts.y) {
        return;
    }

    var sum = vec3(0.0);
    let end = tables[p.faces.x + spot + 1u];
    for (var i = tables[p.faces.x + spot]; i < end; i++) {
        sum += scratch[p.scratch.y + tables[p.faces.y + i] / 3u].xyz;
    }
    scratch[p.scratch.z + spot] = unit(sum);
}

// Each vertex uses its spot's normal when one exists
// Project the original tangent onto the raised surface's tangent plane
@compute @workgroup_size(64)
fn vertex_normals(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let index = item(id, groups);
    if (index >= p.counts.x) {
        return;
    }

    var row = vertices[index];
    let spot = scratch[p.scratch.z + tables[p.spots.x + index]];
    if (spot.w > 0.5) {
        row.normal = vec4(spot.xyz, 0.0);
    }
    let n = row.normal.xyz;
    let tangent = row.tangent.xyz;
    var along = unit(tangent - n * dot(n, tangent));
    if (along.w < 0.5) {
        along = vec4(any_orthonormal(n), 1.0);
    }
    row.tangent = vec4(along.xyz, select(1.0, -1.0, row.tangent.w < 0.0));
    vertices[index] = row;
}

/// Each leaf's box around its triangles' raised corners
@compute @workgroup_size(64)
fn fit_leaves(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let index = item(id, groups);
    if (index >= p.counts.w) {
        return;
    }

    let span = nodes[index].span;
    if (span.x >= span.y) {
        return;
    }

    let largest = bitcast<f32>(LARGEST_BITS);
    var lo = vec3(largest);
    var hi = vec3(-largest);
    for (var t = span.x; t < span.y; t++) {
        let corners = triangles[t].xyz;
        for (var k = 0u; k < 3u; k++) {
            let position = vertices[corners[k]].position.xyz;
            lo = min(lo, position);
            hi = max(hi, position);
        }
    }
    nodes[index].lo = vec4(lo, 0.0);
    nodes[index].hi = vec4(hi, 0.0);
}

/// Each inner node of one level fitted around its two children, whose level was fitted before
@compute @workgroup_size(64)
fn fit_inner(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let index = item(id, groups);
    if (index >= level.y) {
        return;
    }

    // The first child follows its parent; the second follows the first child's subtree
    let node = tables[p.faces.w + level.x + index];
    let first = node + 1u;
    let second = nodes[first].span.z;
    nodes[node].lo = min(nodes[first].lo, nodes[second].lo);
    nodes[node].hi = max(nodes[first].hi, nodes[second].hi);
}
