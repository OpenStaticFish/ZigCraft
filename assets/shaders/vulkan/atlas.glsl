// Derivatives must be taken before wrapping greedy-mesh coordinates and
// before divergent material branches. All maps share the same 16x16 grid.
struct AtlasUV {
    vec2 tile;
    vec2 local;
    vec2 dx;
    vec2 dy;
};

AtlasUV atlasUV(int id, vec2 coord) {
    return AtlasUV(vec2(id % 16, id / 16), fract(coord), dFdx(coord), dFdy(coord));
}

vec4 atlasPoint(sampler2D image, AtlasUV uv) {
    ivec2 size = textureSize(image, 0);
    ivec2 tileSize = max(size / 16, ivec2(1));
    ivec2 local = min(ivec2(uv.local * tileSize), tileSize - 1);
    return texelFetch(image, clamp(ivec2(uv.tile) * tileSize + local, ivec2(0), size - 1), 0);
}

vec4 atlasSample(sampler2D image, AtlasUV uv, bool mipmaps) {
    float tileSize = float(textureSize(image, 0).x) / 16.0;
    float span = max(length(uv.dx), length(uv.dy));
    float footprint = span * tileSize;
    if (!mipmaps || footprint <= 1.0 || textureQueryLevels(image) == 1)
        return atlasPoint(image, uv);

    // Leave room for both the anisotropic taps and the bilinear footprint
    // of the coarser trilinear level. Hardware clamps only at image edges.
    vec2 edge = min(uv.local, 1.0 - uv.local);
    if (min(edge.x, edge.y) > 2.0 * span)
        return textureGrad(image, (uv.tile + uv.local) / 16.0, uv.dx / 16.0, uv.dy / 16.0);

    // At borders use an explicit isotropic footprint, down to one texel
    // per tile. The coarser level's half texel also protects the finer one.
    float lod = min(log2(footprint), float(textureQueryLevels(image) - 1));
    float inset = 0.5 * exp2(ceil(lod)) / tileSize;
    vec2 local = clamp(uv.local, inset, 1.0 - inset);
    return textureLod(image, (uv.tile + local) / 16.0, lod);
}
