struct Params {
    radius: f32,
    selection_enabled: u32,
    scalar: u32,
    pad: u32,
};
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var intermediate: texture_2d<f32>;
@group(0) @binding(2) var horizontal_output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var destination: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(4) var selection_mask: texture_2d<f32>;
@group(0) @binding(5) var<uniform> params: Params;

fn weight(offset: i32) -> f32 {
    let sigma = params.radius / 3.0;
    let d = f32(offset) / sigma;
    return exp(-0.5 * d * d);
}

// Images already contain premultiplied color. Keep it premultiplied in both passes.
@compute @workgroup_size(8, 8)
fn horizontal(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(source));
    let p = vec2<i32>(id.xy);
    if any(p >= size) { return; }
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    let extent = i32(ceil(params.radius));
    for (var i = -extent; i <= extent; i += 1) {
        let w = weight(i);
        let coord = clamp(p + vec2<i32>(i, 0), vec2<i32>(0), size - vec2<i32>(1));
        sum += textureLoad(source, coord, 0) * w;
        total += w;
    }
    textureStore(horizontal_output, p, sum / total);
}

@compute @workgroup_size(8, 8)
fn vertical(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(source));
    let p = vec2<i32>(id.xy);
    if any(p >= size) { return; }
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    let extent = i32(ceil(params.radius));
    for (var i = -extent; i <= extent; i += 1) {
        let w = weight(i);
        let coord = clamp(p + vec2<i32>(0, i), vec2<i32>(0), size - vec2<i32>(1));
        sum += textureLoad(intermediate, coord, 0) * w;
        total += w;
    }
    let original = textureLoad(source, p, 0);
    var amount = 1.0;
    if params.selection_enabled != 0u {
        amount = clamp(textureLoad(selection_mask, p, 0).r, 0.0, 1.0);
    }
    var result = mix(original, sum / total, amount);
    if params.scalar != 0u { result = vec4<f32>(result.r); }
    textureStore(destination, p, result);
}
