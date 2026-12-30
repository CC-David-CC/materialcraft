@group(0) @binding(0) var<storage, read> parameters: array<vec4f>;
@group(0) @binding(1) var<storage, read_write> filter_settings: array<vec4u>;

// Keep the settings layout and operation selector aligned with material.wgsl
const OPERATION = 2u;
const FILTER_PARAMETERS = 3u;
const NORMAL = 2u;
const LEVELS = 3u;
const UNIFORM_COLOR = 4u;
const GRAYSCALE = 5u;
const SHARPEN = 7u;
const HSL = 8u;
const WARP = 9u;
const GRADIENT_DYNAMIC = 13u;
const AFFINE_TRANSFORM = 16u;

@compute @workgroup_size(1)
fn material_scalar() {
    let result = evaluate_function(vec2f(0.5));
    let operation = filter_settings[OPERATION];
    if operation.x == AFFINE_TRANSFORM {
        let translation = bitcast<vec2f>(operation.yz) + result.xy;
        filter_settings[OPERATION] = vec4u(operation.x, bitcast<vec2u>(translation), operation.w);
        return;
    }

    let value = result.x;
    let dimensions = filter_settings[0];
    let lane = u32(parameters[0].x);
    if operation.x == LEVELS {
        let width = parameters[0].y;
        var color = clamp(result, vec4f(0.0), vec4f(1.0));
        if width == 1.0 {
            color = vec4f(color.xxx, 1.0);
        } else if dimensions.w == 1u {
            // Correct the reciprocal product to match the host's rounded division
            let sum = (color.x + color.y) + color.z;
            let estimate = sum * (1.0 / 3.0);
            color = vec4f(fma(fma(-estimate, 3.0, sum), 1.0 / 3.0, estimate));
        } else if width == 3.0 {
            color.w = 1.0;
        }
        filter_settings[FILTER_PARAMETERS + lane] = bitcast<vec4u>(color);
        return;
    }
    if operation.x == UNIFORM_COLOR {
        let width = parameters[0].y;
        var color = result;
        if width == 1.0 {
            color = vec4f(vec3f(value), 1.0);
        } else if width == 3.0 {
            // A three-component operand lacks the required alpha
            color = vec4f(0.0, 0.0, 0.0, 1.0);
        } else if dimensions.w == 1u {
            let terms = result.xyz * (1.0 / 3.0);
            let fixed_gray = (result.x + result.y + result.z) / 3.0;
            color = vec4f(select(terms.x + terms.y + terms.z, fixed_gray, parameters[0].z != 0.0));
        }
        filter_settings[FILTER_PARAMETERS] = bitcast<vec4u>(color);
        return;
    }
    if operation.x == GRAYSCALE {
        if lane == 4u {
            filter_settings[FILTER_PARAMETERS] = bitcast<vec4u>(result);
        } else if lane == 5u {
            filter_settings[OPERATION].z = bitcast<u32>(value);
        } else {
            filter_settings[FILTER_PARAMETERS][lane] = bitcast<u32>(value);
        }
        return;
    }
    if operation.x == HSL {
        let shift = select((value - 0.5) * 2.0, value * 12.0 - 6.0, lane == 0u);
        filter_settings[FILTER_PARAMETERS][lane] = bitcast<u32>(shift);
        return;
    }
    if operation.x == NORMAL {
        filter_settings[FILTER_PARAMETERS].x = bitcast<u32>(value * f32(dimensions.x) / 256.0);
        return;
    }
    if operation.x == SHARPEN {
        let short_side = f32(min(dimensions.x, dimensions.y));
        let weights = vec2f(value * short_side) / vec2f(dimensions.xy);
        let center = 1.0 + 2.0 * (weights.x + weights.y);
        filter_settings[FILTER_PARAMETERS] = bitcast<vec4u>(vec4f(weights, center, 0.0));
        return;
    }
    if operation.x == GRADIENT_DYNAMIC {
        filter_settings[FILTER_PARAMETERS].x = bitcast<u32>(value);
        return;
    }
    if operation.x == WARP {
        // A pending angle pass consumes the signed strength before writing both steps
        if operation.z != 0u && operation.w != 0u {
            filter_settings[FILTER_PARAMETERS].x = bitcast<u32>(value);
            return;
        }
        let scale = filter_settings[FILTER_PARAMETERS];
        let displacement = bitcast<vec2f>(scale.xy) * value;
        filter_settings[FILTER_PARAMETERS] = vec4u(bitcast<vec2u>(displacement), scale.zw);
        return;
    }

    // Blend modes 0 through 8 clamp opacity before masking
    filter_settings[FILTER_PARAMETERS].x = bitcast<u32>(select(value, clamp(value, 0.0, 1.0), operation.y <= 8u));
}
