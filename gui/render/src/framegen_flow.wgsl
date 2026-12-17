// Frame generation's motion search, ported from the optical flow of AMD FidelityFX FSR 3
// (FidelityFX SDK, MIT licence: Copyright (C) 2026 Advanced Micro Devices, Inc.):
// ffx_opticalflow_prepare_luma.h, _compute_luminance_pyramid.h, _compute_optical_flow_v5.h,
// _filter_optical_flow_v5.h and _scale_optical_flow_advanced_v5.h.
//
//   frame ─► luma (0..255) ─► pyramid of 7 levels, each half the last
//                                  │
//   coarsest level first:  search ─► filter ─► scale up ─► the next level's search starts there
//                                                     ...
//   level 0:               search ─► filter ─► motion for the composite
//
// search: for each 8x8 block of the current frame, the offset within ±8 pixels around the
//         prediction where the previous frame matches best (sum of absolute differences).
//         Ties go to the offset nearest the prediction. On level 0 a block that matches at
//         no motion at least as well stays still.
// filter: of a block and its eight neighbours, the motion closest to all the others.
// scale:  each block of the next level takes the best of its four nearest coarse motions.
//
// FSR's wave intrinsics and msad4 are replaced by workgroup atomics and plain arithmetic;
// what is computed is the same.

struct Params {
    /// Pyramid level searched; the scale pass reads this level and writes the one below.
    level: u32,
    /// Whether this is the coarsest level: no prediction from above.
    top: u32,
}

@group(0) @binding(0) var color_in: texture_2d<f32>;
@group(0) @binding(1) var luma_cur: texture_2d<u32>;
@group(0) @binding(2) var luma_prev: texture_2d<u32>;
@group(0) @binding(3) var flow_in: texture_2d<i32>;
@group(0) @binding(4) var luma_out: texture_storage_2d<r32uint, write>;
@group(0) @binding(5) var flow_out: texture_storage_2d<rg32sint, write>;
@group(0) @binding(6) var motion_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var<uniform> params: Params;

const BLOCK: i32 = 8;
const RADIUS: i32 = 8;
/// The area searched: a block and the radius around it.
const AREA: i32 = 24;

fn luma_at(texture: texture_2d<u32>, at: vec2<i32>) -> u32 {
    let size = vec2<i32>(textureDimensions(texture));
    return textureLoad(texture, clamp(at, vec2<i32>(0), size - vec2<i32>(1)), 0).r;
}

/// FSR's loads of flow out of bounds read zero, as HLSL's do.
fn flow_at(at: vec2<i32>) -> vec2<i32> {
    let size = vec2<i32>(textureDimensions(flow_in));
    if (any(at < vec2<i32>(0)) || any(at >= size)) {
        return vec2<i32>(0);
    }
    return textureLoad(flow_in, at, 0).xy;
}

fn abs_diff(a: u32, b: u32) -> u32 {
    return max(a, b) - min(a, b);
}

// Luma of the screen, as FSR's for an LDR back buffer (Rec. 709 weights on what is shown).
@compute @workgroup_size(8, 8)
fn prepare_luma(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(color_in);
    if (any(id.xy >= size)) {
        return;
    }
    let rgb = textureLoad(color_in, vec2<i32>(id.xy), 0).rgb;
    let luma = 0.2126 * rgb.r + 0.7152 * rgb.g + 0.0722 * rgb.b;
    textureStore(luma_out, vec2<i32>(id.xy), vec4<u32>(u32(luma * 255.0)));
}

// One level of the pyramid from the one above: the mean of four (FSR uses SPD for this).
@compute @workgroup_size(8, 8)
fn downsample(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(luma_out);
    if (any(id.xy >= size)) {
        return;
    }
    let at = vec2<i32>(id.xy) * 2;
    let sum = luma_at(luma_cur, at) + luma_at(luma_cur, at + vec2<i32>(1, 0))
        + luma_at(luma_cur, at + vec2<i32>(0, 1)) + luma_at(luma_cur, at + vec2<i32>(1, 1));
    textureStore(luma_out, vec2<i32>(id.xy), vec4<u32>(sum / 4u));
}

var<workgroup> block_luma: array<u32, 64>;
var<workgroup> area: array<u32, 576>;
var<workgroup> best: atomic<u32>;

// One workgroup per block, one invocation per offset of the 16x16 searched.
@compute @workgroup_size(16, 16)
fn search(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let block_at = vec2<i32>(group.xy);
    var predicted = vec2<i32>(0);
    if (params.top == 0u) {
        predicted = textureLoad(flow_in, block_at, 0).xy;
    }
    let origin = block_at * BLOCK;
    if (index < 64u) {
        let at = origin + vec2<i32>(i32(index % 8u), i32(index / 8u));
        block_luma[index] = luma_at(luma_cur, at);
    }
    if (index == 0u) {
        atomicStore(&best, 0xffffffffu);
    }
    let area_origin = origin + predicted - vec2<i32>(RADIUS);
    for (var i = index; i < u32(AREA * AREA); i += 256u) {
        let at = area_origin + vec2<i32>(i32(i % u32(AREA)), i32(i / u32(AREA)));
        area[i] = luma_at(luma_prev, at);
    }
    workgroupBarrier();

    let offset = vec2<i32>(local.xy);
    var sad = 0u;
    for (var y = 0; y < BLOCK; y += 1) {
        for (var x = 0; x < BLOCK; x += 1) {
            let a = block_luma[y * BLOCK + x];
            let b = area[(offset.y + y) * AREA + offset.x + x];
            sad += abs_diff(a, b);
        }
    }
    // FSR's EncodeSearchCoord with FFX_OPTICALFLOW_FIX_TOP_LEFT_BIAS: equal sums go to the
    // offset nearest the middle.
    let distance = vec2<u32>(abs(offset - vec2<i32>(RADIUS)));
    let key = (sad << 16u) | (distance.y << 12u) | (distance.x << 8u) | (u32(offset.y) << 4u)
        | u32(offset.x);
    atomicMin(&best, key);
    workgroupBarrier();

    if (index == 0u) {
        let found = atomicLoad(&best);
        var motion = predicted
            + vec2<i32>(i32(found & 0xfu) - RADIUS, i32((found >> 4u) & 0xfu) - RADIUS);
        // FFX_LOCAL_SEARCH_FALLBACK.
        if (params.level == 0u) {
            var still = 0u;
            for (var i = 0; i < 64; i += 1) {
                let at = origin + vec2<i32>(i % BLOCK, i / BLOCK);
                still += abs_diff(block_luma[i], luma_at(luma_prev, at));
            }
            if (still <= (found >> 16u)) {
                motion = vec2<i32>(0);
            }
        }
        textureStore(flow_out, block_at, vec4<i32>(motion, 0, 0));
    }
}

@compute @workgroup_size(8, 8)
fn filter_flow(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(flow_out);
    if (any(id.xy >= size)) {
        return;
    }
    var motions: array<vec2<i32>, 9>;
    var count = 0;
    for (var x = -1; x < 2; x += 1) {
        for (var y = -1; y < 2; y += 1) {
            motions[count] = flow_at(vec2<i32>(id.xy) + vec2<i32>(x, y));
            count += 1;
        }
    }
    var chosen = 0xffffffffu;
    for (var i = 0; i < 9; i += 1) {
        var spread = 0u;
        for (var j = 0; j < 9; j += 1) {
            let delta = motions[i] - motions[j];
            spread += u32(delta.x * delta.x + delta.y * delta.y);
        }
        chosen = min((spread << 4u) | u32(i), chosen);
    }
    textureStore(flow_out, vec2<i32>(id.xy), vec4<i32>(motions[chosen & 0xfu], 0, 0));
}

// Reads level `params.level` (its filtered motion and luma), writes the level below.
@compute @workgroup_size(8, 8)
fn scale(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(flow_out);
    if (any(id.xy >= size)) {
        return;
    }
    let at = vec2<i32>(id.xy);
    var best_sad = 0xffffffffu;
    var best_motion = vec2<i32>(0);
    for (var n = 0; n < 4; n += 1) {
        let offset = vec2<i32>(n % 2 - 1 + at.x % 2, n / 2 - 1 + at.y % 2);
        let motion = flow_at(at / 2 + offset);
        // The block's 4x4 pixels on the coarse level.
        var sad = 0u;
        for (var y = 0; y < 4; y += 1) {
            for (var x = 0; x < 4; x += 1) {
                let pixel = at * 4 + vec2<i32>(x, y);
                sad += abs_diff(luma_at(luma_cur, pixel), luma_at(luma_prev, pixel + motion));
            }
        }
        if (sad < best_sad) {
            best_sad = sad;
            best_motion = motion * 2;
        }
    }
    textureStore(flow_out, at, vec4<i32>(best_motion, 0, 0));
}

// For the composite: the motion from the previous frame to this one, in pixels.
@compute @workgroup_size(8, 8)
fn write_motion(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(motion_out);
    if (any(id.xy >= size)) {
        return;
    }
    // The search found where each block of this frame was in the previous one.
    let motion = -vec2<f32>(textureLoad(flow_in, vec2<i32>(id.xy), 0).xy);
    textureStore(motion_out, vec2<i32>(id.xy), vec4<f32>(motion, 0.0, 1.0));
}
