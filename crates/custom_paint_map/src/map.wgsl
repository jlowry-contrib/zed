struct View {
    origin: vec2<f32>,
    bounds_origin: vec2<f32>,
    tiles_per_pixel: f32,
    atlas_lod: f32,
    map_size: vec2<u32>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> cells: array<u32>;
@group(0) @binding(2) var atlas: texture_2d_array<f32>;
@group(0) @binding(3) var atlas_sampler: sampler;

// Gamma-encoded, like every color GPUI writes: the target is not an sRGB format.
const BACKGROUND = vec4<f32>(0.043, 0.051, 0.063, 1.0);

// A quad covering clip space. The scissor rectangle keeps it inside the element,
// and z is irrelevant: the renderer pins the viewport's depth range to this
// primitive's place in the drawing order.
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32(index & 1u) * 2.0 - 1.0;
    let y = f32(index >> 1u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let map_pos = view.origin + (frag.xy - view.bounds_origin) * view.tiles_per_pixel;
    let cell = floor(map_pos);
    if cell.x < 0.0 || cell.y < 0.0
        || cell.x >= f32(view.map_size.x) || cell.y >= f32(view.map_size.y) {
        return BACKGROUND;
    }
    let index = u32(cell.y) * view.map_size.x + u32(cell.x);
    let terrain = (cells[index >> 2u] >> ((index & 3u) * 8u)) & 0xFFu;
    let uv = map_pos - cell;
    return textureSampleLevel(atlas, atlas_sampler, uv, terrain, view.atlas_lod);
}
