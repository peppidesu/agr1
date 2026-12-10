//! Binary BVH with a binned Surface Area Heuristic build. Traversed by
//! `shaders/accel/bvh.wgsl`.

use std::cmp::Ordering;

use bytemuck::{Pod, Zeroable};

use super::{AccelData, BuildPrimitive};
use crate::gpu_scene::{GpuPrimitive, vec3_to_array};
use crate::vec3::Vec3;

/// Must match `BvhNode` in `shaders/accel/bvh.wgsl`.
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

/// Builds the BVH. `info[0]` is the node count; the root is node 0.
pub fn build(primitives: &[BuildPrimitive]) -> AccelData {
    let (ordered, nodes) = build_nodes(primitives);
    AccelData {
        primitives: ordered,
        info: [nodes.len() as u32, 0, 0, 0],
        data: bytemuck::cast_slice(&nodes).to_vec(),
    }
}

/// The primitives in leaf order and the nodes, root first.
pub fn build_nodes(primitives: &[BuildPrimitive]) -> (Vec<GpuPrimitive>, Vec<GpuBvhNode>) {
    let mut nodes = Vec::new();
    let mut ordered = Vec::with_capacity(primitives.len());
    if primitives.is_empty() {
        return (ordered, nodes);
    }
    let mut indices: Vec<usize> = (0..primitives.len()).collect();
    build_bvh_nodes(
        primitives,
        &mut indices,
        0,
        primitives.len(),
        &mut nodes,
        &mut ordered,
    );
    (ordered, nodes)
}
