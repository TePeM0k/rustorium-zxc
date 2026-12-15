@group(0) @binding(0) var masks: texture_2d<f32>;
@group(0) @binding(1) var mask_sampler: sampler;

struct Quad {
    @location(0) clip: vec4<f32>,
    @location(1) top: vec4<f32>,
    @location(2) bottom: vec4<f32>,
    @location(3) uv: vec4<f32>,
    @location(4) shape: vec4<f32>,
}

struct HudFragment {
    @builtin(position) position: vec4<f32>,
    @location(0) point: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) @interpolate(flat) shape: vec4<f32>,
}

@vertex
fn hud_vs(@builtin(vertex_index) index: u32, quad: Quad) -> HudFragment {
    let corners = array(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
                        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0));
    let point = corners[index];
    let position = vec4(quad.clip.xy + point * quad.clip.zw, 0.0, 1.0);
    let uv = quad.uv.xy + point * quad.uv.zw;
    return HudFragment(position, point * quad.shape.xy, uv, mix(quad.top, quad.bottom, point.y), quad.shape);
}

@fragment
fn hud_fs(input: HudFragment) -> @location(0) vec4<f32> {
    let mask = textureSample(masks, mask_sampler, input.uv).r;
    let edges = min(input.point, input.shape.xy - input.point);
    let corner_distance = edges.x + edges.y - input.shape.z;
    let antialias = max(fwidth(corner_distance), 0.0001);
    let bevel = select(1.0, clamp(corner_distance / antialias + 0.5, 0.0, 1.0), input.shape.z > 0.0);
    let pixel = floor(input.position.xy);
    let grain = fract(52.9829189 * fract(dot(pixel, vec2(0.06711056, 0.00583715)))) - 0.5;
    let alpha = input.color.a * mask * bevel;
    return vec4(input.color.rgb * (1.0 + grain * input.shape.w) * alpha, alpha);
}
