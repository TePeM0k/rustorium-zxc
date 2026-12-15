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
@group(1) @binding(4) var weapon_specular: texture_2d<f32>;

@vertex
fn weapon_vs(input: WeaponVertex) -> WeaponFragment {
    let position = view.weapon_transform * vec4(input.position, 1.0);
    let normal = normalize((view.weapon_transform * vec4(input.normal, 0.0)).xyz);
    return WeaponFragment(view.view_projection * position, position.xyz, normal, input.uv);
}

@vertex
fn weapon_drop_vs(input: WeaponVertex) -> WeaponFragment {
    // Dropped rifles are already baked into world space on the CPU.
    let position = vec4<f32>(input.position, 1.0);
    return WeaponFragment(
        view.view_projection * position,
        position.xyz,
        normalize(input.normal),
        input.uv,
    );
}

@group(2) @binding(0) var<uniform> remote_weapon_transform: RemoteTransform;

@vertex
fn weapon_remote_vs(input: WeaponVertex) -> WeaponFragment {
    let position = remote_weapon_transform.transform * vec4(input.position, 1.0);
    let normal = normalize((remote_weapon_transform.transform * vec4(input.normal, 0.0)).xyz);
    return WeaponFragment(view.view_projection * position, position.xyz, normal, input.uv);
}

@fragment
fn weapon_fs(input: WeaponFragment) -> @location(0) vec4<f32> {
    let raw = textureSample(weapon_diffuse, weapon_sampler, input.uv).rgb;
    // The source photo texture is much punchier than the voxel palette; lift
    // its shadows slightly so the weapon reads the same way as the world.
    let albedo = pow(raw, vec3(0.9)) * 0.95 + vec3(0.02);
    let geometric = normalize(input.normal);

    // The OBJ has no tangents in our merged vertex format, so rebuild a tangent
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
    let detail = vec3(sampled.xy * 0.35, mix(1.0, sampled.z, 0.7));
    let normal = normalize(mat3x3<f32>(tangent, bitangent, geometric) * detail);

    let sun = max(dot(normal, SUN), 0.0);
    let hemi = mix(vec3(0.46, 0.52, 0.60), vec3(0.91, 0.97, 1.02), normal.y * 0.5 + 0.5);
    let view_dir = normalize(view.eye.xyz - input.position);
    let half_vector = normalize(SUN + view_dir);
    let spec_map = textureSample(weapon_specular, weapon_sampler, input.uv).rgb;
    let gloss = mix(0.35, 0.75, clamp(dot(spec_map, vec3(0.2126, 0.7152, 0.0722)), 0.0, 1.0));
    let shininess = mix(24.0, 64.0, gloss);
    let specular = pow(max(dot(normal, half_vector), 0.0), shininess) * mix(0.06, 0.16, gloss) * sun;
    let rim = pow(1.0 - max(dot(normal, view_dir), 0.0), 3.0) * 0.03;
    let lit = albedo * (hemi + vec3(0.68, 0.60, 0.40) * sun) + specular + rim;

    return output_color(lit);
}
