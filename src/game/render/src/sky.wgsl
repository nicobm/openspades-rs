//! Procedural full-screen sky.
//!
//! One triangle covers the viewport (the classic oversized full-screen
//! triangle, generated from the vertex index with no vertex buffer). The
//! fragment shader reconstructs the view ray from the camera basis, mixes a
//! horizon color into a zenith color and adds a soft glow around the sun
//! direction. All parameters come from the uniform buffer, so the colors and
//! the sun can be changed without touching the shader.
//!
//! The pass clears the color target, so the world passes can load it.

struct Uniforms {
    right: vec4<f32>,
    up: vec4<f32>,
    forward: vec4<f32>,
    sun_direction: vec4<f32>,
    horizon_color: vec4<f32>,
    zenith_color: vec4<f32>,
    sun_color: vec4<f32>,
    // x = tan(fov / 2), y = aspect, z = glow scale, w = glow sharpness.
    params: vec4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VertexOutput {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var output: VertexOutput;
    let corner = corners[vertex_index];
    output.clip_position = vec4<f32>(corner, 0.0, 1.0);
    output.ndc = corner;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    let tan_half_fov = uniforms.params.x;
    let aspect = uniforms.params.y;
    let ray = normalize(
        uniforms.forward.xyz
            + uniforms.right.xyz * (input.ndc.x * aspect * tan_half_fov)
            + uniforms.up.xyz * (input.ndc.y * tan_half_fov),
    );

    // Below the horizon the gradient is clamped to the horizon color.
    let t = pow(clamp(ray.z, 0.0, 1.0), 0.65);
    var color = mix(uniforms.horizon_color.rgb, uniforms.zenith_color.rgb, t);

    let sun = normalize(uniforms.sun_direction.xyz);
    let facing = max(dot(ray, sun), 0.0);
    let glow = pow(facing, max(uniforms.params.w, 1.0)) * uniforms.params.z;
    color = color + uniforms.sun_color.rgb * glow;

    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
