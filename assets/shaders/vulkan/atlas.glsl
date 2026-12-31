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

vec4 atlasSample(sampler2D image, AtlasUV uv, float tapLimit) {
    float tileSize = float(textureSize(image, 0).x) / 16.0;
    float span = max(length(uv.dx), length(uv.dy));
    float footprint = span * tileSize;
    if (tapLimit < 1.0 || footprint <= 1.0 || textureQueryLevels(image) == 1)
        return atlasPoint(image, uv);

    // Estimate the transverse width from the pixel parallelogram area.
    // The footprint (including the tap count) is independent of position
    // inside the repeat. Only the coordinates of individual taps wrap.
    vec2 axis = dot(uv.dx, uv.dx) > dot(uv.dy, uv.dy) ? uv.dx : uv.dy;
    float area = abs(uv.dx.x * uv.dy.y - uv.dx.y * uv.dy.x);
    float width = max(1.0, max(area * tileSize / span, footprint / tapLimit));
    float lod = min(log2(width), float(textureQueryLevels(image) - 1));
    int taps = width >= tileSize ? 1 : int(min(tapLimit, ceil(footprint / width)));
    // Half a texel of the coarser trilinear level protects both levels.
    float inset = 0.5 * exp2(ceil(lod)) / tileSize;
    vec4 sum = vec4(0.0);
    for (int i = 0; i < taps; ++i) {
        float offset = (float(i) + 0.5) / float(taps) - 0.5;
        vec2 local = clamp(fract(uv.local + axis * offset), inset, 1.0 - inset);
        sum += textureLod(image, (uv.tile + local) / 16.0, lod);
    }
    return sum / float(taps);
}
