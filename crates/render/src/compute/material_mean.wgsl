// Sum the exact stored f32 values, including the rounding of each decoded U16
// The smallest nonzero channel is at least 2^-16, so 39 fractional bits suffice
@group(0) @binding(0) var<storage, read> source: array<u32>;
@group(0) @binding(1) var<storage, read> normalized: array<f32>;
@group(0) @binding(2) var<storage, read_write> partials: array<vec4u>;
@group(0) @binding(3) var<uniform> plane: vec4u;

const WORKGROUP_SIZE = 128u;
const PIXELS_PER_GROUP = 2048u;
const FRACTION_BITS = 23u;
const EXPONENT_BIAS = 127u;
const MIN_EXPONENT = EXPONENT_BIAS - 16u;
const IMPLICIT_BIT = 1u << FRACTION_BITS;

// A single invalid sample must exceed the maximum group sum without overflowing the high word
const INVALID_HIGH = 1u << 20u;

var<workgroup> low: array<vec4u, WORKGROUP_SIZE>;
var<workgroup> high: array<vec4u, WORKGROUP_SIZE>;

@compute @workgroup_size(WORKGROUP_SIZE)
fn reduce_mean(@builtin(local_invocation_index) lane: u32, @builtin(workgroup_id) group: vec3u) {
    var low_sum = vec4u(0u);
    var high_sum = vec4u(0u);
    for (var offset = lane; offset < PIXELS_PER_GROUP; offset += WORKGROUP_SIZE) {
        let i = group.x * PIXELS_PER_GROUP + offset;
        if i >= plane.x { break; }
        var bits: vec4u;
        if plane.y == 1u {
            bits = vec4u(source[i]);
        } else {
            let rg = source[i * 2u];
            let ba = source[i * 2u + 1u];
            bits = bitcast<vec4u>(vec4f(normalized[rg & 65535u], normalized[rg >> 16u],
                                        normalized[ba & 65535u], normalized[ba >> 16u]));
        }

        let exponent = bits >> vec4u(FRACTION_BITS);
        let nonzero = (bits & vec4u(0x7fffffffu)) != vec4u(0u);
        let invalid = (exponent < vec4u(MIN_EXPONENT)) | (bits > vec4u(0x3f800000u));
        let shift = clamp(exponent, vec4u(MIN_EXPONENT), vec4u(EXPONENT_BIAS)) - vec4u(MIN_EXPONENT);
        let mantissa = select(vec4u(0u), (bits & vec4u(IMPLICIT_BIT - 1u)) | vec4u(IMPLICIT_BIT), nonzero);
        let next = low_sum + (mantissa << shift);
        high_sum += ((mantissa >> vec4u(1u)) >> (vec4u(31u) - shift)) + vec4u(next < low_sum);

        // Reject arbitrary float samples instead of reporting a rounded approximation
        high_sum += select(vec4u(0u), vec4u(INVALID_HIGH), invalid & nonzero);
        low_sum = next;
    }
    low[lane] = low_sum;
    high[lane] = high_sum;
    for (var step = WORKGROUP_SIZE / 2u; step != 0u; step >>= 1u) {
        workgroupBarrier();
        if lane < step {
            let merged = low[lane] + low[lane + step];
            high[lane] += high[lane + step] + vec4u(merged < low[lane]);
            low[lane] = merged;
        }
    }
    if lane == 0u {
        partials[2u * (plane.z + group.x)] = low[0];
        partials[2u * (plane.z + group.x) + 1u] = high[0];
    }
}
