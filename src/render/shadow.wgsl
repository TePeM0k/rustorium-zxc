struct ShadowVertex {
    @location(0) position: vec3<f32>,
}

@vertex
fn shadow_vs(input: ShadowVertex) -> @builtin(position) vec4<f32> {
    return view.sun_view_projection * vec4<f32>(input.position, 1.0);
}
