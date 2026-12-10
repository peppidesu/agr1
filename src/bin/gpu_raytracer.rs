use anyhow::{Context, Result, anyhow};
use clap::{Parser, ValueEnum};
use rust_raytracer::accel::AccelKind;
use rust_raytracer::gpu_scene::PixelMetrics;
use rust_raytracer::heatmap::HeatmapMetric;
use rust_raytracer::mesh::Mesh;
use rust_raytracer::raytracer_core::{
    DefaultScene, GpuSceneData, Raytracer, Readback, RenderMode, RenderSettings,
    load_environment_rgb, request_device,
};

// Same default environment map as the live raytracer
const ENV_MAP_PATH: &str = "data/rogland_sunset_4k.exr";

/// Offline GPU path tracer. Writes the rendered image to stdout as a PPM
/// (redirect it to a file); statistics are printed to stderr.
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    /// Render the meshes of this .glb file instead of the default scene
    #[arg(long, value_name = "FILE")]
    scene: Option<String>,

    /// Write a heatmap of a per-pixel statistic to stdout instead of the rendered image
    #[arg(long, value_enum, value_name = "METRIC")]
    heatmap: Option<HeatmapMetric>,

    /// Acceleration structure to trace with
    #[arg(long, value_enum, value_name = "KIND", default_value_t = AccelKind::default())]
    accel: AccelKind,

    /// Samples per pixel (lower it for slow acceleration structures, or the GPU driver may
    /// kill the long-running dispatch)
    #[arg(long, value_name = "N", default_value_t = 256)]
    samples: u32,
}

/// The metric's command-line name, e.g. `traversal-steps`.
fn metric_name(metric: HeatmapMetric) -> String {
    metric
        .to_possible_value()
        .map(|value| value.get_name().to_string())
        .unwrap_or_default()
}

fn main() -> Result<()> {
    pollster::block_on(run(Cli::parse()))
}

/// Image-wide totals aggregated from the per-pixel `PixelMetrics` read back from the GPU.
#[derive(Debug, Default)]
struct Metrics {
    /// Total traversal steps (nodes visited) over all pixels.
    traversal_steps: usize,
    /// Highest per-pixel traversal step count.
    max_traversal_steps_per_pixel: u32,
    /// Total ray-primitive intersection checks over all pixels.
    isect_checks: usize,
    /// Highest per-pixel intersection check count.
    max_isect_checks_per_pixel: u32,
    /// Total ray traversals (trace_ray calls) over all pixels.
    ray_traversals: usize,
}

impl Metrics {
    fn from_pixels(pixels: &[PixelMetrics]) -> Self {
        let mut totals = Metrics::default();
        for p in pixels {
            totals.traversal_steps += p.traversal_steps as usize;
            totals.max_traversal_steps_per_pixel =
                totals.max_traversal_steps_per_pixel.max(p.traversal_steps);
            totals.isect_checks += p.isect_checks as usize;
            totals.max_isect_checks_per_pixel =
                totals.max_isect_checks_per_pixel.max(p.isect_checks);
            totals.ray_traversals += p.ray_traversals as usize;
        }
        totals
    }

    /// Average intersection checks per ray traversal (ratio of the image-wide totals).
    fn avg_isect_checks_per_traversal(&self) -> f64 {
        if self.ray_traversals == 0 {
            0.0
        } else {
            self.isect_checks as f64 / self.ray_traversals as f64
        }
    }
}

async fn run(options: Cli) -> Result<()> {
    let width: u32 = 800;
    let height: u32 = 600;

    // The same default scene as the live renderer (or a glb file), rendered at higher quality.
    let scene = match &options.scene {
        Some(path) => DefaultScene::from_glb(width, height, path)?,
        None => {
            let original_bunny =
                Mesh::from_obj_file("data/bunny.obj", DefaultScene::bunny_material())
                    .map_err(|err| anyhow!("failed to load bunny OBJ: {err}"))?;
            DefaultScene::new(width, height, original_bunny)
        }
    };
    let scene_data = GpuSceneData::new(
        &scene,
        width,
        height,
        RenderSettings {
            samples_per_pixel: options.samples,
            max_bounces: 3,
        },
        options.accel,
    );
    eprintln!(
        "acceleration structure: {} ({} primitives)",
        options.accel.label(),
        scene_data.uniform.resolution[2]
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

    // The outputs are STORAGE buffers and cannot be mapped for reading, so each is copied
    // into a staging buffer. With --heatmap the shared GPU pass colours the metrics into an
    // image with the same layout as the render; its colour scale is copied out to report it.
    let image_readback = Readback::new(&device, "image-readback", raytracer.image_size());
    let metrics_readback = Readback::new(&device, "metrics-readback", raytracer.metrics_size());
    let max_readback = Readback::new(&device, "heatmap-max-readback", 4);

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("raytracer-encoder"),
    });
    raytracer.encode_render(&mut encoder, RenderMode::PathTrace);
    match options.heatmap {
        Some(metric) => {
            raytracer.encode_heatmap(&queue, &mut encoder, metric, 0);
            max_readback.copy_from(&mut encoder, raytracer.heatmap_max());
            image_readback.copy_from(&mut encoder, raytracer.heatmap_image());
        }
        None => image_readback.copy_from(&mut encoder, raytracer.image()),
    }
    metrics_readback.copy_from(&mut encoder, raytracer.metrics());
    queue.submit(Some(encoder.finish()));

    if let Some(metric) = options.heatmap {
        let max: Vec<f32> = max_readback.read(&device)?;
        eprintln!(
            "heatmap '{}': 0 (dark) to {:.2} (bright)",
            metric_name(metric),
            max[0]
        );
    }

    let per_pixel_metrics: Vec<PixelMetrics> = metrics_readback.read(&device)?;
    let metrics = Metrics::from_pixels(&per_pixel_metrics);
    let pixel_count = (width as f64) * (height as f64);
    eprintln!(
        "traversal steps: {} total, {} max per pixel ({:.1} avg)",
        metrics.traversal_steps,
        metrics.max_traversal_steps_per_pixel,
        metrics.traversal_steps as f64 / pixel_count
    );
    eprintln!(
        "intersection checks: {} total, {} max per pixel ({:.1} avg)",
        metrics.isect_checks,
        metrics.max_isect_checks_per_pixel,
        metrics.isect_checks as f64 / pixel_count
    );
    eprintln!(
        "ray traversals: {} total, {:.2} intersection checks per traversal on average",
        metrics.ray_traversals,
        metrics.avg_isect_checks_per_traversal()
    );

    // The image readback holds either the render or (with --heatmap) the heatmap image;
    // both are linear colour that gets gamma-corrected here.
    {
        let pixels: Vec<f32> = image_readback.read(&device)?;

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
