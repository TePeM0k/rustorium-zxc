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
    time: vec4<f32>,
    cloud: vec4<f32>,
    sun_view_projection: mat4x4<f32>,
    shadow: vec4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(1) var menu_background: texture_2d<f32>;
@group(1) @binding(2) var menu_sampler: sampler;
@group(1) @binding(3) var cloud_noise_tex: texture_2d<f32>;
@group(1) @binding(4) var cloud_noise_sampler: sampler;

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

@vertex
fn sky_vs(@builtin(vertex_index) vertex_index: u32) -> ScreenVertex {
    let points = array(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    let point = points[vertex_index];
    return ScreenVertex(vec4(point, 1.0, 1.0), point);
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

// A single fixed cloud deck in world space: its altitude never changes and it does not follow
// the camera, so walking or flying gives real parallax. It drifts horizontally with the wind.
const CLOUD_BASE: f32 = 42.0;
const CLOUD_TOP: f32 = 64.0;
const CLOUD_WIND: vec2<f32> = vec2(2.6, 1.1);
// Tileable multi-octave noise texture: 32 lattice cells per tile.
const CLOUD_NOISE_TILE: f32 = 32.0;

// view.cloud = (time, draw distance, coverage 0..1, quality 0/1/2, -1 when disabled).

fn dither(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
}

fn cloud_noise(p: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(cloud_noise_tex, cloud_noise_sampler, p * (1.0 / CLOUD_NOISE_TILE), 0.0);
}

// Flat, dense base with a billowing, wispy top.
fn cloud_vertical(height: f32) -> f32 {
    return smoothstep(0.0, 0.10, height) * (1.0 - smoothstep(0.32, 1.0, height));
}

fn cloud_threshold() -> f32 {
    // 0% leaves only rare wisps, 100% fills most of the deck; 50% is the balanced default.
    return mix(0.80, 0.08, view.cloud.z);
}

fn cloud_coords(local: vec3<f32>) -> vec2<f32> {
    // Slight shear with altitude makes the cloud columns lean instead of extruding straight up.
    var p = local.xz * 0.022 + vec2(local.y * 0.016, -local.y * 0.010);
    // Slow internal churn layered on top of the horizontal wind drift.
    p += vec2(view.cloud.x * 0.007, view.cloud.x * 0.002);
    return p;
}

// Cheap density for the sun shadow march: base shape only (no domain warp or erosion).
fn cloud_density_cheap(world: vec3<f32>) -> f32 {
    let drift = vec3<f32>(CLOUD_WIND.x, 0.0, CLOUD_WIND.y) * view.cloud.x;
    let local = world - drift;
    let height = (local.y - CLOUD_BASE) / (CLOUD_TOP - CLOUD_BASE);
    if height <= 0.0 || height >= 1.0 {
        return 0.0;
    }
    let n = cloud_noise(cloud_coords(local));
    let base = 0.55 * n.x + 0.28 * n.y + 0.17 * n.z;
    let billow = smoothstep(0.30, 0.72, base);
    let inside = billow * cloud_vertical(height) - cloud_threshold();
    return clamp(inside * 4.2, 0.0, 1.0);
}

fn cloud_density(world: vec3<f32>) -> f32 {
    let quality = view.cloud.w;
    let drift = vec3<f32>(CLOUD_WIND.x, 0.0, CLOUD_WIND.y) * view.cloud.x;
    let local = world - drift;
    let height = (local.y - CLOUD_BASE) / (CLOUD_TOP - CLOUD_BASE);
    if height <= 0.0 || height >= 1.0 {
        return 0.0;
    }
    let vertical = cloud_vertical(height);
    var p = cloud_coords(local);
    if quality > 0.5 {
        let warp = cloud_noise(p * 0.62 + vec2(3.1, 7.4)).xy - vec2(0.5);
        p += warp * 0.28;
    }
    let n = cloud_noise(p);
    var base = 0.65 * n.x + 0.35 * n.y;
    if quality > 0.5 {
        base = 0.55 * n.x + 0.28 * n.y + 0.17 * n.z;
    }
    let billow = smoothstep(0.30, 0.72, base);
    let inside = billow * vertical - cloud_threshold();
    if inside <= 0.0 {
        return 0.0;
    }
    var erosion = 0.0;
    if quality > 0.5 {
        let d = cloud_noise(p * 6.1 + vec2(5.4, 11.2));
        let detail = 0.65 * d.x + 0.35 * d.y;
        erosion = (1.0 - detail) * 0.22;
        if quality > 1.5 {
            let fine = cloud_noise(p * 12.7 + vec2(1.9, 7.3));
            erosion += (1.0 - (0.65 * fine.x + 0.35 * fine.y)) * 0.08;
        }
    }
    return clamp((inside - erosion) * 4.2, 0.0, 1.0);
}

fn clouds(origin: vec3<f32>, ray: vec3<f32>, jitter: f32, base_sky: vec3<f32>) -> vec3<f32> {
    if abs(ray.y) < 0.0001 {
        return base_sky;
    }
    let far = view.cloud.y;
    let a = (CLOUD_BASE - origin.y) / ray.y;
    let b = (CLOUD_TOP - origin.y) / ray.y;
    let start = max(min(a, b), 0.0);
    let end = min(max(a, b), far);
    if end <= start {
        return base_sky;
    }
    let quality = view.cloud.w;
    var steps = 14;
    var shadow_steps = 1;
    if quality > 0.5 {
        steps = 20;
        shadow_steps = 2;
    }
    if quality > 1.5 {
        steps = 30;
        shadow_steps = 3;
    }
    let step_length = (end - start) / f32(steps);
    var t = start + step_length * jitter;
    var transmittance = 1.0;
    var scattered = vec3<f32>(0.0);
    let sun = normalize(SUN);
    let silver = pow(max(dot(ray, sun), 0.0), 8.0);
    let fade_start = far * 0.62;
    for (var i = 0; i < steps; i += 1) {
        if t > end || transmittance < 0.02 {
            break;
        }
        let position = origin + ray * t;
        let density = cloud_density(position);
        if density > 0.004 {
            // Short secondary march toward the sun for self-shadowing.
            var optical = 0.0;
            // Distant clouds are small on screen, so keep their shadowing cheap.
            var shadow_count = shadow_steps;
            if t > fade_start {
                shadow_count = 1;
            }
            for (var j = 0; j < shadow_steps; j += 1) {
                if j >= shadow_count {
                    break;
                }
                let sample_position = position + sun * (3.2 * f32(j + 1));
                optical += cloud_density_cheap(sample_position);
            }
            let light = exp(-optical * 0.55);
            let ambient = 0.38 + 0.62 * exp(-density * 0.6);
            let shaded = vec3(0.45, 0.54, 0.70);
            let lit = vec3(1.0, 0.99, 0.95);
            let color = mix(shaded, lit, light * ambient)
                + vec3(1.0, 0.86, 0.64) * silver * light * 0.45;
            let distance_fade = 1.0 - smoothstep(fade_start, far, t);
            let alpha = (1.0 - exp(-density * step_length * 0.16)) * distance_fade;
            scattered += color * (alpha * transmittance);
            transmittance *= 1.0 - alpha;
        }
        t += step_length;
    }
    let coverage = 1.0 - transmittance;
    if coverage <= 0.0001 {
        return base_sky;
    }
    let horizon_fade = smoothstep(0.0, 0.12, abs(ray.y));
    let cloud_color = scattered / coverage;
    return mix(base_sky, cloud_color, coverage * horizon_fade);
}

@fragment
fn sky_fs(input: ScreenVertex) -> @location(0) vec4<f32> {
    let ray = normalize(view.forward.xyz + input.ndc.x * view.right.xyz + input.ndc.y * view.up.xyz);
    let horizon = mix(vec3(0.55, 0.75, 0.83), HORIZON, smoothstep(-0.65, 0.0, ray.y));
    var sky = mix(horizon, vec3(0.25, 0.59, 0.82), smoothstep(-0.03, 0.72, ray.y));
    let sun_distance = distance(ray, SUN);
    sky = mix(sky, vec3(1.0, 0.89, 0.64), (1.0 - smoothstep(0.04, 0.28, sun_distance)) * 0.35);
    sky = mix(sky, vec3(1.0, 0.98, 0.80), 1.0 - smoothstep(0.036, 0.045, sun_distance));

    if view.cloud.w >= 0.0 {
        // Per-pixel jitter spreads the march samples so few steps do not band.
        let jitter = dither(input.clip.xy);
        sky = clouds(view.eye.xyz, ray, jitter, sky);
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
