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

// zc_meshing::LEAF_TILE tags world foliage above the 8-bit atlas index.
bool leafTile(int id) {
    return (id & 0xff00) == 0x100;
}

AtlasUV cutoutUV(int id, vec2 coord) {
    return atlasUV(leafTile(id) ? id & 255 : id, coord);
}

vec4 atlasPoint(sampler2D image, AtlasUV uv) {
    ivec2 size = textureSize(image, 0);
    // Preserve normalized addressing even for public uploads that don't
    // divide evenly into 16 columns. Round only the final texel address.
    vec2 tileSize = vec2(size) / 16.0;
    vec2 last = ceil((uv.tile + 1.0) * tileSize) - 1.0;
    ivec2 p = ivec2(min((uv.tile + uv.local) * tileSize, last));
    return texelFetch(image, clamp(p, ivec2(0), size - 1), 0);
}

// Cutout coverage is binary and independent of the color tap budget. Use
// the same nearest mip texels for camera depth, color and shadow casters.
// Stop at 8x8: the final few mips would seal the holes in a dense leaf tile.
vec4 atlasCutout(sampler2D image, AtlasUV uv, int id) {
    int last = textureQueryLevels(image) - 1;
    float span = max(length(uv.dx), length(uv.dy));
    float footprint = span * float(textureSize(image, 0).x / 16);
    // Sparse custom cutouts must not disappear at a fixed mip threshold.
    if (!leafTile(id) || last <= 3 || footprint <= 1.0 ||
        texelFetch(image, ivec2(uv.tile), last).a < 0.55) {
        vec4 point = atlasPoint(image, uv);
        if (point.a < 0.1) discard;
        return point;
    }
    float lod = min(log2(footprint), float(last - 3));
    int lower = min(int(lod), last - 4);
    int size = (textureSize(image, 0).x / 16) >> lower;
    ivec2 p = ivec2(uv.tile) * size + min(ivec2(uv.local * float(size)), ivec2(size - 1));
    vec4 mask = mix(texelFetch(image, p, lower), texelFetch(image, p / 2, lower + 1), lod - float(lower));
    if (mask.a < mix(0.1, 0.55, min(lod, 1.0))) discard;
    return vec4(mask.rgb / mask.a, 1.0);
}

// Repeat the bilinear footprint, not just its center. Interior samples can
// use the hardware filter. At a seam wrap indices within this power-of-two
// tile; the last and first texels are neighbours at every level.
vec4 atlasLevel(sampler2D image, vec2 tile, vec2 local, int level, int size) {
    vec2 p = local * float(size) - 0.5;
    if (all(greaterThanEqual(p, vec2(0.0))) && all(lessThanEqual(p, vec2(size - 1))))
        return textureLod(image, (tile + local) / 16.0, float(level));
    ivec2 origin = ivec2(tile) * size;
    ivec2 lo = ivec2(floor(p)) & (size - 1);
    ivec2 hi = (lo + 1) & (size - 1);
    vec2 t = fract(p);
    vec4 a = mix(texelFetch(image, origin + lo, level),
                 texelFetch(image, origin + ivec2(hi.x, lo.y), level), t.x);
    vec4 b = mix(texelFetch(image, origin + ivec2(lo.x, hi.y), level),
                 texelFetch(image, origin + hi, level), t.x);
    return mix(a, b, t.y);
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
    // Divide the footprint into unit-width segments and a fractional
    // remainder. A new end tap starts at zero weight; existing taps don't
    // jump to new positions as the count crosses an integer.
    float count = clamp(footprint / width, 1.0, tapLimit);
    int taps = int(ceil(count));
    int lower = int(lod);
    int size = int(tileSize) >> lower;
    if (size == 1)
        return texelFetch(image, ivec2(uv.tile), lower);
    vec4 sum = vec4(0.0);
    for (int i = 0; i < taps; ++i) {
        float weight = min(1.0, count - float(i));
        float offset = (float(i) + 0.5 * weight) / count - 0.5;
        vec2 local = fract(uv.local + axis * offset);
        vec4 tap = atlasLevel(image, uv.tile, local, lower, size);
        if (fract(lod) > 0.0)
            tap = mix(tap, atlasLevel(image, uv.tile, local, lower + 1, size / 2), fract(lod));
        sum += tap * weight;
    }
    vec4 filtered = sum / count;
    if (footprint < 1.5)
        filtered = mix(atlasPoint(image, uv), filtered, smoothstep(1.0, 1.5, footprint));
    return filtered;
}

// Only the diffuse atlas is premultiplied, never the material maps.
vec3 atlasColor(sampler2D image, AtlasUV uv, float tapLimit) {
    vec4 texel = atlasSample(image, uv, tapLimit);
    return texel.a > 0.0 ? texel.rgb / texel.a : vec3(0.0);
}
