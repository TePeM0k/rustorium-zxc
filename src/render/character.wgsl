struct CharacterPose {
    // Matches Joint::COUNT and the joint order in character.rs.
    joints: array<mat4x4<f32>, 13>,
}

@group(1) @binding(0) var<uniform> character: CharacterPose;

struct CharacterVertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) joint: u32,
}

struct CharacterFragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) position: vec3<f32>,
    @location(1) @interpolate(flat) normal: vec3<f32>,
    @location(2) local_position: vec3<f32>,
    @location(3) @interpolate(flat) color: vec3<f32>,
}

@vertex
fn character_vs(input: CharacterVertex) -> CharacterFragment {
    let joint = character.joints[input.joint];
    let position = joint * vec4(input.position, 1.0);
    let normal = (joint * vec4(input.normal, 0.0)).xyz;
    return CharacterFragment(view.view_projection * position, position.xyz, normal, input.position, input.color);
}

@vertex
fn character_shadow_vs(input: CharacterVertex) -> @builtin(position) vec4<f32> {
    let joint = character.joints[input.joint];
    return view.sun_view_projection * (joint * vec4(input.position, 1.0));
}

@fragment
fn character_fs(input: CharacterFragment) -> @location(0) vec4<f32> {
    // Quantize in joint space so the pixel detail stays attached to the mesh during animation.
    let pixel = vec3<i32>(floor(input.local_position * 62.0));
    let weave_cell = vec3<i32>(floor(input.local_position * 23.0));
    let grain_tone = 0.91 + 0.09 * grain(weave_cell) + 0.065 * grain(pixel + vec3(17, 5, 11));
    let normal = normalize(input.normal);
    let sun = max(dot(normal, SUN), 0.0);
    let sky = mix(vec3(0.58, 0.59, 0.63), vec3(0.93, 0.99, 1.06), normal.y * 0.5 + 0.5);
    let edge = 1.0 - max(dot(normal, normalize(view.eye.xyz - input.position)), 0.0);
    let light = sky + vec3(0.49, 0.41, 0.32) * sun + vec3(0.12, 0.16, 0.20) * edge * edge;
    let color = output_color(linear_rgb(input.color * grain_tone) * light);
    // panels fade the character preview in through the unused effects channel
    return vec4(color.rgb, color.a * view.effects.z);
}
