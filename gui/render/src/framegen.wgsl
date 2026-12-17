// Frame generation: a picture halfway between two finished frames.
//
// The motion d from the previous frame to this one comes from FSR 3's optical flow
// (framegen_flow.wgsl), one per 8x8 block.
// composite: fetches both frames along the motion; where they disagree the motion is
//            wrong (something appeared or left), and a plain blend hides that best.

struct VsOut { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> }

@vertex fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VsOut;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@group(0) @binding(0) var prev_frame: texture_2d<f32>;
@group(0) @binding(1) var cur_frame: texture_2d<f32>;
@group(0) @binding(2) var flow_in: texture_2d<f32>;
@group(0) @binding(3) var linear_clamp: sampler;

fn rgb_at(texture: texture_2d<f32>, uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(texture, linear_clamp, uv, 0.0).rgb;
}

@fragment fn fs_composite(input: VsOut) -> @location(0) vec4<f32> {
    let pixel = 1.0 / vec2<f32>(textureDimensions(cur_frame));
    let motion = textureSampleLevel(flow_in, linear_clamp, input.uv, 0.0).xy * pixel * 0.5;
    let before = rgb_at(prev_frame, input.uv - motion);
    let after = rgb_at(cur_frame, input.uv + motion);
    let difference = abs(before - after);
    let disagreement = max(difference.r, max(difference.g, difference.b));
    let still = (rgb_at(prev_frame, input.uv) + rgb_at(cur_frame, input.uv)) * 0.5;
    let moved = (before + after) * 0.5;
    return vec4<f32>(mix(moved, still, smoothstep(0.10, 0.35, disagreement)), 1.0);
}
