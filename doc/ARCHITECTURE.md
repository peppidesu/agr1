# Rust Raytracer Architecture

## Overview

This project is a GPU path tracer with an offline and a live (interactive) front end. Both share the scene setup and GPU code in `raytracer_core.rs`.

## Project Structure

```
src/
├── lib.rs              # Library exports
├── bin/
│   ├── gpu_raytracer.rs      # GPU raytracer (offline)
│   └── live_raytracer.rs     # GPU raytracer (interactive)
├── accel/              # Acceleration structures (switchable at runtime)
│   ├── mod.rs                # AccelKind registry + how to add a structure
│   ├── bvh.rs                # Binary BVH, binned SAH build
│   └── linear.rs             # No structure (linear scan baseline)
├── shaders/
│   ├── raytracer.wgsl        # GPU raytracing compute shader
│   ├── raytracer_normals.wgsl # GPU normals visualization
│   ├── accel/                # One traversal (`accel_trace`) per structure
│   │   ├── common.wgsl       # Interface contract + shared helpers
│   │   ├── bvh.wgsl
│   │   └── linear.wgsl
│   └── display.wgsl          # Display shader
├── Core Modules
├── camera.rs           # Camera setup
├── material.rs         # Material properties
├── mesh.rs             # Triangle mesh loading
├── sphere.rs           # Sphere primitive
├── vec3.rs             # 3D vector math
│
├── gpu_scene.rs        # GPU scene setup utilities
├── raytracer_core.rs   # GPU setup shared by both renderers
└── heatmap.rs          # Per-pixel metrics heatmap
```

## Architecture Patterns

### GPU Raytracer (src/shaders/raytracer.wgsl)

**Design Pattern**: Data-oriented compute shader

**Key Features**:
- All scene data passed as GPU buffers
- Lighting implemented directly in WGSL shader
- Parallel execution across pixels
- Fixed lighting model (directional + ambient)

**Architecture**:
```
Rust Host Code (gpu_raytracer.rs, live_raytracer.rs)
    ↓ (uploads scene data)
GPU Buffers
    ├── SceneUniform (camera, lights, config)
    ├── Primitive Buffer (triangles of every mesh + spheres, in the order the structure wants)
    ├── Acceleration Buffer (binding 4: raw node data of the current structure)
    └── Material Buffer (one entry per mesh / sphere)
    ↓ (compute shader)
WGSL Shader (raytracer.wgsl)
    ├── Ray generation
    ├── Intersection tests
    ├── Lighting calculation
    └── Path tracing
    ↓ (outputs)
Output Buffer → Display
```

**Tradeoffs**:
- ✅ Much faster (GPU parallelism)
- ✅ Real-time capable (interactive mode)
- ❌ Lighting logic duplicated in WGSL
- ❌ Harder to extend (requires shader changes)

### Shared Module: gpu_scene.rs

Provides utilities for converting Rust scene data to GPU-compatible formats:

```rust
pub struct SceneUniform { /* GPU-compatible scene data */ }
pub struct GpuPrimitive { /* a triangle or a sphere */ }
pub struct GpuMaterial { /* color + roughness/metallic/type */ }

pub fn build_geometry(meshes: &[Mesh], spheres: &[Sphere]) -> GpuGeometry
pub fn camera_frame(camera: &Camera) -> (Vec3, Vec3, Vec3)
```

**Purpose**:
- Converts Rust structs to GPU buffer data
- Handles float precision (f64 → f32)
- Shared by both GPU implementations

## Acceleration Structures

Each structure is a Rust builder plus a WGSL traversal, registered in `AccelKind`
(`src/accel/mod.rs`). The renderer compiles one shader variant per structure by
concatenating `pixel_metrics.wgsl + accel/common.wgsl + accel/<kind>.wgsl + raytracer.wgsl`,
so each structure owns its node layout at binding 4 and its `accel_trace` function.

Switch structures in the live renderer under Render Settings → Acceleration (the geometry
is rebuilt and the shader variant swapped), or with `gpu_raytracer --accel <kind>`.
The steps for adding a structure are in the module docs of `src/accel/mod.rs`.

## Lighting Implementation

### src/shaders/raytracer.wgsl

```wgsl
// Fixed lighting model in shader
fn compute_lighting(hit: HitInfo, normal: vec3<f32>) -> vec3<f32> {
    var light = vec3(0.0);

    // Ambient
    light += scene.ambient_color.rgb;

    // Directional (with shadow test)
    let to_light = -scene.light_direction.xyz;
    if (!in_shadow(hit.point + normal * 0.001, to_light)) {
        let diffuse = max(dot(normal, to_light), 0.0);
        light += scene.light_color.rgb * diffuse * scene.light_direction.w;
    }

    return light;
}
```

## Future Improvements

### Add More Light Types
- Area lights (soft shadows)
- Spotlights
- Environment maps (image-based lighting)

### Material System
- Currently basic (color + roughness)
- Could add: metallic, emission, transparency
- PBR (Physically Based Rendering) model

### Acceleration
- More structures: see "Acceleration Structures" above

## Testing

```bash
# Offline GPU raytracer
cargo run --bin gpu_raytracer --release > output.ppm

# Interactive GPU raytracer (real-time)
cargo run --bin live_raytracer --release
```

## Key Takeaways

✅ **Shared Infrastructure**: Common scene data and utilities for both renderers
✅ **Performance**: GPU version suitable for interactive use
