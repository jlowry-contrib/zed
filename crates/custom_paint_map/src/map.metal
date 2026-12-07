// The map as one quad, for Metal: the MSL twin of map.wgsl and map.hlsl.
//
// The fragment shader turns a pixel into a map cell, reads the cell's terrain
// from an R8Uint texture the size of the map, and samples that terrain's layer
// of the tile atlas. Compiled from source when the painter creates its pipeline.

#include <metal_stdlib>
using namespace metal;

struct View {
    float2 origin;          // map cell coordinates at the element's top-left pixel
    float2 bounds_origin;   // the element's top-left corner, in physical pixels
    float tiles_per_pixel;
    float atlas_lod;
    uint2 map_size;
};

// Gamma-encoded, like every color GPUI writes: the target is not an sRGB format.
constant float4 BACKGROUND = float4(0.043, 0.051, 0.063, 1.0);

// A quad covering clip space. The scissor rectangle keeps it inside the element,
// and z is irrelevant: the renderer pins the viewport's depth range to this
// primitive's place in the drawing order.
vertex float4 map_vertex(uint index [[vertex_id]]) {
    float x = float(index & 1) * 2.0 - 1.0;
    float y = float(index >> 1) * 2.0 - 1.0;
    return float4(x, y, 0.0, 1.0);
}

fragment float4 map_fragment(
    float4 frag [[position]],
    constant View &view [[buffer(0)]],
    texture2d<uint, access::read> cells [[texture(0)]],
    texture2d_array<float> atlas [[texture(1)]],
    sampler atlas_sampler [[sampler(0)]]
) {
    float2 map_pos = view.origin + (frag.xy - view.bounds_origin) * view.tiles_per_pixel;
    float2 cell = floor(map_pos);
    if (cell.x < 0.0 || cell.y < 0.0 || cell.x >= float(view.map_size.x) || cell.y >= float(view.map_size.y)) {
        return BACKGROUND;
    }
    uint terrain = cells.read(uint2(cell)).r;
    float2 uv = map_pos - cell;
    return atlas.sample(atlas_sampler, uv, terrain, level(view.atlas_lod));
}
