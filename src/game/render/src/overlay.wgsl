// Full-screen textured overlay for the 2D HUD.
//
// A single oversized triangle covers the viewport; texture coordinates are
// derived from the clip-space position. `v` is flipped because clip space has
// +Y up while bitmap rows start at the top of the screen.

@group(0) @binding(0) var ui_texture: texture_2d<f32>;
@group(0) @binding(1) var ui_sampler: sampler;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );

    let position = positions[index];
    var output: VertexOutput;
    output.clip_position = vec4<f32>(position, 0.0, 1.0);
    output.uv = vec2<f32>(
        (position.x + 1.0) * 0.5,
        1.0 - (position.y + 1.0) * 0.5,
    );
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return textureSample(ui_texture, ui_sampler, input.uv);
}
