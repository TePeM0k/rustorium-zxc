struct WeaponVertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
}

struct WeaponFragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
}

@group(1) @binding(1) var weapon_diffuse: texture_2d<f32>;
@group(1) @binding(2) var weapon_normal: texture_2d<f32>;
@group(1) @binding(3) var weapon_sampler: sampler;

@vertex
fn weapon_vs(input: WeaponVertex) -> WeaponFragment {
    let position = view.weapon_transform * vec4(input.position, 1.0);
    let normal = normalize((view.weapon_transform * vec4(input.normal, 0.0)).xyz);
    return WeaponFragment(view.view_projection * position, position.xyz, normal, input.uv);
}

@fragment
fn weapon_fs(input: WeaponFragment) -> @location(0) vec4<f32> {
    let albedo = textureSample(weapon_diffuse, weapon_sampler, input.uv).rgb;
    let geometric = normalize(input.normal);

    // The GLB has no tangents in our merged vertex format, so rebuild a tangent
    // frame from screen-space derivatives. This keeps the stamped details crisp.
    let dp1 = dpdx(input.position);
    let dp2 = dpdy(input.position);
    let duv1 = dpdx(input.uv);
    let duv2 = dpdy(input.uv);
    let dp2_perp = cross(dp2, geometric);
    let dp1_perp = cross(geometric, dp1);
    var tangent = dp1_perp * duv2.x + dp2_perp * duv1.x;
    var bitangent = dp1_perp * duv2.y + dp2_perp * duv1.y;
    let scale = inverseSqrt(max(dot(tangent, tangent), dot(bitangent, bitangent)));
    tangent *= scale;
    bitangent *= scale;

    let sampled = textureSample(weapon_normal, weapon_sampler, input.uv).xyz * 2.0 - vec3(1.0);
    let detail = vec3(sampled.xy * 0.85, sampled.z);
    let normal = normalize(mat3x3<f32>(tangent, bitangent, geometric) * detail);

    let sun = max(dot(normal, SUN), 0.0);
    let hemi = mix(vec3(0.46, 0.52, 0.60), vec3(0.91, 0.97, 1.02), normal.y * 0.5 + 0.5);
    let view_dir = normalize(view.eye.xyz - input.position);
    let half_vector = normalize(SUN + view_dir);
    let specular = pow(max(dot(normal, half_vector), 0.0), 42.0) * 0.18 * sun;
    let rim = pow(1.0 - max(dot(normal, view_dir), 0.0), 3.0) * 0.06;
    let lit = albedo * (hemi + vec3(0.68, 0.60, 0.40) * sun) + specular + rim;

    return output_color(lit);
}
