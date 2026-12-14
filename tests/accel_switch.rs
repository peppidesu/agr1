//! Switches the acceleration structure of a live `Raytracer` (as the live renderer's dropdown
//! does) and checks every structure renders exactly the same image. A new structure that
//! misses or misorders hits fails here against the others.
//!
//! Needs a Vulkan/Metal/DX12 adapter (a software one such as lavapipe is fine); the test
//! skips itself, with a message, when none is available.

use rust_raytracer::accel::AccelKind;
use rust_raytracer::camera::Camera;
use rust_raytracer::gpu_scene::build_geometry;
use rust_raytracer::material::Material;
use rust_raytracer::mesh::Mesh;
use rust_raytracer::raytracer_core::{
    DefaultScene, GpuSceneData, Raytracer, Readback, RenderMode, RenderSettings, request_device,
};
use rust_raytracer::sphere::Sphere;
use rust_raytracer::vec3::Vec3;

const WIDTH: u32 = 640;
const HEIGHT: u32 = 480;

fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::LowPower,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))?;
    pollster::block_on(request_device(&adapter, "accel-switch-test-device")).ok()
}

/// A floor quad, a few spheres and a small triangle fan, in front of the camera.
fn scene() -> DefaultScene {
    let camera = Camera::new(
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, -1.0),
        Vec3::new(0.0, 1.0, 0.0),
        60.0,
        WIDTH as f64,
        HEIGHT as f64,
    );
    let floor = Mesh::new(
        vec![
            Vec3::new(-10.0, -1.0, 1.0),
            Vec3::new(10.0, -1.0, 1.0),
            Vec3::new(10.0, -1.0, 20.0),
            Vec3::new(-10.0, -1.0, 20.0),
        ],
        vec![0, 1, 2, 0, 2, 3],
        Vec::new(),
        Vec::new(),
        Material::new(Vec3::new(0.8, 0.8, 0.8), 0.5),
    );
    let fan = Mesh::new(
        (0..8)
            .map(|i| {
                let a = i as f64 * std::f64::consts::TAU / 8.0;
                Vec3::new(a.cos(), a.sin() + 0.5, 6.0)
            })
            .chain([Vec3::new(0.0, 0.5, 5.5)])
            .collect(),
        (0..8).flat_map(|i| [8, i, (i + 1) % 8]).collect(),
        Vec::new(),
        Vec::new(),
        Material::new_metallic(Vec3::new(0.9, 0.6, 0.3), 0.2),
    );
    let spheres = (0..4)
        .map(|i| {
            Sphere::new(
                Vec3::new(i as f64 * 1.5 - 2.25, -0.5, 4.0 + i as f64),
                0.5,
                Material::new(Vec3::new(0.2, 0.4 + i as f64 * 0.1, 0.9), 0.3),
            )
        })
        .collect();
    DefaultScene {
        camera,
        original_bunny: None,
        meshes: vec![floor, fan],
        spheres,
    }
}

fn render(device: &wgpu::Device, queue: &wgpu::Queue, raytracer: &Raytracer) -> Vec<f32> {
    let readback = Readback::new(device, "accel-switch-readback", raytracer.image_size());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("accel-switch-encoder"),
    });
    raytracer.encode_render(&mut encoder, RenderMode::PathTrace);
    readback.copy_from(&mut encoder, raytracer.image());
    queue.submit(Some(encoder.finish()));
    readback.read(device).expect("image readback")
}

#[test]
fn switching_accel_renders_the_same_image() {
    let Some((device, queue)) = device() else {
        eprintln!("skipping: no GPU adapter available");
        return;
    };
    let scene = scene();
    let settings = RenderSettings {
        samples_per_pixel: 4,
        max_bounces: 6,
    };
    let mut data = GpuSceneData::new(&scene, WIDTH, HEIGHT, settings, AccelKind::default());
    let environment = [128u8, 160, 200];
    let mut raytracer = Raytracer::new(
        &device,
        &queue,
        &data,
        WIDTH,
        HEIGHT,
        (1, 1, &environment[..]),
    );

    let reference = render(&device, &queue, &raytracer);
    assert!(
        reference.windows(2).any(|w| w[0] != w[1]),
        "reference image is uniform; the scene was not hit"
    );

    // Every structure, then back to the first, so the swap is exercised in both directions.
    for kind in AccelKind::ALL.into_iter().chain([AccelKind::default()]) {
        let geometry = build_geometry(&scene.meshes, &scene.spheres, kind);
        raytracer.set_geometry(&device, &queue, &geometry);
        data.uniform.set_geometry(&geometry);
        raytracer.write_uniform(&queue, &data.uniform);
        assert_eq!(raytracer.accel_kind(), kind);
        assert!(
            render(&device, &queue, &raytracer) == reference,
            "{kind:?} renders a different image than {:?}",
            AccelKind::default()
        );
    }
}
