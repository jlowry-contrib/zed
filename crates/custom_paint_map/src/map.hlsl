// The map as one quad, for Direct3D 11: the HLSL twin of map.wgsl.
//
// The fragment shader turns a pixel into a map cell, reads the cell's terrain
// from an R8_UINT texture the size of the map, and samples that terrain's layer
// of the tile atlas. Compiled at build time with fxc (see build.rs).

cbuffer View : register(b0) {
    float2 origin;          // map cell coordinates at the element's top-left pixel
    float2 bounds_origin;   // the element's top-left corner, in physical pixels
    float tiles_per_pixel;
    float atlas_lod;
    uint2 map_size;
};

Texture2D<uint> cells : register(t0);
Texture2DArray<float4> atlas : register(t1);
SamplerState atlas_sampler : register(s0);

// Gamma-encoded, like every color GPUI writes: the target is not an sRGB format.
static const float4 BACKGROUND = float4(0.043, 0.051, 0.063, 1.0);

// A quad covering clip space. The scissor rectangle keeps it inside the element,
// and z is irrelevant: the renderer pins the viewport's depth range to this
// primitive's place in the drawing order.
float4 map_vertex(uint index : SV_VertexID) : SV_Position {
    float x = float(index & 1) * 2.0 - 1.0;
    float y = float(index >> 1) * 2.0 - 1.0;
    return float4(x, y, 0.0, 1.0);
}

float4 map_fragment(float4 frag : SV_Position) : SV_Target {
    float2 map_pos = origin + (frag.xy - bounds_origin) * tiles_per_pixel;
    float2 cell = floor(map_pos);
    if (cell.x < 0.0 || cell.y < 0.0 || cell.x >= float(map_size.x) || cell.y >= float(map_size.y)) {
        return BACKGROUND;
    }
    uint terrain = cells.Load(int3(int2(cell), 0));
    float2 uv = map_pos - cell;
    return atlas.SampleLevel(atlas_sampler, float3(uv, float(terrain)), atlas_lod);
}
