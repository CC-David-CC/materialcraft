//! The 3D view's renderer: one ray per pixel (plus 2×2 supersampling when idle) against the
//! scene mesh's BVH, the material's maps sampled with tiling, then metallic/roughness GGX shading
//! under image-based light (SH diffuse, prefiltered specular, an analytic environment BRDF),
//! exposure and ACES tone mapping. The height output displaces real geometry ([`Scene::with_relief`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

mod ground;
mod layer_maps;

pub use layer_maps::LayerMaps;
mod path_pass;

pub use ground::Ground;
pub use path_pass::PathPass;

use crate::{Displacement, Light, Look, Relief};
use craft_texture::{Image, linear_to_srgb};
use materialcraft_geom::camera::RayCaster;
use materialcraft_geom::glam::{Vec2, Vec3};
use materialcraft_geom::view::{Background, ColorSpace, DiagnosticMode, MeshInfo, Shader, View3d, ViewChannels};
use materialcraft_geom::{Bvh, Mesh, OrbitCamera};
use rayon::prelude::*;

use crate::ibl::{self, EnvImage};
use crate::relief_mesh::{ReliefMesh, subdivision_factor};

mod output;
mod surface;
mod transmission;

pub(crate) use output::Output;
use surface::{SpecularLobe, Surface, orient_bitangent};

/// The material's maps (any may be missing: defaults are mid gray, flat, rough 0.5, dielectric).
#[derive(Clone, Default)]
pub struct Maps {
    pub base_color: Option<Image>,
    pub normal: Option<Image>,
    pub roughness: Option<Image>,
    pub metallic: Option<Image>,
    pub height: Option<Image>,
    pub ao: Option<Image>,
    pub emissive: Option<Image>,
    pub opacity: Option<Image>,
    pub scattering: Option<Image>,
    pub scattering_color: Option<Image>,
    pub layers: Vec<(materialcraft_core::MaterialChannel, Image)>,
}

impl Maps {
    /// Maps from `(usage id, image)` pairs (`baseColor`, `normal`, …).
    pub fn from_usages<'a>(items: impl IntoIterator<Item = (&'a str, &'a Image)>) -> Maps {
        let mut m = Maps::default();
        for (usage, img) in items {
            use materialcraft_core::MaterialChannel;
            let Some(channel) = MaterialChannel::from_usage(usage) else { continue };

            let slot = match channel {
                MaterialChannel::BaseColor => &mut m.base_color,
                MaterialChannel::Normal => &mut m.normal,
                MaterialChannel::Roughness => &mut m.roughness,
                MaterialChannel::Metallic => &mut m.metallic,
                MaterialChannel::Height => &mut m.height,
                MaterialChannel::AmbientOcclusion => &mut m.ao,
                MaterialChannel::Emissive => &mut m.emissive,
                MaterialChannel::Opacity => &mut m.opacity,
                MaterialChannel::Scattering => &mut m.scattering,
                MaterialChannel::ScatteringColor => &mut m.scattering_color,
                extra => {
                    if !m.layers.iter().any(|(channel, _)| *channel == extra) {
                        m.layers.push((extra, img.clone()));
                    }
                    continue;
                }
            };
            if slot.is_none() {
                *slot = Some(img.clone());
            }
        }
        m
    }
}

/// A mesh ready for ray casts.
pub struct Scene {
    pub mesh: Arc<Mesh>,
    pub bvh: Arc<Bvh>,
    /// Axis-aligned bounds of the prepared mesh, including any displacement.
    pub bounds: (Vec3, Vec3),
    pub radius: f32,
    /// Center of the mesh bounds (the camera orbits it).
    pub center: Vec3,
    /// Height of the mesh's lowest point, where a ground plane goes.
    pub floor: f32,
    /// The subdivided mesh, spots and tree layout of this scene's last relief, kept while only the height changes
    relief_mesh: Mutex<Option<Arc<ReliefMesh>>>,
    /// A relief raised on the device ([`Scene::with_height_on_device`]): its vertices and tree live
    /// there, while `mesh` and `bvh` are the unraised subdivided mesh and its tree, and `bounds`
    /// are those of the raised mesh. [`Scene::on_host`] gives the raised mesh and tree.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) on_device: Option<crate::gpu_viewport::relief::DeviceRelief>,
}

// Keep camera and displacement scales nonzero for point-sized bounds
const MIN_SCENE_RADIUS: f32 = 1e-3;

impl Scene {
    pub fn new(mesh: Mesh) -> Scene {
        Self::from_shared(Arc::new(mesh))
    }

    /// Share the imported mesh unless missing vertex attributes need to be generated.
    pub fn from_shared(mesh: Arc<Mesh>) -> Scene {
        Self::prepared(mesh, Bvh::new)
    }

    /// [`Scene::from_shared`] with the tree `tree` gives for the mesh
    fn prepared(mut mesh: Arc<Mesh>, tree: impl FnOnce(&Mesh) -> Bvh) -> Scene {
        if mesh.normals.len() != mesh.positions.len() {
            Arc::make_mut(&mut mesh).compute_normals();
        }
        if mesh.tangents.len() != mesh.positions.len() {
            Arc::make_mut(&mut mesh).compute_tangents();
        }

        let bvh = tree(&mesh);
        let (lo, hi) = mesh.bounds();
        let center = (lo + hi) * 0.5;
        let radius = ((hi - lo).length() * 0.5).max(MIN_SCENE_RADIUS);

        Scene {
            mesh,
            bvh: Arc::new(bvh),
            bounds: (lo, hi),
            radius,
            center,
            floor: lo.y,
            relief_mesh: Mutex::default(),
            #[cfg(not(target_arch = "wasm32"))]
            on_device: None,
        }
    }

    /// A built-in scene (`rounded_cube`, `sphere`, …); unknown ids give the rounded cube.
    pub fn builtin(id: &str) -> Scene {
        Scene::new(builtin_mesh(id))
    }

    /// `base` subdivided and moved along its normals by `depth × (height − level)`; vertices at one spot move together so it stays closed.
    pub fn displaced(base: &Mesh, height: &Image, displacement: &Displacement) -> Scene {
        // The subdivision scratch is released before tangent and BVH construction
        let mesh = ReliefMesh::new(base, subdivision_factor(base, displacement.max_triangles)).into_raised(height, displacement);
        Scene::new(mesh)
    }

    /// The scene the 3D view shows for `maps`: displaced by the height output repeated `repeats` times along U and V, or `None` when nothing moves.
    pub fn with_relief(&self, maps: &Maps, relief: Relief, repeats: [f32; 2], max_triangles: usize) -> Option<Scene> {
        self.with_height(maps.height.as_ref()?, maps.normal.is_some(), relief, repeats, max_triangles)
    }

    pub(crate) fn with_height(&self, height: &Image, uses_normal_map: bool, relief: Relief, repeats: [f32; 2], max_triangles: usize) -> Option<Scene> {
        let displacement = self.displacement(uses_normal_map, relief, repeats, max_triangles)?;
        Some(Scene::displaced(&self.mesh, height, &displacement))
    }

    /// [`Scene::with_height`] for a height that keeps changing (the interactive view): the
    /// subdivided mesh, its spots and its tree's layout are built for the first height and kept
    /// for the next ones, whose trees are refitted instead of built
    pub(crate) fn with_changing_height(&self, height: &Image, uses_normal_map: bool, relief: Relief, repeats: [f32; 2], max_triangles: usize) -> Option<Scene> {
        let displacement = self.displacement(uses_normal_map, relief, repeats, max_triangles)?;
        let relief_mesh = self.relief_mesh(max_triangles, true);
        Some(Self::raise_from_relief(&relief_mesh, height, &displacement))
    }

    /// Reconstruct a displayed device relief without replacing or restoring the interactive cache.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn with_snapshot_height(&self, height: &Image, uses_normal_map: bool, relief: Relief, repeats: [f32; 2], max_triangles: usize) -> Option<Scene> {
        let displacement = self.displacement(uses_normal_map, relief, repeats, max_triangles)?;
        let relief_mesh = self.relief_mesh(max_triangles, false);
        Some(Self::raise_from_relief(&relief_mesh, height, &displacement))
    }

    fn raise_from_relief(relief_mesh: &ReliefMesh, height: &Image, displacement: &Displacement) -> Scene {
        let raised = relief_mesh.raise(height, displacement);
        Scene::prepared(Arc::new(raised), |mesh| relief_mesh.tree(mesh))
    }

    /// Release the subdivided mesh kept for the next height edit, once the view no longer raises this scene
    pub fn release_relief(&self) {
        *self.relief_mesh.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Whether this scene keeps a subdivided mesh for the next height edit
    #[cfg(any(test, feature = "test-support"))]
    pub fn keeps_relief(&self) -> bool {
        self.relief_mesh.lock().unwrap_or_else(PoisonError::into_inner).is_some()
    }

    /// [`Scene::with_changing_height`] raised on the device from a resident height: the height is
    /// reduced, the mesh raised and shaded and its tree refitted there, and only the raised bounds
    /// (32 bytes) come back. `None` where the device cannot (the height is not resident, or its
    /// reduction would differ from the host's); the caller then raises it on the host
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn with_height_on_device(
        self: &Arc<Self>,
        height: &materialcraft_nodes::atomic::MaterialImage,
        uses_normal_map: bool,
        relief: Relief,
        repeats: [f32; 2],
        max_triangles: usize,
    ) -> Option<Scene> {
        let displacement = self.displacement(uses_normal_map, relief, repeats, max_triangles)?;
        let relief_mesh = self.relief_mesh(max_triangles, true);
        let recipe = crate::gpu_viewport::relief::ReliefRecipe { base: self.clone(), uses_normal_map, relief, repeats, max_triangles };
        let (on_device, (lo, hi), unraised) = crate::gpu_viewport::relief::raise(&relief_mesh, height, &displacement, recipe)?;
        let center = (lo + hi) * 0.5;
        let radius = ((hi - lo).length() * 0.5).max(MIN_SCENE_RADIUS);

        Some(Scene {
            mesh: relief_mesh.mesh.clone(),
            bvh: unraised,
            bounds: (lo, hi),
            radius,
            center,
            floor: lo.y,
            relief_mesh: Mutex::default(),
            on_device: Some(on_device),
        })
    }

    /// Whether this is a relief raised on the device, whose `mesh` and `bvh` are unraised;
    /// [`Scene::on_host`] gives the raised ones
    pub fn raised_on_device(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.on_device.is_some();
        #[cfg(target_arch = "wasm32")]
        false
    }

    /// This scene with its raised mesh and tree on the host: the scene itself, or for a relief
    /// raised on the device (`Scene::with_height_on_device`) the same relief raised on the host
    /// from the same reduced height, built on the first call (it reads the reduced height back and
    /// waits for the device). `None` when that read fails
    pub fn on_host(self: &Arc<Self>) -> Option<Arc<Scene>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(on_device) = &self.on_device {
            return on_device.host();
        }

        Some(self.clone())
    }

    /// [`Scene::on_host`] without waiting: `None` while the host copy of a relief raised on the
    /// device is not built yet, or could not be read
    pub fn on_host_if_built(self: &Arc<Self>) -> Option<Arc<Scene>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(on_device) = &self.on_device {
            return on_device.built_host().flatten();
        }

        Some(self.clone())
    }

    /// Whether this is a relief raised on the device whose host copy was never built:
    /// [`Scene::on_host`] would read the height back and raise it
    pub fn host_copy_pending(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.on_device.as_ref().is_some_and(|on_device| on_device.built_host().is_none());
        #[cfg(target_arch = "wasm32")]
        false
    }

    /// Whether this is a relief raised on the device whose host copy could not be read back:
    /// [`Scene::on_host`] gives `None` for good, so it has to be raised again on the host
    pub fn host_copy_failed(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.on_device.as_ref().is_some_and(|on_device| matches!(on_device.built_host(), Some(None)));
        #[cfg(target_arch = "wasm32")]
        false
    }

    fn displacement(&self, uses_normal_map: bool, relief: Relief, repeats: [f32; 2], max_triangles: usize) -> Option<Displacement> {
        if !(relief.depth.is_finite() && relief.depth > 0.0) {
            return None;
        }

        // Without a normal map the displaced surface's own normals show the relief
        Some(Displacement { depth: relief.depth * self.radius, level: relief.level, repeats, max_triangles, shade_relief: !uses_normal_map })
    }

    /// Reuse the subdivided mesh at this level, retaining a new one only for the interactive view.
    fn relief_mesh(&self, max_triangles: usize, retain: bool) -> Arc<ReliefMesh> {
        let factor = subdivision_factor(&self.mesh, max_triangles);
        let mut kept = self.relief_mesh.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(relief_mesh) = kept.as_ref().filter(|relief_mesh| relief_mesh.factor == factor) {
            return relief_mesh.clone();
        }

        // A delayed snapshot may refer to a different level or a relief that has since been switched off
        if !retain {
            drop(kept);
            return Arc::new(ReliefMesh::new(&self.mesh, factor));
        }

        // Release the other level before building this one
        *kept = None;
        let relief_mesh = Arc::new(ReliefMesh::new(&self.mesh, factor));
        *kept = Some(relief_mesh.clone());
        relief_mesh
    }
}

/// Ceiling for relief subdivision. A denser source mesh keeps its original triangles
pub const MAX_RELIEF_TRIANGLES: usize = 1_000_000;
/// Triangle budget of the interactive 3D view at tessellation factor 4
pub const VIEW_TRIANGLES: usize = MAX_RELIEF_TRIANGLES / 2;

/// A built-in mesh by id; unknown ids give the rounded cube.
pub fn builtin_mesh(id: &str) -> Mesh {
    let mut m = materialcraft_geom::primitives::builtin(id).unwrap_or_else(|| materialcraft_geom::primitives::rounded_box(Vec3::ONE, 0.15));
    if id == "sphere" {
        // The texture wraps twice around, so texels are square at the equator
        m.uvs.iter_mut().for_each(|uv| uv.x *= 2.0);
    }

    m
}

/// Prefiltered environment lighting.
pub struct Lighting {
    pub name: String,
    /// The original panorama for the visible sky; specular prefiltering uses a smaller copy
    pub panorama: Option<EnvImage>,
    pub specular: Vec<EnvImage>,
    pub sh: [[f32; 3]; 9],
}

impl Lighting {
    pub fn new(id: &str) -> Lighting {
        const LIGHTING_WIDTH: u32 = 256;

        let panorama = ibl::panorama(id);

        // Retain the full sky while integrating lighting at a lower resolution
        let env = panorama.as_ref().map_or_else(|| ibl::environment(ibl::by_id(id), LIGHTING_WIDTH), |photo| photo.half().half());
        Lighting { name: id.into(), panorama, specular: ibl::prefilter(&env, 6), sh: ibl::sh9(&env) }
    }

    fn diffuse(&self, n: Vec3) -> Vec3 {
        let b = ibl::sh_basis(n);
        let mut c = Vec3::ZERO;
        for k in 0..9 {
            c += Vec3::from(self.sh[k]) * b[k];
        }
        c.max(Vec3::ZERO)
    }

    fn specular(&self, r: Vec3, rough: f32) -> Vec3 {
        let levels = self.specular.len();
        if levels == 0 {
            return Vec3::ZERO;
        }

        let l = rough.clamp(0.0, 1.0) * (levels - 1) as f32;
        let i = (l.floor() as usize).min(levels - 1);
        let j = (i + 1).min(levels - 1);
        let uv = ibl::uv_of(r);
        let (a, b) = (self.specular[i].sample_uv(uv), self.specular[j].sample_uv(uv));
        a.lerp(b, l - i as f32)
    }
}

/// Camera and look.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Degrees.
    pub yaw: f32,
    pub pitch: f32,
    /// In scene radii.
    pub distance: f32,
    /// Orbit target offset from the scene center, in scene radii (the caller bounds it).
    pub target: [f32; 3],
    pub tiling: f32,
    /// Further UV repeats along U and V
    pub uv_scale: [f32; 2],
    /// Stops.
    pub exposure: f32,
    /// Degrees.
    pub env_rotation: f32,
    /// Interpret the green channel as DirectX (-Y) instead of OpenGL (+Y).
    pub normal_y_flip: bool,
    /// Rays per pixel, 1 to [`MAX_SUPERSAMPLE`]: a square count in a grid, any other count spread
    /// over the pixel along a Hammersley set.
    pub supersample: u32,
    /// How strongly ambient occlusion (the material's map and the traced rays) darkens, 0 to 1.
    pub ao_opacity: f32,
    /// Ray-traced ambient occlusion rays per sample (0 = off): darkens the crevices of a
    /// displaced scene.
    pub ao_rays: u32,
    /// Strength of a shadow-casting key light from the camera's upper left (0 = off).
    pub key_light: f32,
    /// See through the surface where the material's alpha (the opacity output, else the base
    /// color's alpha channel) is below one: what lies behind, back faces included, shows through.
    pub transparency: bool,
    /// Show the material's alpha channel on the mesh, unlit (white = opaque, black = clear).
    pub alpha_view: bool,
    /// Vertical field of view, degrees
    pub fov: f32,
    /// Parallel projection instead of perspective
    pub ortho: bool,
    /// Near and far clip distances from the camera, in mesh units; `None` fits them to the scene
    pub clip: Option<[f32; 2]>,
    /// What shows behind the mesh
    pub background: Background,
    /// Linear display color of a uniform background
    pub background_color: [f32; 3],
    /// The environment lights the scene
    pub env_light: bool,
    /// Linear RGB of light that reaches every surface
    pub ambient: [f32; 3],
    pub lights: [Option<Light>; 2],
    /// What shows in place of the lit material
    pub diagnostic: DiagnosticMode,
    /// A pass of the GPU path tracer, which adds its rays to the frame's running sum; `None` renders a whole frame. The
    /// CPU renderer ignores it
    pub path: Option<PathPass>,
    /// The materials added besides the default one ([`Settings::look`]) and the mesh parts they paint
    pub materials: crate::MeshMaterials,
    /// The point lights cast shadows
    pub shadows: bool,
    /// Shadow rays toward each point light per shaded point, spread over the light's disc
    pub shadow_samples: u32,
    /// How much light a shadow takes away, 0 to 1
    pub shadow_opacity: f32,
    /// Faces that point away from the camera are not drawn
    pub backface_culling: bool,
    /// Draw the edges of the triangles only
    pub wireframe: bool,
    pub channels: ViewChannels,
    pub color_space: ColorSpace,
    pub look: Look,
    /// GPU binding assignments for extra inputs, resolved after selecting the frame's maps
    pub layer_maps: LayerMaps,
    pub ground_local_lights: bool,
    /// Depth of the parallax relief in scene radii and the height that stays on the surface
    pub relief: Relief,
    /// A ground plane under the mesh, if the view shows one
    pub ground: Option<Ground>,
}

/// Share of the light the floor sends back
pub(crate) const GROUND_ALBEDO: f32 = 0.5;
/// Occlusion rays per floor sample
pub(crate) const GROUND_RAYS: u32 = 8;
/// Where the floor starts to fade into the background and where it is gone, in scene radii from the mesh's center
pub(crate) const GROUND_FADE: [f32; 2] = [1.5, 4.0];
/// How far an occlusion ray from the floor looks for the mesh, in scene radii
pub(crate) const GROUND_REACH: f32 = 1.5;
/// Radius of a point light's disc, in scene radii: its shadows soften with the distance from what casts them
pub(crate) const LIGHT_SIZE: f32 = 0.1;

/// The share of the point light at `light` that reaches `from` past the mesh, 0 to 1: its shadow rays toward points
/// spread over the light's disc that nothing blocks. Always 1 with shadows off
fn light_open(scene: &Scene, s: &Settings, px: &Px, from: Vec3, light: Vec3) -> f32 {
    if !s.shadows {
        return 1.0;
    }

    let Some(toward) = (light - from).try_normalize() else { return 1.0 };
    let (side, up) = toward.any_orthonormal_pair();
    let rays = s.shadow_samples.max(1);
    let open = (0..rays)
        .filter(|&i| {
            let u = (ibl::hammersley(i, rays) + Vec2::new(0.5 / rays as f32, 0.0) + px.jitter).fract();
            let (r, phi) = (u.x.sqrt() * LIGHT_SIZE * scene.radius, u.y * std::f32::consts::TAU);
            let to = light + side * (r * phi.cos()) + up * (r * phi.sin()) - from;
            let distance = to.length();
            !(distance > 0.0 && scene.bvh.occluded(from, to / distance, distance))
        })
        .count();
    open as f32 / rays as f32
}

impl Default for Settings {
    fn default() -> Self {
        Settings::for_view(&View3d::default())
    }
}

/// The orbit camera for `s` around `scene`.
pub fn camera(scene: &Scene, s: &Settings) -> OrbitCamera {
    let target = scene.center + Vec3::from(s.target) * scene.radius;
    OrbitCamera {
        target: if target.is_finite() { target } else { scene.center },
        yaw: s.yaw.to_radians(),
        pitch: s.pitch.clamp(-89.0, 89.0).to_radians(),
        distance: s.distance.clamp(1.05, 50.0) * scene.radius,
        fov: if s.fov.is_finite() { s.fov.clamp(5.0, 150.0) } else { 35.0 },
        scene_radius: scene.radius,
        ortho: s.ortho,
    }
}

/// `s.target` after panning the view by (dx, dy) viewport heights: the scene follows the pointer.
/// Unbounded; non-finite parts become 0.
pub fn pan(scene: &Scene, s: &Settings, dx: f32, dy: f32) -> [f32; 3] {
    let mut cam = camera(scene, s);
    cam.pan(dx, dy);
    let t = (cam.target - scene.center) / scene.radius.max(f32::EPSILON);
    t.to_array().map(|v| if v.is_finite() { v } else { 0.0 })
}

#[inline]
fn tex(img: &Option<Image>, uv: Vec2) -> Option<[f32; 4]> {
    img.as_ref().map(|i| i.sample(uv.x, uv.y, true))
}

#[inline]
fn tex_gray(img: &Option<Image>, uv: Vec2, default: f32) -> f32 {
    img.as_ref().map_or(default, |i| i.sample_gray(uv.x, uv.y, true))
}

/// The most rays a pixel takes ([`Settings::supersample`])
pub const MAX_SUPERSAMPLE: u32 = 16;

/// Where in pixel (`x`, `y`) its ray `sample` of `samples` goes, and the seed of its noise. A square
/// count (`side` × `side`) fills a grid in rows; any other count follows a Hammersley set.
fn sample_offset(sample: u32, samples: u32, side: u32, grid: bool, x: u32, y: u32) -> (Vec2, (u32, u32)) {
    if grid {
        let (column, row) = (sample % side, sample / side);
        let offset = Vec2::new((column as f32 + 0.5) / side as f32, (row as f32 + 0.5) / side as f32);
        return (offset, (x * side + column, y * side + row));
    }

    let offset = Vec2::new((sample as f32 + 0.5) / samples as f32, sample.reverse_bits() as f32 / 4_294_967_296.0);
    (offset, (x * samples + sample, y))
}

/// An occlusion factor (1 = open) weakened by `opacity`: 0 leaves the surface as lit, 1 applies it fully
fn occlusion(factor: f32, opacity: f32) -> f32 {
    1.0 - opacity.clamp(0.0, 1.0) * (1.0 - factor)
}

/// Narkowicz's fit of the ACES filmic curve.
#[inline]
fn aces(scene_linear: f32) -> f32 {
    // Undo the 1/0.6 exposure lift in the fit so zero EV keeps the original exposure
    let x = scene_linear * 0.6;
    ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
}

/// Scene light as linear display light
fn tone_map(space: ColorSpace, value: f32) -> f32 {
    match space {
        ColorSpace::Aces => aces(value),
        ColorSpace::Srgb => value.clamp(0.0, 1.0),
    }
}

/// The scene light that [`tone_map`] turns into `display`, so a chosen background color shows as chosen
pub(crate) fn inverse_tone_map(space: ColorSpace, display: f32) -> f32 {
    let display = if display.is_finite() { display.clamp(0.0, 1.0) } else { 0.0 };
    if space == ColorSpace::Srgb {
        return display;
    }

    // The curve rises all the way, so halving the range finds the light
    let (mut low, mut high) = (0.0f32, BRIGHTEST_BACKGROUND);
    for _ in 0..INVERSE_STEPS {
        let middle = (low + high) * 0.5;
        if aces(middle) < display {
            low = middle;
        } else {
            high = middle;
        }
    }
    (low + high) * 0.5
}

/// Scene light that the filmic curve shows as white
const BRIGHTEST_BACKGROUND: f32 = 16.0;
const INVERSE_STEPS: usize = 28;

/// Karis' analytic approximation of the split-sum environment BRDF: (scale, bias) for F0.
#[inline]
fn env_brdf(roughness: f32, ndv: f32) -> (f32, f32) {
    let c0 = [-1.0, -0.0275, -0.572, 0.022];
    let c1 = [1.0, 0.0425, 1.04, -0.04];
    let r = [roughness * c0[0] + c1[0], roughness * c0[1] + c1[1], roughness * c0[2] + c1[2], roughness * c0[3] + c1[3]];
    let a004 = (r[0] * r[0]).min((-9.28 * ndv).exp2()) * r[0] + r[1];
    (a004 * -1.04 + r[2], a004 * 1.04 + r[3])
}

/// `v` turned about the vertical axis by the angle whose sine and cosine are `(s, c)`
fn rotate_y(v: Vec3, (s, c): (f32, f32)) -> Vec3 {
    Vec3::new(v.x * c + v.z * s, v.y, -v.x * s + v.z * c)
}

/// The material's alpha at `uv`: the opacity output, else the base color's alpha channel, else
/// the model's uniform opacity. `base_sample` is the base color already sampled at `uv`, if any.
fn alpha(maps: &Maps, look: &Look, uv: Vec2, base_sample: Option<[f32; 4]>) -> f32 {
    // A hard edge needs the GPU's interpolating sampler. Summing rounded bilinear
    // weights can push even a constant mask just below an equal threshold.
    let cutout = look.opacity_threshold > 0.0;
    let a = match (&maps.opacity, &maps.base_color) {
        (Some(o), _) if look.opacity_map && cutout => {
            let sample = o.sample_stored(uv.x, uv.y, true);
            if o.is_gray() { sample[0] } else { craft_texture::luminance(sample) }
        }
        (Some(o), _) if look.opacity_map => o.sample_gray(uv.x, uv.y, true),
        (_, Some(b)) if look.base_color_map && !b.is_gray() => {
            let sample = if cutout { b.sample_stored(uv.x, uv.y, true) } else { base_sample.unwrap_or_else(|| b.sample(uv.x, uv.y, true)) };
            sample[3] * look.opacity
        }
        _ => look.opacity,
    };
    if !a.is_finite() {
        return 1.0;
    }
    if cutout {
        return if a < look.opacity_threshold { 0.0 } else { 1.0 };
    }
    a.clamp(0.0, 1.0)
}

/// Surfaces that show (even faintly) along a ray before it gives up; what is left shows the background
const MAX_LAYERS: usize = 8;
/// Culled faces and the open insides of wireframe triangles a ray may pass before it gives up
const MAX_PASSES: usize = 96;
/// Steps of the parallax march through the height field
const PARALLAX_STEPS: usize = 24;
/// Half the width of a wireframe line, in pixels
const WIRE_HALF_WIDTH: f32 = 0.75;
/// Wavelengths of red, green and blue light in micrometers, for thin-film interference
const WAVELENGTHS: [f32; 3] = [0.65, 0.53, 0.46];
/// How much of the light a subsurface layer lets through from behind
const BACK_SCATTER: f32 = 0.35;
/// The share of the base's light a full coat with full darkening keeps
const DARKEST_COAT: f32 = 0.82;
/// Blinn highlight exponent of a fully glossy surface
const MAX_SHININESS: f32 = 256.0;

/// Per-pixel inputs of [`shade`] beyond the camera ray.
struct Px {
    /// Mixed frames convert lit surfaces before blending with direct colors and data
    mixed_exposure: Option<f32>,
    draw_ground: bool,
    /// Whether a hit needs a mesh material lookup, and whether its ranges support binary search.
    has_assignments: bool,
    ordered_parts: bool,
    /// Direction toward the key light.
    key: Vec3,
    /// Random rotation of the ambient occlusion ray pattern.
    jitter: Vec2,
    /// Width of a pixel at the ray's start and how much it grows per unit of distance
    footprint: [f32; 2],
    /// Original camera-ray origin before clipping or transparency passes
    ray_start: Vec3,
    /// Sine and cosine of the angle that turns a scene direction into the environment's frame
    env_turn: (f32, f32),
}

/// The fraction of `n`'s hemisphere at `p` that is open within `reach` (cosine-weighted).
fn ambient_occlusion(scene: &Scene, p: Vec3, n: Vec3, rays: u32, jitter: Vec2) -> f32 {
    let (t, b) = n.any_orthonormal_pair();
    let reach = scene.radius * 0.3;
    let open = (0..rays)
        .filter(|&i| {
            let u = (ibl::hammersley(i, rays) + jitter).fract();
            let (r, phi) = (u.x.sqrt(), u.y * std::f32::consts::TAU);
            let d = t * (r * phi.cos()) + b * (r * phi.sin()) + n * (1.0 - u.x).max(0.0).sqrt();
            !scene.bvh.occluded(p, d, reach)
        })
        .count();
    open as f32 / rays as f32
}

/// GGX specular plus Lambert diffuse from a white directional light along `l`.
fn direct(lobe: &SpecularLobe, v: Vec3, l: Vec3, diffuse: Vec3, f0: Vec3, edge: Vec3) -> Vec3 {
    let n = lobe.normal;
    let ndl = n.dot(l);
    if ndl <= 0.0 {
        return Vec3::ZERO;
    }

    let ndv = n.dot(v).max(1e-4);
    let h = (v + l).normalize_or_zero();
    let vdh = v.dot(h).max(0.0);
    let d = lobe.distribution(h);
    let k = (lobe.roughness + 1.0).powi(2) / 8.0;
    let g = ndl / (ndl * (1.0 - k) + k) * ndv / (ndv * (1.0 - k) + k);
    let f = f0 + (edge - f0) * (1.0 - vdh).powi(5);
    let spec = f * (d * g / (4.0 * ndv * ndl));
    let diff = (Vec3::ONE - f) * diffuse / std::f32::consts::PI;
    (diff + spec) * ndl
}

/// Reflectance of a surface seen straight on, from its index of refraction
fn reflectance(ior: f32) -> f32 {
    let ior = ior.max(1.0);
    ((ior - 1.0) / (ior + 1.0)).powi(2)
}

/// The tint a thin film gives reflections: light that travels through the film and back meets
/// the light reflected off its top, in or out of step depending on its wavelength
fn thin_film(ndv: f32, thickness: f32, ior: f32) -> Vec3 {
    let ior = ior.max(1.0);
    let inside = (1.0 - (1.0 - ndv * ndv) / (ior * ior)).max(0.0).sqrt();
    let path = 2.0 * ior * thickness.max(0.0) * inside;
    Vec3::from(WAVELENGTHS.map(|wavelength| 0.5 + 0.5 * (std::f32::consts::TAU * path / wavelength).cos()))
}

/// What one surface along a ray adds to the pixel
struct Shaded {
    /// Light toward the camera (or a display value, see [`Output`])
    color: Vec3,
    /// How much of `color` shows
    opacity: f32,
    /// The share of what lies behind that shows through, per channel
    pass: Vec3,
    t: f32,
}

impl Shaded {
    /// A surface that is not drawn: everything behind it shows
    fn open(t: f32) -> Shaded {
        Shaded { color: Vec3::ZERO, opacity: 0.0, pass: Vec3::ONE, t }
    }

    fn solid(color: Vec3, t: f32) -> Shaded {
        Shaded { color, opacity: 1.0, pass: Vec3::ZERO, t }
    }
}

/// Offset shadow rays from the hit to avoid intersecting the surface itself
const SURFACE_OFFSET: f32 = 2e-4;

/// Light arriving at a surface from the point lights and the key light, as (direction, color) pairs
fn arriving(scene: &Scene, s: &Settings, px: &Px, surface: &Surface, scatter: bool) -> impl Iterator<Item = (Vec3, Vec3)> + Clone {
    // A scattering slab also receives light through its rear face
    let origin = |direction| {
        if surface.face.dot(direction) > 0.0 { Some(surface.p) } else { scatter.then(|| surface.p - surface.face * (2.0 * scene.radius * SURFACE_OFFSET)) }
    };
    let [first, second] = s.lights.map(|light| {
        let light = light?;
        let position = scene.center + Vec3::from(light.position) * scene.radius;
        let direction = (position - surface.p).try_normalize()?;
        let reaching = 1.0 - s.shadow_opacity * (1.0 - light_open(scene, s, px, origin(direction)?, position));
        (reaching > 0.0).then_some((direction, Vec3::from(light.color) * reaching))
    });
    let key_light =
        (s.key_light > 0.0 && origin(px.key).is_some_and(|from| !scene.bvh.occluded(from, px.key, f32::MAX))).then_some((px.key, Vec3::splat(s.key_light)));

    [first, second, key_light].into_iter().flatten()
}

/// The physically based models: metal and dielectric base, with the coat, fuzz, subsurface,
/// thin film and transmission of the models that have them (their weights are 0 elsewhere).
/// Returns the light toward the viewer and the share of what lies behind that passes through
fn physical(scene: &Scene, light: &Lighting, s: &Settings, look: &Look, px: &Px, surface: &Surface) -> (Vec3, Vec3) {
    let Surface { n, v, base, rough, metal, ao, .. } = *surface;
    let ndv = n.dot(v).clamp(1e-4, 1.0);
    let rotated = |direction: Vec3| rotate_y(direction, px.env_turn);
    let environment = if s.env_light { 1.0 } else { 0.0 };

    // The glossy models carry their own specular color; the others derive it from the metalness
    let glossy = matches!(look.shader, Shader::SpecularGlossiness);
    let dielectric = Vec3::splat(reflectance(look.ior) * (2.0 * look.specular_level)) * look.specular_color * look.specular_weight;
    let mut f0 = if glossy { look.glossy_specular } else { dielectric.lerp(base * look.specular_weight, metal) };
    if look.thin_film_weight > 0.0 {
        f0 *= Vec3::ONE.lerp(thin_film(ndv, look.thin_film_thickness, look.thin_film_ior) * 2.0, look.thin_film_weight);
    }

    let transmitted = look.transmission_weight * (1.0 - metal);
    let scattering = base.lerp(surface.scattering_color, surface.scattering);

    // A rough diffuse surface is flatter: dimmer straight on, brighter toward its edges
    let flattening = 1.0 + look.diffuse_roughness * (0.5 * (1.0 - ndv) - 0.25);
    let diffuse = scattering * (1.0 - metal) * (1.0 - transmitted) * flattening * if glossy { 1.0 - f0.max_element() } else { 1.0 };

    // Stretched highlights: the reflection bends around the direction of the grain
    let bent = if look.anisotropy > 0.0 {
        let across = surface.bitangent.cross(v).cross(surface.bitangent);
        n.lerp(across, look.anisotropy * (rough * 5.0).min(1.0)).try_normalize().unwrap_or(n)
    } else {
        n
    };
    let reflected = (bent * (2.0 * bent.dot(v)) - v).normalize_or_zero();
    let (scale, bias) = env_brdf(rough, ndv);
    let specular =
        light.specular(rotated(reflected), rough) * (f0 * scale + look.edge_color * (bias * if glossy { 1.0 } else { look.specular_weight.max(metal) }));
    let irradiance = light.diffuse(rotated(n));

    let mut color = (irradiance * diffuse + specular) * environment * ao + Vec3::from(s.ambient) * diffuse * ao;
    if surface.scattering > 0.0 {
        // Red travels furthest. Attenuate the shorter wavelengths only in the backlight.
        let tint = Vec3::new(1.0, 1.0 - 0.5 * look.scattering_red_shift, 1.0 - look.scattering_red_shift);
        color += light.diffuse(rotated(-n))
            * surface.scattering_color
            * look.subsurface_tint
            * tint
            * (2.0 * look.subsurface_radius / (1.0 + look.subsurface_radius))
            * (1.0 - look.subsurface_anisotropy * ndv)
            * (surface.scattering * BACK_SCATTER * (1.0 - metal) * environment * ao);
    }
    if look.fuzz_weight > 0.0 {
        // Fibers catch light toward the edges; rougher fuzz spreads further in
        let edge = (1.0 - ndv).powf(1.0 + 4.0 * (1.0 - look.fuzz_roughness));
        color += irradiance * look.fuzz_color * (look.fuzz_weight * edge * environment * ao);
    }

    // The coat and base share the same shadow rays
    let scatter = transmitted > 0.0 && !look.thin_walled && look.transmission_depth > 0.0 && look.transmission_scatter.max_element() > 0.0;
    let lights = arriving(scene, s, px, surface, scatter);
    let (medium, through) = transmission::slab(light, s, look, px, surface, lights.clone());
    let lights = lights.filter(|(direction, _)| surface.face.dot(*direction) > 0.0);
    let lobe = SpecularLobe { normal: n, bitangent: surface.bitangent, roughness: rough, anisotropy: look.anisotropy };
    for (direction, arriving) in lights.clone() {
        color += direct(&lobe, v, direction, diffuse, f0, look.edge_color) * arriving;
    }

    if look.coat_weight > 0.0 {
        let coat_f0 = reflectance(look.coat_ior) * look.coat_specular_level;
        let coat_ndv = surface.coat_n.dot(v).clamp(1e-4, 1.0);
        let fresnel = (coat_f0 + (1.0 - coat_f0) * (1.0 - coat_ndv).powi(5)) * look.coat_weight;
        let coat_rough = look.coat_roughness.clamp(0.02, 1.0);
        let coat_n = surface.coat_n;
        let across = surface.coat_bitangent.cross(v).cross(surface.coat_bitangent);
        let bent = coat_n.lerp(across, look.coat_anisotropy * (coat_rough * 5.0).min(1.0)).try_normalize().unwrap_or(coat_n);
        let mirror = (bent * (2.0 * bent.dot(v)) - v).normalize_or_zero();

        // Under the coat: tinted by it, darkened by light caught inside it and dimmed by what it reflects
        color *= Vec3::ONE.lerp(look.coat_color, look.coat_weight) * (1.0 - fresnel) * (1.0 - (1.0 - DARKEST_COAT) * look.coat_weight * look.coat_darkening);
        color += light.specular(rotated(mirror), coat_rough) * (fresnel * environment * ao);
        let coat = SpecularLobe { normal: coat_n, bitangent: surface.coat_bitangent, roughness: coat_rough, anisotropy: look.coat_anisotropy };
        for (direction, arriving) in lights {
            color += direct(&coat, v, direction, Vec3::ZERO, Vec3::splat(coat_f0), Vec3::ONE) * arriving * look.coat_weight;
        }
    }

    (color + medium, through)
}

/// Blinn: diffuse light plus a highlight whose tightness is the glossiness. Lambert is its diffuse part
fn classic(scene: &Scene, light: &Lighting, s: &Settings, look: &Look, px: &Px, surface: &Surface) -> Vec3 {
    let Surface { n, v, base, ao, .. } = *surface;
    let highlights = look.shader == Shader::Blinn;
    let environment = if s.env_light { 1.0 } else { 0.0 };
    let shininess = 2.0 + look.glossiness.powi(2) * MAX_SHININESS;

    let mut color = (light.diffuse(rotate_y(n, px.env_turn)) * environment + Vec3::from(s.ambient)) * base * ao;
    if highlights {
        let reflected = (n * (2.0 * n.dot(v)) - v).normalize_or_zero();
        color += light.specular(rotate_y(reflected, px.env_turn), 1.0 - look.glossiness) * look.glossy_specular * (environment * ao);
    }
    for (direction, arriving) in arriving(scene, s, px, surface, false) {
        let facing = n.dot(direction).max(0.0);
        color += base * arriving * (facing / std::f32::consts::PI);
        if highlights {
            let half = (v + direction).normalize_or_zero();
            color += look.glossy_specular * arriving * (n.dot(half).max(0.0).powf(shininess) * facing);
        }
    }
    color
}

/// A color per UV tile, so neighbouring tiles differ
fn tile_color(tile: Vec2) -> Vec3 {
    let hash = jitter(tile.x as i32 as u32, tile.y as i32 as u32);
    Vec3::new(0.25 + 0.75 * hash.x, 0.25 + 0.75 * hash.y, 0.25 + 0.75 * (1.0 - hash.x * hash.y))
}

/// A color per triangle (`index` as the mesh stores it), so neighbouring triangles differ
fn primitive_color(index: u32) -> Vec3 {
    let hash = jitter(index, 0x5BD1_E995);
    Vec3::new(0.2 + 0.8 * hash.x, 0.2 + 0.8 * hash.y, 0.2 + 0.8 * (1.0 - hash.x * hash.y))
}

/// The shading normal: the normal map (or the material's constant normal) in the tangent frame, or the
/// interpolated normal where there is none or the result faces away from the viewer
fn shading_normal(maps: &Maps, s: &Settings, look: &Look, uv: Vec2, nrm: Vec3, tan: Vec3, bit: Vec3, v: Vec3) -> Vec3 {
    let normal_map = if look.normal_map { tex(&maps.normal, uv) } else { None };
    let stored = normal_map.map_or(look.normal, |c| Vec3::new(c[0], c[1], c[2]));
    let n = if normal_map.is_some() || (stored - Vec3::new(0.5, 0.5, 1.0)).length_squared() > 1e-6 {
        let mut t = stored * 2.0 - 1.0;
        if s.normal_y_flip {
            t.y = -t.y;
        }

        // Top-left UVs make OpenGL's +v green point against the bitangent
        (tan * t.x - bit * t.y + nrm * t.z.max(0.05)).normalize_or_zero()
    } else {
        nrm
    };
    if n.dot(v) < 0.0 { nrm } else { n }
}

/// The texture coordinate where the view ray meets the height field under `uv`: the march steps
/// down from the top of the relief until it is below the surface
fn parallax(height: &Image, uv: Vec2, view_in_tangent: Vec3, depth: Vec2, level: f32) -> Vec2 {
    if depth.max_element() <= 0.0 || view_in_tangent.z <= 1e-3 {
        return uv;
    }

    // The relief spans `depth` in units where the texture is one across the mesh
    let across = Vec2::new(-view_in_tangent.x, view_in_tangent.y) / view_in_tangent.z * depth;
    let top = 1.0 - level.clamp(0.0, 1.0);
    let mut shifted = uv - across * top;
    for step in 0..PARALLAX_STEPS {
        let ray_height = 1.0 - step as f32 / PARALLAX_STEPS as f32;
        if height.sample_gray(shifted.x, shifted.y, true) >= ray_height {
            break;
        }
        shifted += across / PARALLAX_STEPS as f32;
    }
    shifted
}

/// Shade the first surface along one ray within `reach`; `None` = missed the mesh.
#[allow(clippy::too_many_arguments)]
fn shade(scene: &Scene, maps: &Maps, light: &Lighting, s: &Settings, origin: Vec3, dir: Vec3, reach: f32, px: &Px) -> Option<Shaded> {
    let hit = scene.bvh.closest(origin, dir, reach)?;
    let m = &scene.mesh;
    let group = if !px.has_assignments {
        None
    } else if px.ordered_parts {
        let offset = hit.tri * 3;
        let index = m.submeshes.partition_point(|part| part.start.saturating_add(part.count) <= offset);
        m.submeshes.get(index).filter(|part| part.start <= offset).map(|part| part.material)
    } else {
        m.material_of(hit.tri as usize)
    };
    let look = s.materials.look(group.map_or(0, |group| s.materials.slot(group)), &s.look);

    let [i0, i1, i2] = m.tri(hit.tri as usize)?;
    let (w1, w2) = (hit.u, hit.v);
    let w0 = 1.0 - w1 - w2;
    let lerp3 = |a: Vec3, b: Vec3, c: Vec3| a * w0 + b * w1 + c * w2;
    let (p0, p1, p2) = (*m.positions.get(i0)?, *m.positions.get(i1)?, *m.positions.get(i2)?);
    let outward = (p1 - p0).cross(p2 - p0);

    if s.backface_culling && outward.dot(dir) > 0.0 {
        return Some(Shaded::open(hit.t));
    }

    if s.wireframe {
        // Distance to the nearest edge: each weight times the height of the triangle over that edge
        let doubled_area = outward.length();
        let heights =
            [doubled_area / (p2 - p1).length().max(1e-12), doubled_area / (p0 - p2).length().max(1e-12), doubled_area / (p1 - p0).length().max(1e-12)];
        let to_edge = (w0 * heights[0]).min(w1 * heights[1]).min(w2 * heights[2]);
        let camera_distance = hit.t + (origin - px.ray_start).dot(dir);
        if to_edge > WIRE_HALF_WIDTH * (px.footprint[0] + px.footprint[1] * camera_distance) {
            return Some(Shaded::open(hit.t));
        }
    }

    let nrm = lerp3(*m.normals.get(i0)?, *m.normals.get(i1)?, *m.normals.get(i2)?).normalize_or_zero();
    let interpolated = nrm;

    // A back face (seen through a transparent front, or under an open mesh) faces the viewer
    let nrm = if nrm.dot(dir) > 0.0 { -nrm } else { nrm };
    let (t0, t1, t2) = (*m.tangents.get(i0)?, *m.tangents.get(i1)?, *m.tangents.get(i2)?);
    let tan = (t0.truncate() * w0 + t1.truncate() * w1 + t2.truncate() * w2).normalize_or_zero();
    let sign = if t0.w < 0.0 { -1.0 } else { 1.0 };
    let tan = (tan - nrm * nrm.dot(tan)).normalize_or_zero();
    let bit = nrm.cross(tan) * sign;
    let uv0 = *m.uvs.get(i0)? * w0 + *m.uvs.get(i1)? * w1 + *m.uvs.get(i2)? * w2;
    let v = -dir;
    let mut uv = uv0 * s.tiling * Vec2::from(s.uv_scale);
    if look.parallax
        && let Some(height) = &maps.height
    {
        uv = parallax(height, uv, Vec3::new(v.dot(tan), v.dot(bit), v.dot(nrm)), Vec2::from(s.uv_scale) * (s.relief.depth * s.tiling * 0.5), s.relief.level);
    }

    if s.alpha_view {
        return Some(Shaded::solid(Vec3::splat(alpha(maps, look, uv, None)), hit.t));
    }

    let emission = || {
        let emissive_map = if look.emission_map { tex(&maps.emissive, uv) } else { None };
        match emissive_map {
            // An emissive output glows as it is until a luminance is set
            Some(e) => Vec3::new(e[0], e[1], e[2]) * if look.emission_luminance > 0.0 { look.emission_luminance } else { 1.0 },
            None => look.emission_color * look.emission_luminance,
        }
    };
    if s.diagnostic != DiagnosticMode::None {
        let shown = |direction: Vec3| direction * 0.5 + 0.5;
        let color = match s.diagnostic {
            DiagnosticMode::None | DiagnosticMode::Emission => emission(),
            DiagnosticMode::VertexColors => match (m.colors.get(i0), m.colors.get(i1), m.colors.get(i2)) {
                (Some(c0), Some(c1), Some(c2)) => lerp3(c0.truncate(), c1.truncate(), c2.truncate()),
                _ => Vec3::ONE,
            },
            DiagnosticMode::Uvs => Vec3::new(uv0.x.rem_euclid(1.0), uv0.y.rem_euclid(1.0), 0.0),
            DiagnosticMode::GeometricNormals => shown(outward.normalize_or_zero()),
            DiagnosticMode::InterpolatedNormals => shown(interpolated),
            DiagnosticMode::ShadingNormals => shown(shading_normal(maps, s, look, uv, nrm, tan, bit, v)),
            DiagnosticMode::ShadingTangents => shown(tan),
            DiagnosticMode::ShadingBitangents => shown(bit),
            DiagnosticMode::Primitives => primitive_color(hit.tri),
        };
        return Some(Shaded::solid(color, hit.t));
    }

    if look.shader == Shader::MeshInfo {
        let info = match look.mesh_info {
            MeshInfo::Normal => nrm * 0.5 + 0.5,
            MeshInfo::Tangent => tan * 0.5 + 0.5,
            MeshInfo::Binormal => bit * 0.5 + 0.5,
            MeshInfo::Uv => Vec3::new(uv0.x.rem_euclid(1.0), uv0.y.rem_euclid(1.0), 0.0),
            MeshInfo::UvTile => tile_color(uv0.floor()),
            MeshInfo::VertexColor => match (m.colors.get(i0), m.colors.get(i1), m.colors.get(i2)) {
                (Some(c0), Some(c1), Some(c2)) => lerp3(c0.truncate(), c1.truncate(), c2.truncate()),
                _ => Vec3::ONE,
            },
            MeshInfo::Position => (origin + dir * hit.t - scene.center) / (scene.radius * 2.0) + 0.5,
        };

        let color = if px.mixed_exposure.is_some() { info.map(materialcraft_core::srgb_to_linear) } else { info };
        return Some(Shaded::solid(color, hit.t));
    }

    let base_map = if look.base_color_map { tex(&maps.base_color, uv) } else { None };

    // Only a surface that lets what lies behind show needs its alpha
    let opacity = if s.transparency { alpha(maps, look, uv, base_map) } else { 1.0 };

    let sampled;
    let look = if maps.layers.is_empty() || look.shader == Shader::Unlit {
        look
    } else {
        sampled = maps.sample_layers(*look, uv);
        &sampled
    };
    let base = base_map.map_or(look.base_color, |c| Vec3::new(c[0], c[1], c[2])) * look.base_weight;
    let emission = emission();
    if look.shader == Shader::Unlit {
        return Some(Shaded { color: base + emission, opacity, pass: Vec3::splat(1.0 - opacity), t: hit.t });
    }

    let glossy = matches!(look.shader, Shader::SpecularGlossiness | Shader::Blinn);
    let uniform_rough = if glossy { 1.0 - look.glossiness } else { look.roughness };
    let rough = if look.roughness_map { tex_gray(&maps.roughness, uv, uniform_rough) } else { uniform_rough }.clamp(0.02, 1.0);
    let metal = if look.metalness_map { tex_gray(&maps.metallic, uv, look.metalness) } else { look.metalness }.clamp(0.0, 1.0);
    let ao = if look.ambient_occlusion_map { tex_gray(&maps.ao, uv, look.ambient_occlusion) } else { look.ambient_occlusion }.clamp(0.0, 1.0);
    let ao = occlusion(ao, s.ao_opacity);
    let n = shading_normal(maps, s, look, uv, nrm, tan, bit, v);

    // The true surface (a displaced scene's facets), offset to avoid self-hits
    let face = outward.normalize_or_zero();
    let face = if face.dot(nrm) < 0.0 { -face } else { face };
    let p = origin + dir * hit.t + face * scene.radius * SURFACE_OFFSET;
    let scattering = if look.scattering_map { tex_gray(&maps.scattering, uv, look.subsurface_weight) } else { look.subsurface_weight }.clamp(0.0, 1.0);
    let scattering_color =
        if look.scattering_color_map { tex(&maps.scattering_color, uv).map(|c| Vec3::new(c[0], c[1], c[2])) } else { None }.unwrap_or(look.subsurface_color);
    let coat_n = if look.coat_weight > 0.0 && look.coat_normal != Vec3::new(0.5, 0.5, 1.0) {
        let t = look.coat_normal * 2.0 - 1.0;
        let sign_y = if s.normal_y_flip { -1.0 } else { 1.0 };
        let mapped = (tan * t.x - bit * t.y * sign_y + face * t.z.max(0.05)).normalize_or_zero();
        if mapped.dot(v) < 0.0 { face } else { mapped }
    } else {
        face
    };
    let bitangent = if look.anisotropy > 0.0 { orient_bitangent(tan, bit, look.tangent, look.anisotropy_angle) } else { bit };
    let coat_bitangent = if look.coat_anisotropy > 0.0 { orient_bitangent(tan, bit, look.coat_tangent, 0.0) } else { bit };
    let surface = Surface { n, v, bitangent, coat_bitangent, p, face, coat_n, base, rough, metal, ao, scattering, scattering_color };

    let (mut color, transmitted) = match look.shader {
        Shader::Blinn | Shader::Lambert => (classic(scene, light, s, look, px, &surface), Vec3::ZERO),
        _ => physical(scene, light, s, look, px, &surface),
    };
    if s.ao_rays > 0 {
        color *= occlusion(ambient_occlusion(scene, p, face, s.ao_rays, px.jitter), s.ao_opacity);
    }
    color += emission;
    if let Some(exposure) = px.mixed_exposure {
        color = color.map(|value| tone_map(s.color_space, value * exposure));
    }

    Some(Shaded { color, opacity, pass: Vec3::splat(1.0 - opacity) + transmitted * opacity, t: hit.t })
}

/// Follow one camera ray within `reach` through the surfaces that let light pass, compositing
/// front to back (`miss` is what shows behind the mesh). Only homogeneous lit frames need exposure here.
#[allow(clippy::too_many_arguments)]
fn trace(scene: &Scene, maps: &Maps, light: &Lighting, s: &Settings, origin: Vec3, dir: Vec3, reach: f32, px: &Px, k: f32, miss: Vec3) -> Vec3 {
    // The floor hides any mesh behind it
    let ground = if px.draw_ground { ground_hit(scene, s, origin, dir, reach) } else { None };

    // Keep a coplanar surface in front of the floor
    let reach = ground.map_or(reach, |(t, _)| t + scene.radius * 1e-4);
    let miss = || ground.map_or(miss, |(_, point)| ground_color(scene, light, s, point, px, k, miss));
    let mut acc = Vec3::ZERO;
    let mut through = Vec3::ONE;
    let mut ray_origin = origin;
    let mut reach = reach;
    let mut layers = 0;
    let step = scene.radius * 1e-4;

    for _ in 0..MAX_PASSES {
        let Some(h) = shade(scene, maps, light, s, ray_origin, dir, reach, px) else { return acc + miss() * through };

        acc += h.color * k * h.opacity * through;
        through *= h.pass;
        if through.max_element() < 1e-3 {
            return acc;
        }

        if h.opacity > 0.0 {
            layers += 1;
            if layers >= MAX_LAYERS {
                break;
            }
        }

        ray_origin += dir * (h.t + step);
        reach -= h.t + step;
    }

    acc + miss() * through
}

/// Where the ray meets the ground plane within `reach`: its distance and the point
fn ground_hit(scene: &Scene, s: &Settings, origin: Vec3, dir: Vec3, reach: f32) -> Option<(f32, Vec3)> {
    let ground = s.ground?;
    if dir.y >= -1e-6 {
        return None;
    }

    let height = scene.floor + ground.height;
    let t = (height - origin.y) / dir.y;
    (t > 0.0 && t < reach).then(|| (t, origin + dir * t))
}

/// The ground plane at `point` as it shows over `miss`: matte, lit by the environment and the
/// ambient light, darkened where the mesh blocks the sky above it or a point light (with shadows
/// on), and fading into `miss` away from the mesh
fn ground_color(scene: &Scene, light: &Lighting, s: &Settings, point: Vec3, px: &Px, k: f32, miss: Vec3) -> Vec3 {
    let Some(ground) = s.ground else { return miss };
    let distance = Vec2::new(point.x - scene.center.x, point.z - scene.center.z).length() / scene.radius;
    let shown = 1.0 - smooth(GROUND_FADE[0], GROUND_FADE[1], distance);
    if shown <= 0.0 {
        return miss;
    }

    let start = point + Vec3::Y * scene.radius * 1e-4;
    let (t, b) = Vec3::Y.any_orthonormal_pair();
    let reach = scene.radius * GROUND_REACH;
    let open = (0..GROUND_RAYS)
        .filter(|&i| {
            let u = (ibl::hammersley(i, GROUND_RAYS) + px.jitter).fract();
            let (r, phi) = (u.x.sqrt(), u.y * std::f32::consts::TAU);
            let d = t * (r * phi.cos()) + b * (r * phi.sin()) + Vec3::Y * (1.0 - u.x).max(0.0).sqrt();
            !scene.bvh.occluded(start, d, reach)
        })
        .count() as f32
        / GROUND_RAYS as f32;
    let sky = if s.env_light { light.diffuse(rotate_y(Vec3::Y, px.env_turn)) } else { Vec3::ZERO } + Vec3::from(s.ambient);
    let mut lit = sky * (1.0 - ground.shadow_intensity * (1.0 - open));

    for point_light in s.lights.into_iter().flatten().filter(|_| s.ground_local_lights) {
        let position = scene.center + Vec3::from(point_light.position) * scene.radius;
        let to_light = position - start;
        let Some(direction) = to_light.try_normalize() else { continue };
        if direction.y <= 0.0 {
            continue;
        }

        let reaching = 1.0 - ground.shadow_intensity * (1.0 - light_open(scene, s, px, start, position));
        lit += Vec3::from(point_light.color) * direction.y * reaching;
    }

    let color = lit * GROUND_ALBEDO;
    let color = match px.mixed_exposure {
        Some(exposure) => color.map(|value| tone_map(s.color_space, value * exposure)),
        None => color * k,
    };

    miss.lerp(color, shown)
}

fn smooth(from: f32, to: f32, value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A cheap integer hash to 0..1 pairs (the per-sample AO pattern rotation).
fn jitter(x: u32, y: u32) -> Vec2 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    Vec2::new((h & 0xFFFF) as f32 / 65536.0, (h >> 16) as f32 / 65536.0)
}

/// Where a camera ray starts and how far it reaches: the automatic near plane, or the view's own clip planes
fn clipped(rays: &RayCaster, ortho: bool, ray: &materialcraft_geom::Ray, clip: Option<[f32; 2]>) -> (Vec3, f32) {
    let Some([near, far]) = clip else { return (ray.origin, f32::MAX) };
    let near = if near.is_finite() { near.max(0.0) } else { 0.0 };
    let far = if far.is_finite() { far.max(near) } else { f32::MAX };
    let forward = rays.forward();

    if ortho {
        let depth = (ray.origin - rays.eye()).dot(forward);
        return (ray.origin + forward * (near - depth), far - near);
    }

    let along = ray.dir.dot(forward).max(1e-4);
    (rays.eye() + ray.dir * (near / along), (far - near) / along)
}

/// Linear display values for the neutral studio backdrop, from its center to its corners.
pub(crate) const BACKDROP_DISPLAY: [f32; 2] = [0.031, 0.0047];
/// How much of the way to the frame's edge the backdrop takes to darken fully
const BACKDROP_FALLOFF: f32 = 0.75;

/// The studio backdrop at screen position `at` (−1..1): gray, darkening toward the corners like a vignette
fn backdrop(at: Vec2, [center, edge]: [f32; 2]) -> Vec3 {
    let toward_edge = (at.length() * BACKDROP_FALLOFF).clamp(0.0, 1.0);
    let eased = toward_edge * toward_edge * (3.0 - 2.0 * toward_edge);
    Vec3::splat(center + (edge - center) * eased)
}

/// Render `w × h` pixels to sRGB RGBA8.
pub fn render(scene: &Scene, maps: &Maps, light: &Lighting, s: &Settings, w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w.clamp(1, 4096), h.clamp(1, 4096));
    render_cancellable(scene, maps, light, s, w, h, &AtomicBool::new(false)).unwrap_or_else(|| vec![0; (w * h * 4) as usize])
}

/// [`render`] that gives up once `cancel` is set (rows not yet started are skipped) and then
/// returns `None`: a frame the viewer no longer needs (the camera moved, the view was resized)
/// stops holding the CPU.
pub fn render_cancellable(scene: &Scene, maps: &Maps, light: &Lighting, s: &Settings, w: u32, h: u32, cancel: &AtomicBool) -> Option<Vec<u8>> {
    let (w, h) = (w.clamp(1, 4096), h.clamp(1, 4096));
    let cam = camera(scene, s);
    let aspect = w as f32 / h as f32;
    let rays = cam.rays(aspect);
    let env_turn = (-s.env_rotation).to_radians().sin_cos();
    let samples = s.supersample.clamp(1, MAX_SUPERSAMPLE);
    let side = (samples as f32).sqrt().round() as u32;
    let grid = side * side == samples;
    let output = Output::of(s);
    let exposure = 2f32.powf(s.exposure);
    let k = if output == Output::Lit { exposure } else { 1.0 };
    let mixed_exposure = (output == Output::Mixed).then_some(exposure);
    let environment = light.panorama.as_ref().or_else(|| light.specular.first());

    // Key light from the camera's upper left, a little in front of the subject
    let fwd = cam.forward();
    let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
    let key = (right * -0.6 + right.cross(fwd) * 0.75 - fwd * 0.5).normalize_or_zero();

    // The width of a pixel in the scene: fixed in a parallel projection, growing with distance otherwise
    let half_height = (cam.fov.to_radians() * 0.5).tan();
    let footprint = if cam.ortho { [2.0 * cam.distance * half_height / h as f32, 0.0] } else { [0.0, 2.0 * half_height / h as f32] };

    // A uniform background shows as chosen: as scene light it is what the tone curve maps to it
    let uniform = match output {
        Output::Lit => Vec3::from(s.background_color.map(|channel| inverse_tone_map(s.color_space, channel))),
        Output::Color | Output::Mixed => Vec3::from(s.background_color),
        Output::Data => Vec3::from(s.background_color.map(linear_to_srgb)),
    };
    let studio = BACKDROP_DISPLAY.map(|channel| inverse_tone_map(s.color_space, channel));

    // Scene light behind the mesh as this output holds it: the lit picture is tone mapped later, the others here
    let behind = |light: Vec3| match output {
        Output::Lit => light,
        Output::Color | Output::Mixed => light.map(|v| tone_map(s.color_space, v)),
        Output::Data => light.map(|v| linear_to_srgb(tone_map(s.color_space, v))),
    };
    let draw_ground = s.ground.is_some()
        && (output == Output::Lit
            || (output == Output::Mixed
                && std::iter::once(&s.look).chain(s.materials.assigned()).any(|look| !matches!(look.shader, Shader::MeshInfo | Shader::Unlit))));

    // Overlapping or unsorted ranges keep Mesh::material_of's first-match rule
    let has_assignments = s.materials.assigned().next().is_some();
    let ordered_parts = has_assignments && scene.mesh.submeshes.windows(2).all(|parts| parts[0].start.saturating_add(parts[0].count) <= parts[1].start);

    let mut out = vec![0u8; (w * h * 4) as usize];
    out.par_chunks_mut(w as usize * 4).enumerate().for_each(|(y, row)| {
        if cancel.load(Ordering::Relaxed) {
            return;
        }

        for x in 0..w as usize {
            let mut acc = Vec3::ZERO;
            for sample in 0..samples {
                let (offset, seed) = sample_offset(sample, samples, side, grid, x as u32, y as u32);
                let px = (x as f32 + offset.x) / w as f32 * 2.0 - 1.0;
                let py = 1.0 - (y as f32 + offset.y) / h as f32 * 2.0;
                let ray = rays.ray(Vec2::new(px, py));
                let (origin, reach) = clipped(&rays, cam.ortho, &ray, s.clip);
                let p = Px {
                    env_turn,
                    mixed_exposure,
                    draw_ground,
                    has_assignments,
                    ordered_parts,
                    key,
                    jitter: jitter(seed.0, seed.1),
                    footprint,
                    ray_start: ray.origin,
                };
                let miss = match (s.background, environment) {
                    (Background::Studio, _) => behind(backdrop(Vec2::new(px, py), studio)),
                    (Background::Color, _) => uniform,
                    (Background::Environment, Some(e)) => behind(e.sample(rotate_y(ray.dir, env_turn)) * exposure),
                    (Background::Environment, _) => Vec3::ZERO,
                };
                acc += trace(scene, maps, light, s, origin, ray.dir, reach, &p, k, miss);
            }

            let c = acc / samples as f32;
            let display = |v: f32| match output {
                Output::Lit => linear_to_srgb(tone_map(s.color_space, v)),
                Output::Color | Output::Mixed => linear_to_srgb(v.clamp(0.0, 1.0)),
                Output::Data => v.clamp(0.0, 1.0),
            };
            let shown = [display(c.x), display(c.y), display(c.z)];
            let shown = match s.channels {
                ViewChannels::Rgb => shown,
                ViewChannels::Red => [shown[0]; 3],
                ViewChannels::Green => [shown[1]; 3],
                ViewChannels::Blue => [shown[2]; 3],
            };
            if let Some(px) = row.get_mut(x * 4..x * 4 + 4) {
                px.copy_from_slice(&[quantized(shown[0]), quantized(shown[1]), quantized(shown[2]), 255]);
            }
        }
    });
    if cancel.load(Ordering::Relaxed) { None } else { Some(out) }
}

/// A display value 0..1 as a byte
fn quantized(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_texture::Kind;
    use std::collections::HashMap;

    #[test]
    fn the_studio_panorama_is_visible_with_lighting_off_and_rotates_behind_the_mesh() {
        let scene = Scene::builtin("sphere");
        let light = Lighting::new("studio");
        let maps = Maps::default();
        let settings = Settings { background: Background::Environment, env_light: false, supersample: 1, ..Settings::default() };
        let photo = ibl::panorama(&light.name).expect("bundled studio EXR");
        let frame = render(&scene, &maps, &light, &settings, 64, 48);
        let ray = camera(&scene, &settings).ray(Vec2::new(1.0 / 64.0 - 1.0, 1.0 - 1.0 / 48.0), 64.0 / 48.0);
        let expected = photo
            .sample(rotate_y(ray.dir, (-settings.env_rotation).to_radians().sin_cos()))
            .to_array()
            .map(|v| quantized(linear_to_srgb(tone_map(settings.color_space, v * 2f32.powf(settings.exposure)))));

        assert_eq!(&frame[..3], &expected);

        let rotated = render(&scene, &maps, &light, &Settings { env_rotation: settings.env_rotation + 90.0, ..settings }, 64, 48);
        assert_ne!(&frame[..64 * 4], &rotated[..64 * 4]);

        let studio = render(&scene, &maps, &light, &Settings { background: Background::Studio, ..settings }, 64, 48);
        let center = (24 * 64 + 32) * 4;

        assert_ne!(&frame[..64 * 4], &studio[..64 * 4]);
        assert_eq!(&frame[center..center + 4], &studio[center..center + 4]);
    }

    #[test]
    fn renders_a_material_on_every_scene() {
        let light = Lighting::new("studio");
        let maps = Maps {
            base_color: Some(Image::filled(16, 16, Kind::Color, [0.8, 0.1, 0.1, 1.0])),
            roughness: Some(Image::filled(16, 16, Kind::Gray, [0.3; 4])),
            height: Some(Image::gray(16, 16, |x, _| (x % 4) as f32 / 4.0)),
            ..Maps::default()
        };

        for id in ["rounded_cube", "sphere", "plane", "cylinder", "torus", "material_ball", "cube"] {
            let scene = Scene::builtin(id);
            let px = render(&scene, &maps, &light, &Settings::default(), 64, 48);

            assert_eq!(px.len(), 64 * 48 * 4);

            // The center hits the mesh (the torus' hole is left of it): reddish
            let c = if id == "torus" { ((24 * 64 + 20) * 4) as usize } else { ((24 * 64 + 32) * 4) as usize };

            assert!(px[c] > px[c + 1], "{id}: center is not red ({:?})", &px[c..c + 3]);
        }
    }

    #[test]
    fn alpha_shows_what_lies_behind_and_the_alpha_view_shows_the_channel() {
        let (scene, light) = (Scene::builtin("sphere"), Lighting::new("studio"));
        let red = |a: f32| Maps { base_color: Some(Image::filled(16, 16, Kind::Color, [0.8, 0.1, 0.1, a])), ..Maps::default() };
        let c = ((24 * 64 + 32) * 4) as usize;
        let s = Settings { background: Background::Studio, ..Settings::default() };
        let opaque = render(&scene, &red(1.0), &light, &s, 64, 48);
        let clear = render(&scene, &red(0.0), &light, &s, 64, 48);

        assert!(opaque[c] > opaque[c + 1] + 40, "opaque center is red: {:?}", &opaque[c..c + 3]);

        // Fully clear: the backdrop shows through both the front and the back of the sphere
        let studio = BACKDROP_DISPLAY.map(|channel| inverse_tone_map(s.color_space, channel));
        let behind = backdrop(Vec2::new(32.5 / 64.0 * 2.0 - 1.0, 1.0 - 24.5 / 48.0 * 2.0), studio).x;
        let bg = quantized(linear_to_srgb(tone_map(s.color_space, behind)));
        assert!(clear[c..c + 3].iter().all(|v| v.abs_diff(bg) <= 1), "clear {:?} vs backdrop {bg}", &clear[c..c + 3]);

        // Transparency off: alpha is ignored
        assert_eq!(render(&scene, &red(0.0), &light, &Settings { transparency: false, ..s }, 64, 48), opaque);

        // An opacity output wins over the base color's alpha
        let half = Maps { opacity: Some(Image::filled(16, 16, Kind::Gray, [0.5; 4])), ..red(1.0) };
        let px = render(&scene, &half, &light, &Settings { alpha_view: true, ..s }, 64, 48);

        assert!(px[c].abs_diff(128) <= 1 && px[c] == px[c + 1], "alpha view: {:?}", &px[c..c + 3]);

        let px = render(&scene, &red(1.0), &light, &Settings { alpha_view: true, ..s }, 64, 48);

        assert_eq!(&px[c..c + 3], &[255, 255, 255]);
    }

    /// The alpha read from the base color sample gives the same picture as the same alpha given as
    /// an opacity output, with a coat, point and key light shadows, a turned environment and clip planes
    #[test]
    fn base_color_alpha_matches_the_same_opacity_output_through_coat_lights_and_clipping() {
        let (scene, light) = (Scene::builtin("rounded_cube"), Lighting::new("studio"));
        let alpha = |x: u32, y: u32| 0.2 + 0.1 * ((x + 2 * y) % 8) as f32;
        let color = |x: u32, y: u32, a: f32| [0.2 + 0.05 * (x % 16) as f32, 0.6, 0.3 + 0.04 * (y % 16) as f32, a];
        let in_base = Maps { base_color: Some(Image::generate(16, 16, Kind::Color, |x, y| color(x, y, alpha(x, y)))), ..Maps::default() };
        let in_output = Maps {
            base_color: Some(Image::generate(16, 16, Kind::Color, |x, y| color(x, y, 1.0))),
            opacity: Some(Image::gray(16, 16, alpha)),
            ..Maps::default()
        };

        let mut s = Settings {
            transparency: true,
            env_rotation: 137.0,
            background: Background::Environment,
            key_light: 1.0,
            lights: [Some(Light { position: [1.5, 1.5, 1.5], color: [2.0; 3] }), None],
            shadows: true,
            ..Settings::default()
        };
        s.look.coat_weight = 1.0;
        let eye = s.distance * scene.radius;
        s.clip = Some([eye - 0.45 * scene.radius, eye + 3.0 * scene.radius]);

        let px = render(&scene, &in_base, &light, &s, 64, 48);
        assert_eq!(px, render(&scene, &in_output, &light, &s, 64, 48));

        // The alpha is used and the near plane cuts the mesh
        assert_ne!(px, render(&scene, &in_base, &light, &Settings { transparency: false, ..s }, 64, 48));
        assert_ne!(px, render(&scene, &in_base, &light, &Settings { clip: None, ..s }, 64, 48));
    }

    #[test]
    fn assigned_shaders_keep_their_output_under_a_different_default() {
        use materialcraft_geom::view::{MaterialValue, SceneMaterial};

        let scene = Scene::builtin("cube");
        let light = Lighting::new("studio");
        let maps = Maps::default();
        let center = |view: &View3d| {
            let settings = Settings { materials: crate::MeshMaterials::of(view, &scene.mesh), supersample: 4, ..Settings::for_view(view) };
            let pixels = render(&scene, &maps, &light, &settings, 16, 16);
            let offset = (8 * 16 + 8) * 4;
            <[u8; 3]>::try_from(&pixels[offset..offset + 3]).unwrap()
        };

        for (shader, default) in [(Shader::Unlit, Shader::OpenPbr), (Shader::MeshInfo, Shader::Unlit), (Shader::OpenPbr, Shader::Unlit)] {
            let mut view = View3d { shader, exposure: 1.0, yaw: 0.0, pitch: 0.0, ..Default::default() };
            view.material.insert("baseColor".into(), MaterialValue::Color([0.25, 0.05, 0.125]));
            let control = center(&view);

            view.materials.push(SceneMaterial {
                parts: scene.mesh.materials.clone(),
                shader,
                material: std::mem::take(&mut view.material),
                ..Default::default()
            });
            view.shader = default;
            let assigned = center(&view);

            assert!(control.into_iter().zip(assigned).all(|(expected, actual)| expected.abs_diff(actual) <= 1), "{shader:?}: {assigned:?} vs {control:?}");
        }
    }

    #[test]
    fn emission_diagnostic_takes_precedence_over_mesh_info() {
        let scene = Scene::builtin("sphere");
        let light = Lighting::new("studio");
        let maps = Maps::default();
        let settings = Settings { diagnostic: DiagnosticMode::Emission, ..Settings::default() };
        let mesh_info = Settings { look: Look { shader: Shader::MeshInfo, ..settings.look }, ..settings };

        let emission = render(&scene, &maps, &light, &settings, 32, 24);
        let emission_over_mesh_info = render(&scene, &maps, &light, &mesh_info, 32, 24);
        let mesh_info_alone = render(&scene, &maps, &light, &Settings { diagnostic: DiagnosticMode::None, ..mesh_info }, 32, 24);

        assert!(emission_over_mesh_info == emission, "the selected diagnostic should replace the Mesh Info shader");
        assert!(mesh_info_alone != emission, "the fixture must distinguish the two displays");
    }

    fn flat(value: f32) -> Image {
        Image::filled(8, 8, Kind::Gray, [value; 4])
    }

    fn displacement(depth: f32, level: f32) -> Displacement {
        Displacement { depth, level, repeats: [1.0; 2], max_triangles: 2048, shade_relief: false }
    }

    /// Heights of a displaced plane's vertices (it faces +y and starts at y = 0).
    fn plane_heights(height: &Image, displacement: &Displacement) -> Vec<f32> {
        let plane = materialcraft_geom::primitives::plane(2.0, 4);
        Scene::displaced(&plane, height, displacement).mesh.positions.iter().map(|p| p.y).collect()
    }

    /// At level 0 the relief rises out of the surface: black stays on it and nothing sinks in.
    #[test]
    fn the_relief_rises_out_of_the_surface() {
        let near = |heights: Vec<f32>, expected: f32| heights.iter().all(|y| (y - expected).abs() < 1e-5);

        assert!(near(plane_heights(&flat(0.0), &displacement(0.2, 0.0)), 0.0), "black stays on the surface");
        assert!(near(plane_heights(&flat(1.0), &displacement(0.2, 0.0)), 0.2), "white rises by the depth");
        assert!(near(plane_heights(&flat(0.5), &displacement(0.2, 0.5)), 0.0), "the level height stays on the surface");
        assert!(near(plane_heights(&flat(0.0), &displacement(0.2, 0.5)), -0.1), "below the level sinks");
        assert!(near(plane_heights(&flat(1.0), &displacement(0.2, f32::NAN)), 0.2), "a broken level reads as 0");
    }

    /// Vertices at one spot (UV seams, hard edges) move together, so a displaced cube stays closed.
    #[test]
    fn a_displaced_cube_stays_closed() {
        // No subdivision, so vertex i of the result is vertex i of the cube
        let cube = builtin_mesh("cube");
        let ramp = Image::gray(32, 32, |x, y| ((x + y) % 32) as f32 / 31.0);
        let displaced = Scene::displaced(&cube, &ramp, &Displacement { max_triangles: 0, ..displacement(0.1, 0.0) });
        assert_eq!(displaced.mesh.positions.len(), cube.positions.len());

        let spot = |p: Vec3| (p * 1e4).round().as_ivec3().to_array();
        let mut moved_to: HashMap<[i32; 3], Vec3> = HashMap::new();
        for (before, after) in cube.positions.iter().zip(&displaced.mesh.positions) {
            let first = *moved_to.entry(spot(*before)).or_insert(*after);
            assert!((first - *after).length() < 1e-4, "{before:?} split into {first:?} and {after:?}");
        }
    }

    /// Without a normal map the displaced surface's own normals shade the relief; with one, the original normals stay.
    #[test]
    fn relief_normals_follow_the_displaced_surface_only_when_asked() {
        let plane = materialcraft_geom::primitives::plane(2.0, 8);
        let slope = Image::gray(16, 16, |x, _| x as f32 / 15.0);
        let tilted = |shade_relief| {
            let scene = Scene::displaced(&plane, &slope, &Displacement { shade_relief, ..displacement(0.5, 0.0) });
            scene.mesh.normals.iter().map(|n| n.x.abs()).fold(0.0f32, f32::max)
        };

        assert!(tilted(true) > 0.1, "a slope tilts the normals");
        assert!(tilted(false) < 1e-5, "the original normals are kept");
    }

    #[test]
    fn with_relief_needs_a_height_output_and_a_depth() {
        let scene = Scene::builtin("plane");
        let maps = Maps { height: Some(flat(1.0)), ..Maps::default() };
        let relief = Relief { depth: 0.1, level: 0.0 };

        assert!(scene.with_relief(&Maps::default(), relief, [1.0; 2], 2048).is_none());
        for depth in [0.0, -1.0, f32::NAN] {
            assert!(scene.with_relief(&maps, Relief { depth, ..relief }, [1.0; 2], 2048).is_none(), "{depth}");
        }

        // The depth is in scene radii
        let raised = scene.with_relief(&maps, relief, [1.0; 2], 2048).unwrap();
        let top = raised.mesh.positions.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!((top - 0.1 * scene.radius).abs() < 1e-4, "{top} vs {}", 0.1 * scene.radius);
    }

    #[test]
    fn a_cancelled_render_gives_up_and_an_uncancelled_one_matches_render() {
        let (scene, light, maps, s) = (Scene::builtin("sphere"), Lighting::new("studio"), Maps::default(), Settings::default());
        assert!(render_cancellable(&scene, &maps, &light, &s, 32, 24, &AtomicBool::new(true)).is_none());
        let px = render_cancellable(&scene, &maps, &light, &s, 32, 24, &AtomicBool::new(false));
        assert_eq!(px, Some(render(&scene, &maps, &light, &s, 32, 24)));
    }

    #[test]
    fn panning_moves_the_scene_with_the_pointer() {
        let scene = Scene::builtin("sphere");
        let s = Settings::default();
        let at = |s: &Settings| camera(&scene, s).project(scene.center, 1.0).unwrap();

        // Drag fractions move the center by the same fraction in y-up NDC
        let right = Settings { target: pan(&scene, &s, 0.1, 0.0), ..s };
        let p = at(&right);

        assert!((p.x - 0.2).abs() < 1e-3 && p.y.abs() < 1e-3, "{p:?}");

        let down = Settings { target: pan(&scene, &s, 0.0, 0.1), ..s };
        let p = at(&down);

        assert!(p.x.abs() < 1e-3 && (p.y + 0.2).abs() < 1e-3, "{p:?}");

        // Orbiting turns around the panned target, not the scene center
        let turned = Settings { yaw: s.yaw + 90.0, ..right };
        let cam = camera(&scene, &turned);

        assert!((cam.target - camera(&scene, &right).target).length() < 1e-5);

        // Panning back returns home; hostile inputs stay finite
        let back = pan(&scene, &right, -0.1, 0.0);

        assert!(back.iter().all(|v| v.abs() < 1e-4), "{back:?}");

        let far = pan(&scene, &s, 1e9, f32::NAN);

        assert!(far.iter().all(|v| v.is_finite()), "{far:?}");

        for target in [[f32::NAN, 0.0, 0.0], [0.0, f32::INFINITY, 0.0], [0.0, 0.0, f32::MAX]] {
            let cam = camera(&scene, &Settings { target, ..s });

            assert_eq!(cam.target, scene.center, "{target:?}");
            assert!(cam.eye().is_finite());
        }
    }
}
