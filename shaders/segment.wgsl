// The line renderer's instance, added to the compute shaders that write it.

// A `Segment` of src/gpu/lines.rs: 40 bytes, so scalars only.
struct Segment {
    ax: f32,
    ay: f32,
    az: f32,
    material: u32,
    bx: f32,
    by: f32,
    bz: f32,
    flags: u32,
    intensity: f32,
    width: f32,
};

