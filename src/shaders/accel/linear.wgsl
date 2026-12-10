// No acceleration structure: every ray tests every primitive. A baseline to compare
// against, and the smallest example of the `accel_trace` interface (see common.wgsl).
// Binding 4 is unused. Slow: keep the sample count low on big scenes.

fn accel_trace(origin: vec3<f32>, dir: vec3<f32>) -> HitInfo {
    var closest_hit = no_hit();
    let primitive_count = scene.resolution.z;
    for (var i: u32 = 0u; i < primitive_count; i = i + 1u) {
        let hit = intersect_primitive(origin, dir, primitives[i]);
        if (hit.hit && hit.dist < closest_hit.dist) {
            closest_hit = hit;
        }
    }
    return closest_hit;
}
