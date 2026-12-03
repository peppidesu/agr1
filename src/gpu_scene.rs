// GPU Scene Setup Module
// This module provides utilities for setting up scenes for GPU raytracing.
// Note: The GPU uses its own WGSL shader implementation of lighting,
// separate from the CPU Scene and Light structs.

use crate::camera::Camera;
use crate::material::{Material, MaterialType};
use crate::mesh::{Mesh, TextureImage};
use crate::sphere::Sphere;
use crate::vec3::Vec3;
use bytemuck::{Pod, Zeroable};
use std::cmp::Ordering;
use std::sync::Arc;

/// Primitive kind tags (must match `raytracer.wgsl`).
pub const PRIMITIVE_TRIANGLE: u32 = 0;
pub const PRIMITIVE_SPHERE: u32 = 1;

/// One BVH primitive: a triangle or a sphere. Both live in the same buffer so a single
/// BVH can span every mesh and sphere in the scene. Must match the WGSL `Primitive`.
///
/// - Triangle: `p0`, `p1`, `p2` are the vertices, `n0`..`n2` the vertex normals.
/// - Sphere: `p0` is the center, `p1[0]` the radius; the rest is unused.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GpuPrimitive {
    pub p0: [f32; 3],
    pub kind: u32,
    pub p1: [f32; 3],
    /// Index into the material table.
    pub material: u32,
    pub p2: [f32; 3],
    pub _padding: u32,
    pub n0: [f32; 4],
    pub n1: [f32; 4],
    pub n2: [f32; 4],
    /// Triangle texture coordinates: `uv01` = (u0, v0, u1, v1), `uv2` = (u2, v2, 0, 0).
    pub uv01: [f32; 4],
    pub uv2: [f32; 4],
}

/// Entry of the material table, referenced by [`GpuPrimitive::material`].
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct GpuMaterial {
    pub color: [f32; 4],    // xyz: color, w: unused
    pub params: [f32; 4], // x: roughness, y: metallic, z: material_type (0 diffuse, 1 metallic, 2 glass), w: base color texture layer (-1 = none)
    pub emissive: [f32; 4], // xyz: emitted radiance, w: unused
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct SceneUniform {
    pub resolution: [u32; 4], // width, height, primitive_count, unused
    pub camera_position: [f32; 4],
    pub lower_left_corner: [f32; 4],
    pub horizontal: [f32; 4],
    pub vertical: [f32; 4],
    pub light_direction: [f32; 4], // xyz: direction, w: intensity
    pub light_color: [f32; 4],
    pub ambient_color: [f32; 4],
    pub render_config: [u32; 4], // samples_per_pixel, max_bounces, padded_width_in_pixels, frame_seed
    pub accel_info: [u32; 4],    // bvh_node_count, reserved
}

/// Per-pixel metrics written by `raytracer.wgsl` (binding 7), one entry per pixel
/// in the same padded row layout as the image buffer. Must match the WGSL
/// `PixelMetrics` struct field-for-field. All counters are summed over every
/// sample and bounce of the pixel.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct PixelMetrics {
    /// BVH traversal steps: nodes popped from the traversal stack and tested.
    pub traversal_steps: u32,
    /// Ray-primitive intersection checks (triangles + spheres).
    pub isect_checks: u32,
    /// Ray traversals: one per `trace_ray` call (primary and bounce rays). The
    /// denominator for per-ray averages such as `isect_checks / ray_traversals`.
    pub ray_traversals: u32,
}

pub fn vec3_to_array(vec: Vec3, w: f32) -> [f32; 4] {
    [vec.x as f32, vec.y as f32, vec.z as f32, w]
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct GpuBvhNode {
    pub bounds_min: [f32; 4],
    pub bounds_max: [f32; 4],
    pub left_first: u32,
    pub prim_count: u32,
    pub right_child: u32,
    pub _padding: u32,
}

#[derive(Clone, Copy)]
struct BuildPrimitive {
    primitive: GpuPrimitive,
    bounds_min: Vec3,
    bounds_max: Vec3,
    centroid: Vec3,
}

fn triangle_bounds(v0: Vec3, v1: Vec3, v2: Vec3) -> (Vec3, Vec3) {
    let min = Vec3::new(
        v0.x.min(v1.x).min(v2.x),
        v0.y.min(v1.y).min(v2.y),
        v0.z.min(v1.z).min(v2.z),
    );
    let max = Vec3::new(
        v0.x.max(v1.x).max(v2.x),
        v0.y.max(v1.y).max(v2.y),
        v0.z.max(v1.z).max(v2.z),
    );
    (min, max)
}

fn centroid_component(primitive: &BuildPrimitive, axis: usize) -> f64 {
    match axis {
        0 => primitive.centroid.x,
        1 => primitive.centroid.y,
        _ => primitive.centroid.z,
    }
}

fn axis_value(vec: Vec3, axis: usize) -> f64 {
    match axis {
        0 => vec.x,
        1 => vec.y,
        _ => vec.z,
    }
}

fn surface_area(min: Vec3, max: Vec3) -> f64 {
    let dx = (max.x - min.x).max(0.0);
    let dy = (max.y - min.y).max(0.0);
    let dz = (max.z - min.z).max(0.0);
    2.0 * (dx * dy + dy * dz + dz * dx)
}

/// A bucket used by the binned Surface Area Heuristic builder.
#[derive(Clone, Copy)]
struct SahBin {
    count: usize,
    bounds_min: Vec3,
    bounds_max: Vec3,
}

impl SahBin {
    fn empty() -> Self {
        SahBin {
            count: 0,
            bounds_min: Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
            bounds_max: Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
        }
    }

    fn expand(&mut self, min: Vec3, max: Vec3) {
        self.bounds_min.x = self.bounds_min.x.min(min.x);
        self.bounds_min.y = self.bounds_min.y.min(min.y);
        self.bounds_min.z = self.bounds_min.z.min(min.z);
        self.bounds_max.x = self.bounds_max.x.max(max.x);
        self.bounds_max.y = self.bounds_max.y.max(max.y);
        self.bounds_max.z = self.bounds_max.z.max(max.z);
    }

    fn merge(&mut self, other: &SahBin) {
        self.count += other.count;
        if other.count > 0 {
            self.expand(other.bounds_min, other.bounds_max);
        }
    }

    fn area(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            surface_area(self.bounds_min, self.bounds_max)
        }
    }
}

/// Reorder `indices` so that primitives whose centroid is below `split` along
/// `axis` come first. Returns the number of primitives on the left side.
fn partition_indices(
    indices: &mut [usize],
    primitives: &[BuildPrimitive],
    axis: usize,
    split: f64,
) -> usize {
    let mut left = 0usize;
    for i in 0..indices.len() {
        if centroid_component(&primitives[indices[i]], axis) < split {
            indices.swap(left, i);
            left += 1;
        }
    }
    left
}

/// Sort `indices` along `axis` and return the median offset (always a valid,
/// non-empty split for slices of length >= 2). Used as a fallback when SAH
/// cannot find a useful split (e.g. coincident centroids).
fn median_split(indices: &mut [usize], primitives: &[BuildPrimitive], axis: usize) -> usize {
    indices.sort_by(|&a, &b| {
        centroid_component(&primitives[a], axis)
            .partial_cmp(&centroid_component(&primitives[b], axis))
            .unwrap_or(Ordering::Equal)
    });
    indices.len() / 2
}

fn merge_bounds(min_a: Vec3, max_a: Vec3, min_b: Vec3, max_b: Vec3) -> (Vec3, Vec3) {
    let min = Vec3::new(
        min_a.x.min(min_b.x),
        min_a.y.min(min_b.y),
        min_a.z.min(min_b.z),
    );
    let max = Vec3::new(
        max_a.x.max(max_b.x),
        max_a.y.max(max_b.y),
        max_a.z.max(max_b.z),
    );
    (min, max)
}

fn build_bvh_nodes(
    primitives: &[BuildPrimitive],
    indices: &mut [usize],
    start: usize,
    end: usize,
    nodes: &mut Vec<GpuBvhNode>,
    output_primitives: &mut Vec<GpuPrimitive>,
) -> (u32, Vec3, Vec3) {
    const MAX_LEAF_SIZE: usize = 4;

    let node_index = nodes.len() as u32;
    nodes.push(GpuBvhNode::zeroed());

    let count = end - start;

    if count <= MAX_LEAF_SIZE {
        let first_prim = output_primitives.len() as u32;
        let mut bounds_min = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut bounds_max = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);

        for &idx in &indices[start..end] {
            let primitive = &primitives[idx];
            output_primitives.push(primitive.primitive);
            bounds_min.x = bounds_min.x.min(primitive.bounds_min.x);
            bounds_min.y = bounds_min.y.min(primitive.bounds_min.y);
            bounds_min.z = bounds_min.z.min(primitive.bounds_min.z);
            bounds_max.x = bounds_max.x.max(primitive.bounds_max.x);
            bounds_max.y = bounds_max.y.max(primitive.bounds_max.y);
            bounds_max.z = bounds_max.z.max(primitive.bounds_max.z);
        }

        nodes[node_index as usize] = GpuBvhNode {
            bounds_min: vec3_to_array(bounds_min, 0.0),
            bounds_max: vec3_to_array(bounds_max, 0.0),
            left_first: first_prim,
            prim_count: count as u32,
            right_child: 0,
            _padding: 0,
        };

        return (node_index, bounds_min, bounds_max);
    }

    // Compute centroid bounds to determine split axis
    let mut centroid_min = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut centroid_max = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);

    for &idx in &indices[start..end] {
        let c = primitives[idx].centroid;
        centroid_min.x = centroid_min.x.min(c.x);
        centroid_min.y = centroid_min.y.min(c.y);
        centroid_min.z = centroid_min.z.min(c.z);
        centroid_max.x = centroid_max.x.max(c.x);
        centroid_max.y = centroid_max.y.max(c.y);
        centroid_max.z = centroid_max.z.max(c.z);
    }

    let extent = Vec3::new(
        centroid_max.x - centroid_min.x,
        centroid_max.y - centroid_min.y,
        centroid_max.z - centroid_min.z,
    );

    // Largest-extent axis, used as the SAH fallback when no good split exists.
    let mut largest_axis = 0;
    if extent.y > extent.x {
        largest_axis = 1;
    }
    if extent.z > axis_value(extent, largest_axis) {
        largest_axis = 2;
    }

    // Binned Surface Area Heuristic: evaluate candidate split planes across all
    // three axes and pick the one minimising expected traversal cost. This
    // produces tighter, faster-to-traverse trees than a plain median split.
    const NUM_BINS: usize = 12;
    let mut best_cost = f64::INFINITY;
    let mut best_axis = largest_axis;
    let mut best_split = 0.0f64;
    let mut found_split = false;

    for axis in 0..3 {
        let axis_min = axis_value(centroid_min, axis);
        let axis_extent = axis_value(extent, axis);
        if axis_extent <= 0.0 {
            continue;
        }

        let mut bins = [SahBin::empty(); NUM_BINS];
        let scale = NUM_BINS as f64 / axis_extent;
        for &idx in &indices[start..end] {
            let c = centroid_component(&primitives[idx], axis);
            let mut bin = ((c - axis_min) * scale) as usize;
            if bin >= NUM_BINS {
                bin = NUM_BINS - 1;
            }
            bins[bin].count += 1;
            bins[bin].expand(primitives[idx].bounds_min, primitives[idx].bounds_max);
        }

        // Prefix sweep: bounds/count of everything left of each split plane.
        let mut left_area = [0.0f64; NUM_BINS - 1];
        let mut left_count = [0usize; NUM_BINS - 1];
        let mut acc = SahBin::empty();
        for i in 0..(NUM_BINS - 1) {
            acc.merge(&bins[i]);
            left_area[i] = acc.area();
            left_count[i] = acc.count;
        }

        // Suffix sweep: combine with the right side to score each plane.
        let mut acc_right = SahBin::empty();
        for i in (0..(NUM_BINS - 1)).rev() {
            acc_right.merge(&bins[i + 1]);
            if left_count[i] == 0 || acc_right.count == 0 {
                continue;
            }
            let cost =
                left_area[i] * left_count[i] as f64 + acc_right.area() * acc_right.count as f64;
            if cost < best_cost {
                best_cost = cost;
                best_axis = axis;
                best_split = axis_min + (i as f64 + 1.0) * (axis_extent / NUM_BINS as f64);
                found_split = true;
            }
        }
    }

    let left_count = {
        let slice = &mut indices[start..end];
        let mut lc = if found_split {
            partition_indices(slice, primitives, best_axis, best_split)
        } else {
            median_split(slice, primitives, best_axis)
        };
        // Guard against a degenerate partition (all primitives on one side).
        if lc == 0 || lc == count {
            lc = median_split(slice, primitives, best_axis);
        }
        lc
    };
    let mid = start + left_count;

    let (left_child, left_min, left_max) =
        build_bvh_nodes(primitives, indices, start, mid, nodes, output_primitives);
    let (right_child, right_min, right_max) =
        build_bvh_nodes(primitives, indices, mid, end, nodes, output_primitives);

    let (bounds_min, bounds_max) = merge_bounds(left_min, left_max, right_min, right_max);

    nodes[node_index as usize] = GpuBvhNode {
        bounds_min: vec3_to_array(bounds_min, 0.0),
        bounds_max: vec3_to_array(bounds_max, 0.0),
        left_first: left_child,
        prim_count: 0,
        right_child,
        _padding: 0,
    };

    (node_index, bounds_min, bounds_max)
}

pub fn material_to_gpu(material: &Material) -> GpuMaterial {
    let material_type = match material.material_type {
        MaterialType::Diffuse => 0.0,
        MaterialType::Metallic => 1.0,
        MaterialType::Dielectric => 2.0,
    };
    GpuMaterial {
        color: vec3_to_array(material.color, 1.0),
        params: [
            material.roughness as f32,
            material.metallic as f32,
            material_type,
            -1.0,
        ],
        emissive: vec3_to_array(material.emissive, 0.0),
    }
}

/// Everything the shader needs to trace the scene's geometry: one primitive list, the
/// single BVH over all of it, and the materials the primitives point into.
pub struct GpuGeometry {
    /// Triangles and spheres, in BVH leaf order.
    pub primitives: Vec<GpuPrimitive>,
    pub bvh_nodes: Vec<GpuBvhNode>,
    pub materials: Vec<GpuMaterial>,
    /// Base color textures; a material's `params[3]` is an index into this list.
    pub textures: Vec<Arc<TextureImage>>,
}

fn build_primitive(primitive: GpuPrimitive, bounds_min: Vec3, bounds_max: Vec3) -> BuildPrimitive {
    BuildPrimitive {
        primitive,
        bounds_min,
        bounds_max,
        centroid: (bounds_min + bounds_max) * 0.5,
    }
}

fn mesh_primitives(mesh: &Mesh, material: u32, out: &mut Vec<BuildPrimitive>) {
    for face in mesh.faces.chunks_exact(3) {
        let (i0, i1, i2) = (face[0], face[1], face[2]);
        let (v0, v1, v2) = (mesh.vertices[i0], mesh.vertices[i1], mesh.vertices[i2]);

        let face_normal = (v1 - v0).cross(&(v2 - v0)).normalize();
        let n0 = mesh.normals.get(i0).copied().unwrap_or(face_normal);
        let n1 = mesh.normals.get(i1).copied().unwrap_or(face_normal);
        let n2 = mesh.normals.get(i2).copied().unwrap_or(face_normal);

        let uv = |i: usize| {
            mesh.texture_coords
                .get(i)
                .map_or((0.0, 0.0), |&(u, v)| (u as f32, v as f32))
        };
        let (uv0, uv1, uv2) = (uv(i0), uv(i1), uv(i2));

        let primitive = GpuPrimitive {
            p0: [v0.x as f32, v0.y as f32, v0.z as f32],
            kind: PRIMITIVE_TRIANGLE,
            p1: [v1.x as f32, v1.y as f32, v1.z as f32],
            material,
            p2: [v2.x as f32, v2.y as f32, v2.z as f32],
            _padding: 0,
            n0: vec3_to_array(n0.normalize(), 0.0),
            n1: vec3_to_array(n1.normalize(), 0.0),
            n2: vec3_to_array(n2.normalize(), 0.0),
            uv01: [uv0.0, uv0.1, uv1.0, uv1.1],
            uv2: [uv2.0, uv2.1, 0.0, 0.0],
        };
        let (bounds_min, bounds_max) = triangle_bounds(v0, v1, v2);
        out.push(build_primitive(primitive, bounds_min, bounds_max));
    }
}

fn sphere_primitive(sphere: &Sphere, material: u32) -> BuildPrimitive {
    let c = sphere.center;
    let r = sphere.radius;
    let primitive = GpuPrimitive {
        p0: [c.x as f32, c.y as f32, c.z as f32],
        kind: PRIMITIVE_SPHERE,
        p1: [r as f32, 0.0, 0.0],
        material,
        ..GpuPrimitive::zeroed()
    };
    build_primitive(
        primitive,
        Vec3::new(c.x - r, c.y - r, c.z - r),
        Vec3::new(c.x + r, c.y + r, c.z + r),
    )
}

/// Packs every mesh and sphere into one primitive list with a single global BVH over all
/// of it. Each mesh and sphere gets one entry in the material table.
pub fn build_geometry(meshes: &[Mesh], spheres: &[Sphere]) -> GpuGeometry {
    let mut materials = Vec::with_capacity(meshes.len() + spheres.len());
    let mut primitives = Vec::new();
    let mut textures: Vec<Arc<TextureImage>> = Vec::new();

    for mesh in meshes {
        let material = materials.len() as u32;
        let mut gpu_material = material_to_gpu(&mesh.material);
        if let Some(texture) = &mesh.base_color_texture {
            let layer = match textures.iter().position(|t| Arc::ptr_eq(t, texture)) {
                Some(layer) => layer,
                None => {
                    textures.push(texture.clone());
                    textures.len() - 1
                }
            };
            gpu_material.params[3] = layer as f32;
        }
        materials.push(gpu_material);
        mesh_primitives(mesh, material, &mut primitives);
    }
    for sphere in spheres {
        let material = materials.len() as u32;
        materials.push(material_to_gpu(&sphere.material));
        primitives.push(sphere_primitive(sphere, material));
    }

    if primitives.is_empty() {
        return GpuGeometry {
            primitives: Vec::new(),
            bvh_nodes: Vec::new(),
            materials,
            textures,
        };
    }

    let mut indices: Vec<usize> = (0..primitives.len()).collect();
    let mut nodes = Vec::new();
    let mut ordered = Vec::with_capacity(primitives.len());
    build_bvh_nodes(
        &primitives,
        &mut indices,
        0,
        primitives.len(),
        &mut nodes,
        &mut ordered,
    );

    GpuGeometry {
        primitives: ordered,
        bvh_nodes: nodes,
        materials,
        textures,
    }
}

pub fn camera_frame(camera: &Camera) -> (Vec3, Vec3, Vec3) {
    let aspect_ratio = camera.width / camera.height;
    let theta = camera.fov.to_radians();
    let half_height = (theta / 2.0).tan();
    let half_width = aspect_ratio * half_height;

    let w = (-camera.look_direction).normalize();
    let u = camera.up.cross(&w).normalize();
    let v = w.cross(&u);

    let lower_left_corner = camera.position - u * half_width - v * half_height + w;
    let horizontal = u * (2.0 * half_width);
    let vertical = v * (2.0 * half_height);

    (lower_left_corner, horizontal, vertical)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(offset: Vec3, material: Material) -> Mesh {
        let vertices = vec![
            offset,
            offset + Vec3::new(1.0, 0.0, 0.0),
            offset + Vec3::new(1.0, 1.0, 0.0),
            offset + Vec3::new(0.0, 1.0, 0.0),
        ];
        Mesh::new(
            vertices,
            vec![0, 1, 2, 0, 2, 3],
            Vec::new(),
            Vec::new(),
            material,
        )
    }

    /// Triangles of every mesh plus every sphere, with one material entry each.
    #[test]
    fn geometry_combines_meshes_and_spheres() {
        let red = Material::new(Vec3::new(1.0, 0.0, 0.0), 0.5);
        let green = Material::new_metallic(Vec3::new(0.0, 1.0, 0.0), 0.1);
        let meshes = [
            quad(Vec3::new(0.0, 0.0, 0.0), red),
            quad(Vec3::new(10.0, 0.0, 0.0), green),
        ];
        let glass = Material::new_dielectric(Vec3::new(1.0, 1.0, 1.0), 0.0);
        let spheres = [Sphere::new(Vec3::new(0.0, 5.0, 0.0), 2.0, glass)];

        let geometry = build_geometry(&meshes, &spheres);

        assert_eq!(geometry.primitives.len(), 5);
        assert_eq!(geometry.materials.len(), 3);
        assert_eq!(geometry.materials[0], material_to_gpu(&red));
        assert_eq!(geometry.materials[1].params[2], 1.0, "metallic tag");
        assert_eq!(geometry.materials[2].params[2], 2.0, "dielectric tag");

        let count = |kind, material| {
            geometry
                .primitives
                .iter()
                .filter(|p| p.kind == kind && p.material == material)
                .count()
        };
        assert_eq!(count(PRIMITIVE_TRIANGLE, 0), 2);
        assert_eq!(count(PRIMITIVE_TRIANGLE, 1), 2);
        assert_eq!(count(PRIMITIVE_SPHERE, 2), 1);

        let sphere = geometry
            .primitives
            .iter()
            .find(|p| p.kind == PRIMITIVE_SPHERE)
            .unwrap();
        assert_eq!(sphere.p0, [0.0, 5.0, 0.0]);
        assert_eq!(sphere.p1[0], 2.0);
    }

    /// The root bounds enclose everything, and the leaves partition the primitives.
    #[test]
    fn bvh_is_global_and_covers_every_primitive() {
        let material = Material::new(Vec3::new(1.0, 1.0, 1.0), 0.5);
        let meshes: Vec<Mesh> = (0..6)
            .map(|i| quad(Vec3::new(i as f64 * 3.0, 0.0, 0.0), material))
            .collect();
        let spheres: Vec<Sphere> = (0..4)
            .map(|i| Sphere::new(Vec3::new(i as f64 * 3.0, 4.0, 0.0), 1.0, material))
            .collect();

        let geometry = build_geometry(&meshes, &spheres);
        assert_eq!(geometry.primitives.len(), 12 + 4);

        let mut covered = vec![0; geometry.primitives.len()];
        for node in geometry.bvh_nodes.iter().filter(|n| n.prim_count > 0) {
            for i in node.left_first..node.left_first + node.prim_count {
                covered[i as usize] += 1;
            }
        }
        assert!(
            covered.iter().all(|&c| c == 1),
            "each primitive in one leaf"
        );

        let root = &geometry.bvh_nodes[0];
        for p in &geometry.primitives {
            let (lo, hi) = match p.kind {
                PRIMITIVE_SPHERE => {
                    let r = p.p1[0];
                    (
                        [p.p0[0] - r, p.p0[1] - r, p.p0[2] - r],
                        [p.p0[0] + r, p.p0[1] + r, p.p0[2] + r],
                    )
                }
                _ => {
                    let axis = |a: usize| {
                        let v = [p.p0[a], p.p1[a], p.p2[a]];
                        (
                            v.iter().cloned().fold(f32::INFINITY, f32::min),
                            v.iter().cloned().fold(f32::NEG_INFINITY, f32::max),
                        )
                    };
                    (
                        [axis(0).0, axis(1).0, axis(2).0],
                        [axis(0).1, axis(1).1, axis(2).1],
                    )
                }
            };
            for a in 0..3 {
                assert!(root.bounds_min[a] <= lo[a] && root.bounds_max[a] >= hi[a]);
            }
        }
    }

    #[test]
    fn empty_scene_has_no_bvh() {
        let geometry = build_geometry(&[], &[]);
        assert!(geometry.primitives.is_empty() && geometry.bvh_nodes.is_empty());
    }
}
