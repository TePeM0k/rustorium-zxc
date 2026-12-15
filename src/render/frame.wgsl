struct View {
    view_projection: mat4x4<f32>,
    eye: vec4<f32>,
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    viewport: vec4<f32>,
    effects: vec4<f32>,
    highlight: vec4<f32>,
    held_transform: mat4x4<f32>,
    weapon_transform: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(1) var menu_background: texture_2d<f32>;
@group(1) @binding(2) var menu_sampler: sampler;

const SUN: vec3<f32> = vec3(-0.420, 0.320, -0.849);
const HORIZON: vec3<f32> = vec3(0.77, 0.89, 0.92);

fn linear_rgb(color: vec3<f32>) -> vec3<f32> {
    return select(color / 12.92, pow((color + 0.055) / 1.055, vec3(2.4)), color > vec3(0.04045));
}

fn output_color(linear_color: vec3<f32>) -> vec4<f32> {
    let color = clamp(linear_color, vec3(0.0), vec3(1.0));
    if view.viewport.z > 0.5 {
        return vec4(color, 1.0);
    }
    let srgb = select(color * 12.92, 1.055 * pow(color, vec3(1.0 / 2.4)) - 0.055, color > vec3(0.0031308));
    return vec4(srgb, 1.0);
}

fn grain(p: vec3<i32>) -> f32 {
    let bits = bitcast<vec3<u32>>(p);
    var seed = bits.x * 0x9e3779b9u ^ bits.y * 0x85ebca6bu ^ bits.z * 0xc2b2ae35u;
    seed = (seed ^ (seed >> 16u)) * 0x7feb352du;
    seed = (seed ^ (seed >> 15u)) * 0x846ca68bu;
    return f32((seed ^ (seed >> 16u)) & 0xffffu) / 65535.0;
}

struct ScreenVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn fullscreen_vs(@builtin(vertex_index) vertex_index: u32) -> ScreenVertex {
    let points = array(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    let point = points[vertex_index];
    return ScreenVertex(vec4(point, 0.999, 1.0), point);
}

@fragment
fn menu_background_fs(input: ScreenVertex) -> @location(0) vec4<f32> {
    let image = vec2<f32>(textureDimensions(menu_background));
    let window = view.viewport.xy;
    let scale = max(window.x / image.x, window.y / image.y);
    let visible = window / (image * scale);
    let uv = vec2(0.5) + input.ndc * vec2(0.5, -0.5) * visible;
    return textureSample(menu_background, menu_sampler, uv);
}

@fragment
fn sky_fs(input: ScreenVertex) -> @location(0) vec4<f32> {
    let ray = normalize(view.forward.xyz + input.ndc.x * view.right.xyz + input.ndc.y * view.up.xyz);
    let horizon = mix(vec3(0.55, 0.75, 0.83), HORIZON, smoothstep(-0.65, 0.0, ray.y));
    var sky = mix(horizon, vec3(0.25, 0.59, 0.82), smoothstep(-0.03, 0.72, ray.y));
    let sun_distance = distance(ray, SUN);
    sky = mix(sky, vec3(1.0, 0.89, 0.64), (1.0 - smoothstep(0.04, 0.28, sun_distance)) * 0.35);
    sky = mix(sky, vec3(1.0, 0.98, 0.80), 1.0 - smoothstep(0.036, 0.045, sun_distance));

    if ray.y > 0.028 {
        // Project onto a plane, then quantize to give the clouds block-shaped edges.
        let cloud_position = view.eye.xz + ray.xz * (32.0 - view.eye.y) / ray.y;
        let tile = floor(cloud_position * 0.5);
        let grid = vec2(18.0, 13.0);
        let cell = floor(tile / grid);
        let seed = vec2<i32>(cell);
        let center = vec2(8.0 + floor(grain(vec3(seed, 25)) * 3.0), 5.0 + floor(grain(vec3(seed, 36)) * 3.0));
        let local = tile - cell * grid - center;
        let band = abs(local.x) <= 4.0 && abs(local.y) <= 1.0;
        let tuft = abs(local.x + 1.0) <= 2.0 && local.y <= 2.0 && local.y >= 0.0;
        let tail = abs(local.x - 4.0) <= 2.0 && local.y == -1.0;
        let cloud = select(vec3(0.83, 0.91, 0.93), vec3(0.99, 0.985, 0.94), local.y > -1.0);
        if band || tuft || tail {
            sky = mix(sky, cloud, smoothstep(0.028, 0.24, ray.y) * 0.94);
        }
    }
    return output_color(linear_rgb(sky));
}

@fragment
fn reticle_fs(input: ScreenVertex) -> @location(0) vec4<f32> {
    let delta = abs(input.clip.xy - view.viewport.xy * 0.5);
    let along = max(delta.x, delta.y);
    let across = min(delta.x, delta.y);
    if across > 2.0 || along > 10.0 || along < 2.0 {
        discard;
    }
    let inner = across <= 1.0 && along >= 3.0 && along <= 9.0;
    let color = select(vec3(0.14, 0.21, 0.23), vec3(0.96, 0.99, 0.94), inner);
    return output_color(linear_rgb(color));
}

@fragment
fn feedback_fs(input: ScreenVertex) -> @location(0) vec4<f32> {
    let edge = smoothstep(0.10, 1.13, dot(input.ndc, input.ndc * vec2(0.92, 0.97)));
    let death = smoothstep(0.0, 1.0, view.effects.y);
    let hurt_tint = mix(vec3(0.92, 0.13, 0.19), vec3(0.64, 0.025, 0.076), edge);
    let death_tint = mix(vec3(0.17, 0.065, 0.075), vec3(0.075, 0.022, 0.037), edge);
    let tint = mix(hurt_tint, death_tint, death);
    let opacity = mix(view.effects.x * mix(0.06, 0.78, edge), mix(0.62, 0.94, edge), death);
    return vec4(output_color(linear_rgb(tint)).rgb, opacity);
}
