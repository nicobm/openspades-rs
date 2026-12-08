//! Transparent animated water plane.
//!
//! The plane is a static grid at the OpenSpades water level. The vertex shader
//! displaces it with a small sine/cosine wave driven by the time uniform; the
//! fragment shader shades it blue with a moving ripple and a tight sun
//! highlight. Blending, depth test and depth-write settings live in the
//! pipeline, so the shader just returns a straight-alpha color.

struct Uniforms {
    view_proj: mat4x4<f32>,
    // x = time in seconds.
    time: vec4<f32>,
    // Straight-alpha surface color.
    color: vec4<f32>,
    // x = amplitude, y = frequency, z = speed, w = level.
    params: vec4<f32>,
    sun_direction: vec4<f32>,
    camera_position: vec4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
};

@vertex
fn vs_main(@location(0) position: vec3<f32>) -> VertexOutput {
    var world = position;
    let time = uniforms.time.x;
    let amplitude = uniforms.params.x;
    let frequency = uniforms.params.y;
    let speed = uniforms.params.z;

    let phase_x = world.x * frequency + time * speed;
    let phase_y = world.y * frequency * 0.8 + time * speed * 0.6;
    world.z = world.z + amplitude * sin(phase_x) * cos(phase_y);

    var output: VertexOutput;
    output.world_position = world;
    output.clip_position = uniforms.view_proj * vec4<f32>(world, 1.0);
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Screen-space derivatives give a per-pixel normal without a normal
    // buffer; the plane is two-sided, so flip it towards the viewer.
    let raw_normal = cross(dpdx(input.world_position), dpdy(input.world_position));
    let view_direction = normalize(uniforms.camera_position.xyz - input.world_position);
    var normal = vec3<f32>(0.0, 0.0, 1.0);
    let normal_length = length(raw_normal);
    if (normal_length > 1e-6) {
        normal = raw_normal / normal_length;
    }
    if (dot(normal, view_direction) < 0.0) {
        normal = -normal;
    }

    let sun = normalize(uniforms.sun_direction.xyz);
    let sun_view = sun + view_direction;
    var half_vector = vec3<f32>(0.0, 0.0, 1.0);
    let half_length = length(sun_view);
    if (half_length > 1e-6) {
        half_vector = sun_view / half_length;
    }
    let specular = pow(max(dot(normal, half_vector), 0.0), 48.0) * 0.35;

    // A second, finer ripple keeps the surface from looking like flat glass.
    let ripple = 0.06
        * sin(input.world_position.x * 0.45 + uniforms.time.x * 1.7)
        * cos(input.world_position.y * 0.37 - uniforms.time.x * 1.3);

    let base = uniforms.color.rgb * (0.94 + ripple);
    let color = clamp(base + vec3<f32>(specular), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(color, uniforms.color.a);
}
