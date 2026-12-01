//! GPU setup shared by the offline (`gpu_raytracer`) and live (`live_raytracer`)
//! binaries, so that a new shader binding or scene change is made in one place.
//!
//! The compute bind group layout in [`create_compute_bind_group_layout`] must
//! match the `@group(0)` declarations in `shaders/raytracer.wgsl`.

use std::borrow::Cow;

use anyhow::{Result, anyhow};
use bytemuck::Zeroable;
use wgpu::util::DeviceExt;

use crate::camera::Camera;
use crate::gpu_scene::{
    GpuBvhNode, GpuSphere, GpuTriangle, SceneUniform, camera_frame, mesh_to_gpu_data,
    sphere_to_gpu, vec3_to_array,
};
use crate::material::Material;
use crate::mesh::Mesh;
use crate::sphere::Sphere;
use crate::texture::Texture;
use crate::vec3::Vec3;

/// Materials with `metallic` above this are treated as metals by the shader.
pub const METALLIC_THRESHOLD: f32 = 0.5;

/// Source of the path tracing compute shader.
pub const RAYTRACER_SHADER: &str = include_str!("shaders/raytracer.wgsl");
/// Source of the normals-visualisation compute shader (same bind group layout).
pub const NORMALS_SHADER: &str = include_str!("shaders/raytracer_normals.wgsl");

// ---------------------------------------------------------------------------
// Scene
// ---------------------------------------------------------------------------

/// The default demo scene: the bunny, a floor sphere, a metal sphere and a glass sphere.
pub struct DefaultScene {
    pub camera: Camera,
    /// The bunny as loaded, before rotation and scaling (the live UI re-derives from it).
    pub original_bunny: Mesh,
    /// The bunny rotated, scaled and placed in the scene.
    pub bunny: Mesh,
    pub spheres: Vec<Sphere>,
}

impl DefaultScene {
    /// Material to load the bunny with.
    pub fn bunny_material() -> Material {
        Material::new(Vec3::new(1.0, 1.0, 1.0), 0.5)
    }

    /// Builds the scene around an already loaded bunny (see [`Self::bunny_material`]).
    /// Loading is left to the caller because it differs per platform (file vs. embedded).
    pub fn new(width: u32, height: u32, original_bunny: Mesh) -> Self {
        let camera = Camera::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::new(0.0, 1.0, 0.0),
            60.0,
            width as f64,
            height as f64,
        );

        let mut bunny = original_bunny.clone();
        bunny.rotate_y(180.0);
        bunny.transform(10.0, Vec3::new(0.0, -1.0, 4.0));

        let floor = Sphere::new(
            Vec3::new(0.0, -1001.0, 0.0),
            1000.0,
            Material::new(Vec3::new(1.0, 1.0, 1.0), 0.25),
        );
        // Green metallic sphere - shiny like chrome
        let metal = Sphere::new(
            Vec3::new(2.0, 0.0, 5.0),
            1.0,
            Material::new_metallic(Vec3::new(0.8, 1.0, 0.8), 0.1),
        );
        // Clear glass sphere (refractive)
        let glass = Sphere::new(
            Vec3::new(-1.6, 0.0, 5.0),
            1.0,
            Material::new_dielectric(Vec3::new(1.0, 1.0, 1.0), 0.0),
        );

        DefaultScene {
            camera,
            original_bunny,
            bunny,
            spheres: vec![floor, metal, glass],
        }
    }
}

/// Per-renderer quality settings; the offline renderer wants quality, the live one speed.
#[derive(Clone, Copy, Debug)]
pub struct RenderSettings {
    pub samples_per_pixel: u32,
    pub max_bounces: u32,
}

/// A scene packed for the GPU: the uniform block plus the storage buffer contents.
/// Storage arrays are never empty (a zeroed element is added) because WGSL
/// cannot bind zero-sized buffers; the counts in `uniform` stay accurate.
pub struct GpuSceneData {
    pub uniform: SceneUniform,
    pub triangles: Vec<GpuTriangle>,
    pub bvh_nodes: Vec<GpuBvhNode>,
    pub spheres: Vec<GpuSphere>,
}

impl GpuSceneData {
    pub fn new(scene: &DefaultScene, width: u32, height: u32, settings: RenderSettings) -> Self {
        let (mut triangles, mut bvh_nodes) = mesh_to_gpu_data(&scene.bunny);
        let triangle_count = triangles.len() as u32;
        let bvh_node_count = if triangle_count == 0 {
            0
        } else {
            bvh_nodes.len() as u32
        };
        if triangles.is_empty() {
            triangles.push(GpuTriangle::zeroed());
        }
        if bvh_nodes.is_empty() {
            bvh_nodes.push(GpuBvhNode::zeroed());
        }

        let mut spheres: Vec<GpuSphere> = scene.spheres.iter().map(sphere_to_gpu).collect();
        let sphere_count = spheres.len() as u32;
        if spheres.is_empty() {
            spheres.push(GpuSphere::zeroed());
        }

        let (lower_left_corner, horizontal, vertical) = camera_frame(&scene.camera);

        let directional_dir = Vec3::new(3.0, -3.0, 3.0).normalize();
        let directional_strength = 0.8_f64;
        let directional_color = Vec3::new(1.0, 1.0, 1.0);
        let ambient_color = Vec3::new(0.1, 0.1, 0.1) * 0.2;

        let mesh_material = &scene.bunny.material;
        let mesh_material_type = if mesh_material.metallic as f32 > METALLIC_THRESHOLD {
            1.0
        } else {
            0.0
        };

        let uniform = SceneUniform {
            resolution: [width, height, triangle_count, sphere_count],
            camera_position: vec3_to_array(scene.camera.position, 0.0),
            lower_left_corner: vec3_to_array(lower_left_corner, 0.0),
            horizontal: vec3_to_array(horizontal, 0.0),
            vertical: vec3_to_array(vertical, 0.0),
            light_direction: vec3_to_array(directional_dir, directional_strength as f32),
            light_color: vec3_to_array(directional_color, 0.0),
            ambient_color: vec3_to_array(ambient_color, 1.0), // w: environment_strength
            mesh_color: vec3_to_array(mesh_material.color, 1.0),
            mesh_material: [
                mesh_material.roughness as f32,
                mesh_material.metallic as f32,
                mesh_material_type,
                0.0,
            ],
            render_config: [
                settings.samples_per_pixel,
                settings.max_bounces,
                padded_width(width),
                0,
            ],
            accel_info: [bvh_node_count, 0, 0, 0],
        };

        GpuSceneData {
            uniform,
            triangles,
            bvh_nodes,
            spheres,
        }
    }
}

/// The scene's GPU buffers (everything except the per-frame output).
pub struct SceneBuffers {
    pub uniform: wgpu::Buffer,
    pub triangles: wgpu::Buffer,
    pub bvh: wgpu::Buffer,
    pub spheres: wgpu::Buffer,
}

impl SceneBuffers {
    pub fn new(device: &wgpu::Device, data: &GpuSceneData) -> Self {
        let storage = |label: &str, contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        SceneBuffers {
            uniform: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("scene-uniform"),
                contents: bytemuck::bytes_of(&data.uniform),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            }),
            triangles: storage("triangle-buffer", bytemuck::cast_slice(&data.triangles)),
            bvh: storage("bvh-buffer", bytemuck::cast_slice(&data.bvh_nodes)),
            spheres: storage("sphere-buffer", bytemuck::cast_slice(&data.spheres)),
        }
    }
}

// ---------------------------------------------------------------------------
// Output buffers
// ---------------------------------------------------------------------------

/// Bytes per pixel of the image buffer (`vec4<f32>`).
pub const IMAGE_BYTES_PER_PIXEL: u32 = 16;

/// Bytes per image row, padded to wgpu's copy alignment so the buffer can be
/// copied to or from a texture.
pub fn padded_bytes_per_row(width: u32) -> u32 {
    (width * IMAGE_BYTES_PER_PIXEL).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
        * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT
}

/// Row stride in pixels. The image buffer is indexed with this
/// (`y * padded_width + x`), matching `render_config.z` in the shader.
pub fn padded_width(width: u32) -> u32 {
    padded_bytes_per_row(width) / IMAGE_BYTES_PER_PIXEL
}

/// The buffer the compute shader writes.
pub struct OutputBuffers {
    /// `vec4<f32>` radiance per pixel.
    pub image: wgpu::Buffer,
    pub padded_width: u32,
    pub image_size: u64,
}

impl OutputBuffers {
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let padded_width = padded_width(width);
        let image_size = padded_width as u64 * height as u64 * IMAGE_BYTES_PER_PIXEL as u64;

        OutputBuffers {
            // STORAGE for the shader, COPY_SRC so it can be copied out for readback.
            image: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("output-buffer"),
                size: image_size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            padded_width,
            image_size,
        }
    }
}

// ---------------------------------------------------------------------------
// Environment map
// ---------------------------------------------------------------------------

/// Loads an EXR environment map from disk as tonemapped 8-bit RGB, downsampled so
/// neither side exceeds `max_dim` (if given). Returns `(width, height, rgb)`.
/// Not usable on wasm32 (no filesystem); fetch the bytes and use
/// `Texture::from_exr_bytes` there.
pub fn load_environment_rgb(path: &str, max_dim: Option<u32>) -> Result<(u32, u32, Vec<u8>)> {
    let mut texture = Texture::from_exr(path)
        .map_err(|err| anyhow!("failed to load environment map '{path}': {err}"))?;
    if let Some(max_dim) = max_dim {
        texture.downsample_to_max_dim(max_dim);
    }
    Ok((texture.width, texture.height, texture.data))
}

/// Uploads tonemapped 8-bit RGB data as an `Rgba8Unorm` texture.
pub fn create_environment_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    rgb_data: &[u8],
) -> wgpu::Texture {
    let mut rgba_data = Vec::with_capacity(width as usize * height as usize * 4);
    for [r, g, b] in rgb_data.as_chunks::<3>().0 {
        rgba_data.extend_from_slice(&[*r, *g, *b, 255]);
    }

    device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("environment-texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &rgba_data,
    )
}

/// Sampler for the equirectangular environment map (wraps horizontally, clamps vertically).
pub fn create_environment_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("environment-sampler"),
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    })
}

// ---------------------------------------------------------------------------
// Compute bind group and pipeline
// ---------------------------------------------------------------------------

/// Everything bound to the raytracing compute shader (`@group(0)`).
pub struct ComputeBindings<'a> {
    pub uniform: &'a wgpu::Buffer,
    pub triangles: &'a wgpu::Buffer,
    pub spheres: &'a wgpu::Buffer,
    pub image: &'a wgpu::Buffer,
    pub bvh: &'a wgpu::Buffer,
    pub environment_view: &'a wgpu::TextureView,
    pub environment_sampler: &'a wgpu::Sampler,
}

/// The single definition of the compute shader's binding layout. Keep in sync
/// with the `@group(0) @binding(n)` declarations in `raytracer.wgsl`.
pub fn create_compute_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let buffer = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let read_only = wgpu::BufferBindingType::Storage { read_only: true };
    let read_write = wgpu::BufferBindingType::Storage { read_only: false };

    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("raytracer-bind-layout"),
        entries: &[
            buffer(0, wgpu::BufferBindingType::Uniform), // scene uniform
            buffer(1, read_only),                        // triangles
            buffer(2, read_only),                        // spheres
            buffer(3, read_write),                       // image output
            buffer(4, read_only),                        // BVH nodes
            wgpu::BindGroupLayoutEntry {
                binding: 5, // environment map
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 6, // environment sampler
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

pub fn create_compute_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    bindings: &ComputeBindings,
) -> wgpu::BindGroup {
    fn entry(binding: u32, resource: wgpu::BindingResource<'_>) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry { binding, resource }
    }
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("raytracer-bind-group"),
        layout,
        entries: &[
            entry(0, bindings.uniform.as_entire_binding()),
            entry(1, bindings.triangles.as_entire_binding()),
            entry(2, bindings.spheres.as_entire_binding()),
            entry(3, bindings.image.as_entire_binding()),
            entry(4, bindings.bvh.as_entire_binding()),
            entry(
                5,
                wgpu::BindingResource::TextureView(bindings.environment_view),
            ),
            entry(
                6,
                wgpu::BindingResource::Sampler(bindings.environment_sampler),
            ),
        ],
    })
}

/// Creates a compute pipeline from WGSL `source` (an `fn main` entry point) using the
/// layout from [`create_compute_bind_group_layout`].
pub fn create_compute_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    label: &str,
    source: &str,
) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(source)),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("raytracer-pipeline-layout"),
        bind_group_layouts: &[layout],
        push_constant_ranges: &[],
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: "main",
    })
}
