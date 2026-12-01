use std::sync::mpsc;

use anyhow::{Context, Result, anyhow};
use rust_raytracer::mesh::Mesh;
use rust_raytracer::raytracer_core::{
    ComputeBindings, DefaultScene, GpuSceneData, OutputBuffers, RAYTRACER_SHADER, RenderSettings,
    SceneBuffers, create_compute_bind_group, create_compute_bind_group_layout,
    create_compute_pipeline, create_environment_sampler, create_environment_texture,
    load_environment_rgb,
};

// Same default environment map as the live raytracer
const ENV_MAP_PATH: &str = "data/rogland_sunset_4k.exr";

fn main() -> Result<()> {
    pollster::block_on(run())
}

async fn run() -> Result<()> {
    let width: u32 = 800;
    let height: u32 = 600;

    // The same default scene as the live renderer, rendered at higher quality.
    let original_bunny = Mesh::from_obj_file("data/bunny.obj", DefaultScene::bunny_material())
        .map_err(|err| anyhow!("failed to load bunny OBJ: {err}"))?;
    let scene = DefaultScene::new(width, height, original_bunny);
    let scene_data = GpuSceneData::new(
        &scene,
        width,
        height,
        RenderSettings {
            samples_per_pixel: 256,
            max_bounces: 3,
        },
    );

    let instance = wgpu::Instance::default();
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        })
        .await
        .context("failed to find GPU adapter")?;

    let (device, queue) = adapter
        .request_device(
            &wgpu::DeviceDescriptor {
                label: Some("gpu-raytracer-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
            },
            None,
        )
        .await
        .context("failed to create device")?;

    let scene_buffers = SceneBuffers::new(&device, &scene_data);
    let output = OutputBuffers::new(&device, width, height);
    let padded_width = output.padded_width;

    // The output buffer is STORAGE and so cannot be mapped for reading; copy it into a
    // MAP_READ staging buffer. No COPY_DST on the output: the shader overwrites every pixel.
    let staging_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("staging-buffer"),
        size: output.image_size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    // Full-resolution environment map (the live renderer downsamples for speed).
    let (env_width, env_height, env_rgb) = load_environment_rgb(ENV_MAP_PATH, None)?;
    let environment_texture =
        create_environment_texture(&device, &queue, env_width, env_height, &env_rgb);
    let environment_view = environment_texture.create_view(&wgpu::TextureViewDescriptor::default());
    let environment_sampler = create_environment_sampler(&device);

    let bind_group_layout = create_compute_bind_group_layout(&device);
    let bind_group = create_compute_bind_group(
        &device,
        &bind_group_layout,
        &ComputeBindings {
            uniform: &scene_buffers.uniform,
            triangles: &scene_buffers.triangles,
            spheres: &scene_buffers.spheres,
            image: &output.image,
            bvh: &scene_buffers.bvh,
            environment_view: &environment_view,
            environment_sampler: &environment_sampler,
        },
    );
    let pipeline = create_compute_pipeline(
        &device,
        &bind_group_layout,
        "raytracer-pipeline",
        RAYTRACER_SHADER,
    );

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("raytracer-encoder"),
    });

    {
        let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("raytracer-pass"),
            timestamp_writes: None,
        });
        cpass.set_pipeline(&pipeline);
        cpass.set_bind_group(0, &bind_group, &[]);
        let workgroup_size = [8u32, 8u32];
        let dispatch_x = (width + workgroup_size[0] - 1).div_ceil(workgroup_size[0]);
        let dispatch_y = (height + workgroup_size[1] - 1).div_ceil(workgroup_size[1]);
        cpass.dispatch_workgroups(dispatch_x, dispatch_y, 1);
    }

    encoder.copy_buffer_to_buffer(&output.image, 0, &staging_buffer, 0, output.image_size);

    queue.submit(Some(encoder.finish()));

    let buffer_slice = staging_buffer.slice(..);
    let (sender, receiver) = mpsc::channel();
    buffer_slice.map_async(wgpu::MapMode::Read, move |result| {
        sender.send(result).ok();
    });
    device.poll(wgpu::Maintain::Wait);
    receiver
        .recv()
        .context("failed to receive staging buffer map result")?
        .context("failed to map staging buffer")?;

    {
        let data = buffer_slice.get_mapped_range();
        let pixels: &[f32] = bytemuck::cast_slice(&data);

        println!("P3");
        println!("{} {}", width, height);
        println!("255");

        for j in (0..height).rev() {
            for i in 0..width {
                let idx = ((j * padded_width) + i) as usize * 4;
                let r_linear = pixels[idx];
                let g_linear = pixels[idx + 1];
                let b_linear = pixels[idx + 2];

                let r = r_linear.clamp(0.0, 1.0).sqrt();
                let g = g_linear.clamp(0.0, 1.0).sqrt();
                let b = b_linear.clamp(0.0, 1.0).sqrt();

                let ir = (255.0 * r) as u8;
                let ig = (255.0 * g) as u8;
                let ib = (255.0 * b) as u8;

                println!("{} {} {}", ir, ig, ib);
            }
        }
    }

    staging_buffer.unmap();

    Ok(())
}
