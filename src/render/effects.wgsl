struct EffectVertex {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) kind: f32,
}

struct EffectFragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) kind: f32,
}

@vertex
fn effect_vs(input: EffectVertex) -> EffectFragment {
    return EffectFragment(
        view.view_projection * vec4(input.position, 1.0),
        input.color,
        input.uv,
        input.kind,
    );
}

@fragment
fn effect_fs(input: EffectFragment) -> @location(0) vec4<f32> {
    var mask = 0.0;
    if input.kind < 0.5 {
        let across = 1.0 - smoothstep(0.45, 1.0, abs(input.uv.y - 0.5) * 2.0);
        let tail = 1.0 - 0.35 * smoothstep(0.75, 1.0, input.uv.x);
        mask = across * tail;
    } else {
        let radius = length(input.uv - vec2(0.5)) * 2.0;
        mask = pow(1.0 - smoothstep(0.10, 1.0, radius), 1.6);
    }
    return vec4(output_color(linear_rgb(input.color.rgb)).rgb, input.color.a * mask);
}
