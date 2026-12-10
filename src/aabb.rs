use crate::vec3::Vec3;

/// Axis-aligned bounding box. A box with `min[a] > max[a]` on any axis is empty;
/// [`Aabb::EMPTY`] is the identity for [`Aabb::union`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Default for Aabb {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Aabb {
    /// Contains nothing. `EMPTY.union(b) == b`.
    pub const EMPTY: Aabb = Aabb {
        min: Vec3 { x: f64::INFINITY, y: f64::INFINITY, z: f64::INFINITY },
        max: Vec3 { x: f64::NEG_INFINITY, y: f64::NEG_INFINITY, z: f64::NEG_INFINITY },
    };

    pub fn new(min: Vec3, max: Vec3) -> Self {
        Aabb { min, max }
    }

    /// A degenerate box containing only `p`.
    pub fn from_point(p: Vec3) -> Self {
        Aabb { min: p, max: p }
    }

    /// Smallest box containing all `points` ([`Aabb::EMPTY`] if there are none).
    pub fn from_points(points: impl IntoIterator<Item = Vec3>) -> Self {
        points.into_iter().collect()
    }

    // --- Combining ---

    pub fn union(self, other: Aabb) -> Aabb {
        Aabb { min: self.min.min(other.min), max: self.max.max(other.max) }
    }

    pub fn union_point(self, p: Vec3) -> Aabb {
        Aabb { min: self.min.min(p), max: self.max.max(p) }
    }

    /// In-place [`union`](Aabb::union).
    pub fn grow(&mut self, other: Aabb) {
        *self = self.union(other);
    }

    /// In-place [`union_point`](Aabb::union_point).
    pub fn grow_point(&mut self, p: Vec3) {
        *self = self.union_point(p);
    }

    /// Overlap of both boxes; empty if they don't overlap.
    pub fn intersection(self, other: Aabb) -> Aabb {
        Aabb { min: self.min.max(other.min), max: self.max.min(other.max) }
    }

    // --- Queries ---

    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y || self.min.z > self.max.z
    }

    /// True if `p` lies inside or on the boundary.
    pub fn contains(&self, p: Vec3) -> bool {
        (0..3).all(|a| p[a] >= self.min[a] && p[a] <= self.max[a])
    }

    /// True if the boxes share any point (touching faces count).
    pub fn overlaps(&self, other: &Aabb) -> bool {
        (0..3).all(|a| self.min[a] <= other.max[a] && self.max[a] >= other.min[a])
    }

    /// `max - min`.
    pub fn diagonal(&self) -> Vec3 {
        self.max - self.min
    }

    /// Size along `axis`.
    pub fn extent(&self, axis: usize) -> f64 {
        self.max[axis] - self.min[axis]
    }

    pub fn centroid(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    /// Surface area; 0 for an empty box.
    pub fn surface_area(&self) -> f64 {
        if self.is_empty() {
            return 0.0;
        }
        let d = self.diagonal();
        2.0 * (d.x * d.y + d.y * d.z + d.z * d.x)
    }

    /// Volume; 0 for an empty box.
    pub fn volume(&self) -> f64 {
        if self.is_empty() {
            return 0.0;
        }
        let d = self.diagonal();
        d.x * d.y * d.z
    }

    /// Axis (0 = x, 1 = y, 2 = z) along which the box is longest. Ties go to the lower axis.
    pub fn max_extent_axis(&self) -> usize {
        let d = self.diagonal();
        if d.x >= d.y && d.x >= d.z {
            0
        } else if d.y >= d.z {
            1
        } else {
            2
        }
    }

    /// Position of `p` relative to the box: 0 at `min`, 1 at `max`, per axis. Axes where the
    /// box is flat give 0.
    pub fn offset(&self, p: Vec3) -> Vec3 {
        let mut o = p - self.min;
        for a in 0..3 {
            let e = self.extent(a);
            o[a] = if e > 0.0 { o[a] / e } else { 0.0 };
        }
        o
    }

    // --- kd-tree ---

    /// Splits the box at the plane `axis = pos` into (below, above). `pos` is not clamped,
    /// so a plane outside the box gives one empty half.
    pub fn split(self, axis: usize, pos: f64) -> (Aabb, Aabb) {
        let mut below = self;
        let mut above = self;
        below.max[axis] = pos;
        above.min[axis] = pos;
        (below, above)
    }

    // --- Ray ---

    /// Slab test, same as `aabb_entry_distance` in `shaders/accel/common.wgsl`. Takes the
    /// reciprocal ray direction. Returns the parametric (entry, exit) distances clipped to
    /// `[0, t_max]`, or `None` on a miss.
    pub fn ray_intersect(&self, origin: Vec3, inv_dir: Vec3, t_max: f64) -> Option<(f64, f64)> {
        let mut t0: f64 = 0.0;
        let mut t1 = t_max;
        for a in 0..3 {
            let near = (self.min[a] - origin[a]) * inv_dir[a];
            let far = (self.max[a] - origin[a]) * inv_dir[a];
            // f64::min/max drop NaN (0 * inf when the origin lies on a slab plane of an
            // axis-parallel ray), so such slabs don't reject the hit.
            t0 = t0.max(near.min(far));
            t1 = t1.min(near.max(far));
            if t0 > t1 {
                return None;
            }
        }
        Some((t0, t1))
    }
}

impl FromIterator<Aabb> for Aabb {
    fn from_iter<I: IntoIterator<Item = Aabb>>(iter: I) -> Self {
        iter.into_iter().fold(Aabb::EMPTY, Aabb::union)
    }
}

impl FromIterator<Vec3> for Aabb {
    fn from_iter<I: IntoIterator<Item = Vec3>>(iter: I) -> Self {
        iter.into_iter().fold(Aabb::EMPTY, Aabb::union_point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn unit() -> Aabb {
        Aabb::new(v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0))
    }

    #[test]
    fn empty_is_union_identity() {
        assert!(Aabb::EMPTY.is_empty());
        assert_eq!(Aabb::EMPTY.union(unit()), unit());
        assert_eq!(unit().union(Aabb::EMPTY), unit());
        assert_eq!(Aabb::EMPTY.surface_area(), 0.0);
        assert_eq!(Aabb::EMPTY.volume(), 0.0);
    }

    #[test]
    fn collect() {
        let b: Aabb = [v(1.0, -2.0, 3.0), v(-1.0, 2.0, 0.0)].into_iter().collect();
        assert_eq!(b, Aabb::new(v(-1.0, -2.0, 0.0), v(1.0, 2.0, 3.0)));
        let u: Aabb = [Aabb::from_point(v(0.0, 0.0, 0.0)), Aabb::from_point(v(1.0, 1.0, 1.0))]
            .into_iter()
            .collect();
        assert_eq!(u, unit());
    }

    #[test]
    fn measures() {
        let b = Aabb::new(v(0.0, 0.0, 0.0), v(1.0, 2.0, 3.0));
        assert_eq!(b.surface_area(), 2.0 * (2.0 + 6.0 + 3.0));
        assert_eq!(b.volume(), 6.0);
        assert_eq!(b.max_extent_axis(), 2);
        assert_eq!(b.centroid(), v(0.5, 1.0, 1.5));
        assert_eq!(b.offset(v(0.5, 1.0, 3.0)), v(0.5, 0.5, 1.0));
    }

    #[test]
    fn split_halves_reunite() {
        let (lo, hi) = unit().split(1, 0.25);
        assert_eq!(lo.max.y, 0.25);
        assert_eq!(hi.min.y, 0.25);
        assert_eq!(lo.union(hi), unit());
        let (_, outside) = unit().split(0, 2.0);
        assert!(outside.is_empty());
    }

    #[test]
    fn contains_and_overlaps() {
        let b = unit();
        assert!(b.contains(v(1.0, 0.0, 0.5)));
        assert!(!b.contains(v(1.01, 0.5, 0.5)));
        let touching = Aabb::new(v(1.0, 0.0, 0.0), v(2.0, 1.0, 1.0));
        let apart = Aabb::new(v(1.5, 0.0, 0.0), v(2.0, 1.0, 1.0));
        assert!(b.overlaps(&touching));
        assert!(!b.overlaps(&apart));
        assert!(b.intersection(apart).is_empty());
        assert_eq!(b.intersection(touching).volume(), 0.0);
    }

    #[test]
    fn ray() {
        let b = unit();
        let inv = |d: Vec3| v(1.0 / d.x, 1.0 / d.y, 1.0 / d.z);

        let hit = b.ray_intersect(v(-1.0, 0.5, 0.5), inv(v(1.0, 0.0, 0.0)), f64::INFINITY);
        assert_eq!(hit, Some((1.0, 2.0)));

        let miss = b.ray_intersect(v(-1.0, 2.0, 0.5), inv(v(1.0, 0.0, 0.0)), f64::INFINITY);
        assert_eq!(miss, None);

        // Too far away for t_max.
        assert_eq!(b.ray_intersect(v(-1.0, 0.5, 0.5), inv(v(1.0, 0.0, 0.0)), 0.5), None);

        // Origin inside: entry clamps to 0.
        let inside = b.ray_intersect(v(0.5, 0.5, 0.5), inv(v(0.0, 0.0, -1.0)), f64::INFINITY);
        assert_eq!(inside, Some((0.0, 0.5)));
    }
}
