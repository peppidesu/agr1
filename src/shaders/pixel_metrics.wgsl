// Shared by raytracer.wgsl and heatmap.wgsl (prepended to both at compile time, see
// src/raytracer_core.rs and src/heatmap.rs). Must match `PixelMetrics` in
// src/gpu_scene.rs field-for-field: 3 x u32 = 12 bytes, so the array stride is 12
// with no padding.
//
// Per-pixel metrics, summed over all samples and bounces of the pixel.
struct PixelMetrics {
    traversal_steps: u32, // BVH nodes popped from the stack and tested
    isect_checks: u32,    // ray-primitive intersection tests
    ray_traversals: u32,  // trace_ray calls
}

