use crate::vec3::Vec3;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaterialType {
    Diffuse = 0,
    Metallic = 1,
    Dielectric = 2,
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Material {
    pub color: Vec3,
    pub roughness: f64,
    pub material_type: MaterialType,
    pub metallic: f64, // 0.0 = diffuse, 1.0 = fully metallic
    /// Radiance emitted by the surface (linear RGB, can exceed 1.0). Black = not a light.
    pub emissive: Vec3,
}

#[allow(dead_code)]
impl Material {
    /// The same material, emitting `emissive` radiance.
    pub fn with_emissive(mut self, emissive: Vec3) -> Self {
        self.emissive = emissive;
        self
    }

    pub fn new(color: Vec3, roughness: f64) -> Self {
        Material {
            color,
            roughness,
            material_type: MaterialType::Diffuse,
            metallic: 0.0,
            emissive: Vec3::new(0.0, 0.0, 0.0),
        }
    }

    pub fn new_metallic(color: Vec3, roughness: f64) -> Self {
        Material {
            color,
            roughness,
            material_type: MaterialType::Metallic,
            metallic: 1.0,
            emissive: Vec3::new(0.0, 0.0, 0.0),
        }
    }

    pub fn new_dielectric(color: Vec3, roughness: f64) -> Self {
        Material {
            color,
            roughness,
            material_type: MaterialType::Dielectric,
            metallic: 0.0,
            emissive: Vec3::new(0.0, 0.0, 0.0),
        }
    }

    pub fn new_mixed(color: Vec3, roughness: f64, metallic: f64) -> Self {
        let material_type = if metallic > 0.5 {
            MaterialType::Metallic
        } else {
            MaterialType::Diffuse
        };
        Material {
            color,
            roughness,
            material_type,
            metallic: metallic.clamp(0.0, 1.0),
            emissive: Vec3::new(0.0, 0.0, 0.0),
        }
    }
}
