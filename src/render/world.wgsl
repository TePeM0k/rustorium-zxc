
struct WorldVertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) light: f32,
    @location(4) material: u32,
}

struct WorldFragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) position: vec3<f32>,
    @location(1) @interpolate(flat) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) light: f32,
    @location(4) @interpolate(flat) material: u32,
}

@vertex
fn world_vs(input: WorldVertex) -> WorldFragment {
    return WorldFragment(
        view.view_projection * vec4(input.position, 1.0),
        input.position, input.normal, input.uv, input.light, input.material,
    );
}

@vertex
fn held_vs(input: WorldVertex) -> WorldFragment {
    let position = view.held_transform * vec4(input.position, 1.0);
    let normal = normalize((view.held_transform * vec4(input.normal, 0.0)).xyz);
    return WorldFragment(
        view.view_projection * position,
        position.xyz, normal, input.uv, input.light, input.material,
    );
}

struct RemoteTransform {
    transform: mat4x4<f32>,
}

@group(1) @binding(0) var<uniform> remote_transform: RemoteTransform;

@vertex
fn held_remote_vs(input: WorldVertex) -> WorldFragment {
    let position = remote_transform.transform * vec4(input.position, 1.0);
    let normal = normalize((remote_transform.transform * vec4(input.normal, 0.0)).xyz);
    return WorldFragment(
        view.view_projection * position,
        position.xyz, normal, input.uv, input.light, input.material,
    );
}

fn block_color(material: u32, pixel: vec2<i32>, cell: vec3<i32>) -> vec3<f32> {
    let speckle = grain(cell * 11 + vec3(pixel, 21));
    let cluster = grain(cell * 7 + vec3(pixel / 4, 33));
    let tone = cluster * 0.72 + speckle * 0.28;
    let grass = mix(vec3(0.31, 0.55, 0.22), vec3(0.53, 0.70, 0.28), tone);
    let dirt = mix(vec3(0.43, 0.28, 0.19), vec3(0.64, 0.44, 0.28), tone);

    switch material {
        case 0u: { // Grass top
            return select(grass, mix(grass, vec3(0.69, 0.76, 0.37), 0.42), speckle > 0.96);
        }
        case 1u: { // Turf edge
            let hem = 11 + i32(grain(cell * 3 + vec3(pixel.x, 0, 18)) * 4.0);
            return select(dirt, grass, pixel.y >= hem);
        }
        case 2u: { // Dirt
            return select(dirt, dirt * 0.79, speckle < 0.09);
        }
        case 3u: { // Stone
            let band = grain(vec3(cell.x, cell.y * 4 + pixel.y / 4, cell.z));
            return mix(vec3(0.35, 0.40, 0.44), vec3(0.57, 0.62, 0.63), tone * 0.52 + band * 0.48);
        }
        case 4u: { // Bark
            let stripe = grain(vec3(pixel.x / 2, 53, cell.x + cell.z * 13));
            return mix(vec3(0.29, 0.20, 0.16), vec3(0.53, 0.35, 0.22), stripe * 0.82 + speckle * 0.18);
        }
        case 5u: { // Wood end grain
            let edge = abs(pixel - vec2(7));
            let ring = (max(edge.x, edge.y) / 2) % 2;
            return mix(vec3(0.53, 0.34, 0.20), vec3(0.70, 0.51, 0.31), f32(ring) * 0.7 + tone * 0.3);
        }
        case 6u: { // Leaves
            return mix(vec3(0.19, 0.45, 0.25), vec3(0.51, 0.69, 0.30), tone);
        }
        case 8u: { // Iron tool
            return mix(vec3(0.58, 0.61, 0.64), vec3(0.88, 0.91, 0.93), tone);
        }
        default: { // Gravel
            return mix(vec3(0.53, 0.49, 0.42), vec3(0.75, 0.69, 0.56), speckle * 0.73 + cluster * 0.27);
        }
    }
}

fn shade_block(input: WorldFragment, cell: vec3<i32>) -> vec3<f32> {
    let pixel = vec2<i32>(clamp(floor(input.uv * 16.0), vec2(0.0), vec2(15.0)));
    let albedo = linear_rgb(block_color(input.material, pixel, cell));
    let direct = max(dot(input.normal, SUN), 0.0);
    let hemispheric = mix(vec3(0.46, 0.52, 0.60), vec3(0.91, 0.97, 1.02), input.normal.y * 0.5 + 0.5);
    let lit = albedo * (hemispheric + vec3(0.68, 0.60, 0.40) * direct) * input.light;
    let range = distance(input.position, view.eye.xyz);
    let fog = 1.0 - exp(-range * range * 0.00027);
    return mix(lit, linear_rgb(HORIZON), fog);
}

@fragment
fn world_fs(input: WorldFragment) -> @location(0) vec4<f32> {
    let cell = vec3<i32>(floor(input.position - input.normal * 0.003));
    let edge_in_pixels = min(input.uv, vec2(1.0) - input.uv) / max(fwidth(input.uv), vec2(0.0001));
    let edge = min(edge_in_pixels.x, edge_in_pixels.y);
    var shaded = shade_block(input, cell);
    if view.highlight.w > 0.5 && all(cell == vec3<i32>(view.highlight.xyz)) {
        let dark = 1.0 - smoothstep(0.6, 1.35, edge);
        let rim = linear_rgb(mix(vec3(1.0, 0.87, 0.60), vec3(0.16, 0.11, 0.075), dark));
        shaded = mix(shaded, rim, 1.0 - smoothstep(1.9, 2.75, edge));
    }
    return output_color(shaded);
}

@fragment
fn held_fs(input: WorldFragment) -> @location(0) vec4<f32> {
    return output_color(shade_block(input, vec3<i32>(0)));
}
