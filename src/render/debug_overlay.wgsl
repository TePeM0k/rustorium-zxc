@group(0) @binding(0) var text_mask: texture_2d<f32>;

struct PanelVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn panel_vs(@builtin(vertex_index) vertex: u32) -> PanelVertex {
    let uv = array(vec2(0.0, 0.0), vec2(2.0, 0.0), vec2(0.0, 2.0))[vertex];
    let clip = uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    return PanelVertex(vec4(clip, 0.0, 1.0), uv);
}

@fragment
fn panel_fs(input: PanelVertex) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(input.uv * vec2<f32>(textureDimensions(text_mask)));
    let coverage = textureLoad(text_mask, texel, 0).r;
    let background = vec4(0.015, 0.024, 0.024, 0.88);
    let text = vec4(0.93, 0.97, 0.90, 1.0);
    return mix(vec4(background.rgb * background.a, background.a), text, coverage);
}
