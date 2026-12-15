// Reading a texture that covers the lake's rectangle (the SDF, the ice height),
// added to the shaders that do. `map` is that rectangle: xy the corner, zw the
// size in metres (world X, Z).

// Bilinear sample at a world XZ, clamped to the edges. By hand, because 32-bit
// float textures can't be filtered.
fn lake_sample(tex: texture_2d<f32>, map: vec4<f32>, xz: vec2<f32>) -> f32 {
    let dims = vec2<i32>(textureDimensions(tex));
    let uv = (xz - map.xy) / map.zw;
    let p = clamp(uv * vec2<f32>(dims) - 0.5, vec2<f32>(0.0), vec2<f32>(dims - 1));
    let i = vec2<i32>(p);
    let j = min(i + 1, dims - 1);
    let f = p - vec2<f32>(i);
    let near = mix(textureLoad(tex, i, 0).r, textureLoad(tex, vec2<i32>(j.x, i.y), 0).r, f.x);
    let far = mix(textureLoad(tex, vec2<i32>(i.x, j.y), 0).r, textureLoad(tex, j, 0).r, f.x);
    return mix(near, far, f.y);
}
