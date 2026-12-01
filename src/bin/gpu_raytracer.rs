use anyhow::{Context, Result, anyhow};
use rust_raytracer::mesh::Mesh;
use rust_raytracer::raytracer_core::{
    DefaultScene, GpuSceneData, Raytracer, Readback, RenderMode, RenderSettings,
    load_environment_rgb, request_device,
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

    let (device, queue) = request_device(&adapter, "gpu-raytracer-device").await?;

    // Full-resolution environment map (the live renderer downsamples for speed).
    let (env_width, env_height, env_rgb) = load_environment_rgb(ENV_MAP_PATH, None)?;
    let raytracer = Raytracer::new(
        &device,
        &queue,
        &scene_data,
        width,
        height,
        (env_width, env_height, &env_rgb),
    );
    let padded_width = raytracer.padded_width();

    // The output is a STORAGE buffer and cannot be mapped for reading; copy it into a
    // staging buffer.
    let readback = Readback::new(&device, "image-readback", raytracer.image_size());

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("raytracer-encoder"),
    });
    raytracer.encode_render(&mut encoder, RenderMode::PathTrace);
    readback.copy_from(&mut encoder, raytracer.image());
    queue.submit(Some(encoder.finish()));

    {
        let pixels: Vec<f32> = readback.read(&device)?;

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

    Ok(())
}
