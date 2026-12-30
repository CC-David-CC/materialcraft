use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, Weak};

use craft_texture::{Image, Kind};
use materialcraft_core::{GraphData, MaterialChannel, NodeId, Package};
use materialcraft_eval::NodeOutput;
use materialcraft_geom::view::Shader;
use serde::{Deserialize, Serialize};

use crate::{MaterialSource, Session};

mod scalars;
pub use scalars::MaterialScalars;

/// Automatic graph outputs with explicit channel overrides
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaterialPreview {
    pub graph: Option<usize>,
    pub channels: BTreeMap<MaterialChannel, MaterialSource>,
}

struct Binding {
    channel: MaterialChannel,
    source: MaterialSource,
    port: Option<usize>,
    mask: &'static str,
}

/// Only the graph topology and assignments determine ports. Images and their cook keys are read live.
pub(crate) struct MaterialBindings {
    preview: MaterialPreview,
    graphs: Vec<Weak<GraphData>>,
    sources: BoundSources,
}

#[derive(Clone)]
struct BoundSources {
    channels: Arc<[Binding]>,
    scalars: Arc<[scalars::ScalarBinding]>,
    model: Option<Shader>,
}

impl MaterialPreview {
    /// The declared shader of the graph that supplies the panel's material.
    pub fn graph_model(&self, package: &Package) -> Option<Shader> {
        let index = self.graph.or_else(|| self.channels.values().next().map(|source| source.graph))?;
        let graph = package.graphs.get(index).filter(|graph| graph.function.is_none())?;
        Shader::from_id(&graph.material_model)
    }

    /// The generic metallic model needs the layered shader for these connected weights.
    /// Keep the authored model, including any specialized shader, unchanged in the graph.
    pub fn preview_model(&self, package: &Package, images: &BTreeMap<MaterialChannel, MaterialSource>) -> Option<Shader> {
        let declared = self.graph_model(package)?;
        if declared != Shader::MetallicRoughness {
            return Some(declared);
        }
        let layers = [MaterialChannel::AnisotropyLevel, MaterialChannel::SheenOpacity, MaterialChannel::CoatOpacity, MaterialChannel::Scattering];
        let connected = layers.iter().any(|role| {
            let Some(source) = images.get(role) else { return false };
            if self.channels.get(role) == Some(source) {
                return source.is_image(package);
            }
            package.graphs.get(source.graph).is_some_and(|graph| graph.input_of(source.node, "input").is_some())
        });
        Some(if connected { Shader::OpenPbr } else { declared })
    }

    pub fn for_graph(package: &Package, graph: usize) -> Self {
        Self { graph: package.graphs.get(graph).filter(|graph| graph.function.is_none()).map(|_| graph), channels: BTreeMap::new() }
    }

    pub fn sources(&self, package: &Package) -> BTreeMap<MaterialChannel, MaterialSource> {
        let mut sources = BTreeMap::new();
        if let Some(index) = self.graph
            && let Some(graph) = package.graphs.get(index)
        {
            for node in graph.nodes.iter().filter(|node| node.def == "output") {
                let source = MaterialSource { graph: index, node: node.id, port: "output".into() };
                if source.is_image(package) {
                    for usage in node.usage_bindings() {
                        if let Some(channel) = MaterialChannel::from_usage(&usage.name)
                            && MaterialSource::component_mask(&usage).is_some()
                        {
                            sources.entry(channel).or_insert_with(|| source.clone());
                        }
                    }
                }
            }
        }
        sources.extend(self.channels.clone());
        sources
    }

    pub fn graphs(&self) -> BTreeSet<usize> {
        self.graph.into_iter().chain(self.channels.values().map(|source| source.graph)).collect()
    }

    pub(crate) fn remove_graph(&mut self, graph: usize) {
        self.graph = self.graph.filter(|index| *index != graph).map(|index| if index > graph { index - 1 } else { index });
        self.channels.retain(|_, source| source.graph != graph);
        for source in self.channels.values_mut() {
            if source.graph > graph {
                source.graph -= 1;
            }
        }
    }
}

fn mask_for(source: &MaterialSource, package: &Package, channel: MaterialChannel) -> &'static str {
    source.usage(package, channel).as_ref().and_then(MaterialSource::component_mask).unwrap_or("RGBA")
}

/// Keep the full source available for 2D, exports and assignments to other channels.
fn extract(output: &NodeOutput, mask: &str, remaining: &mut usize, cancel: Option<&AtomicBool>) -> Result<NodeOutput, String> {
    let kind = if mask.len() == 1 { Kind::Gray } else { Kind::Color };
    let component = "RGBA".find(mask).ok_or("unsupported component mask")?;
    let ([width, height], _) = output.image_info().ok_or("missing image")?;
    let channels = if kind == Kind::Gray { 1 } else { 4 };
    let count = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(channels)).ok_or("image too large")?;
    let bytes = count.checked_mul(size_of::<f32>()).ok_or("image too large")?;
    if bytes > *remaining {
        return Err("packed channel exceeds the preview cache budget. Increase the cache size or reduce the graph size.".into());
    }

    // Check the budget before starting any device readback or allocating a plane
    let image = output.as_image().ok_or("could not read the source image from the device")?;
    let mut samples = Vec::new();
    samples.try_reserve_exact(count).map_err(|error| error.to_string())?;
    for y in 0..i64::from(height) {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err("cancelled".into());
        }
        for x in 0..i64::from(width) {
            let pixel = image.get(x, y, false);
            if kind == Kind::Gray {
                samples.push(pixel[component]);
            } else {
                samples.extend_from_slice(&[pixel[0], pixel[1], if mask == "RGB" { pixel[2] } else { 0.0 }, 1.0]);
            }
        }
    }
    let image = Image::from_data(width, height, kind, samples, &craft_texture::Limits::default()).map_err(|error| error.to_string())?;
    *remaining -= bytes;
    Ok(NodeOutput::Image(image))
}

fn channel_plane<'a>(cooked: &'a materialcraft_eval::Cooked, node: NodeId, port: usize, mask: &'static str) -> Option<&'a NodeOutput> {
    if mask == "RGBA" {
        return cooked.nodes.get(&node)?.outputs.get(port);
    }
    cooked.material_planes.get(&(node, mask))?.as_ref().ok()
}

/// Prepare only the packed channels used by the active and pinned materials, once per mask.
pub(crate) fn prepare_planes(
    package: &Package,
    graph: usize,
    cooked: &mut materialcraft_eval::Cooked,
    previews: &[MaterialPreview],
    remaining: &mut usize,
    cancel: Option<&AtomicBool>,
) {
    if cooked.cancelled {
        return;
    }

    let automatic;
    let previews = if previews.is_empty() {
        automatic = [MaterialPreview::for_graph(package, graph)];
        &automatic[..]
    } else {
        previews
    };
    for preview in previews {
        for (channel, source) in preview.sources(package) {
            if source.graph != graph {
                continue;
            }
            let mask = mask_for(&source, package, channel);
            if mask == "RGBA" || cooked.material_planes.contains_key(&(source.node, mask)) {
                continue;
            }
            let result = cooked
                .nodes
                .get(&source.node)
                .and_then(|node| node.outputs.first())
                .ok_or_else(|| "missing source output".to_owned())
                .and_then(|output| extract(output, mask, remaining, cancel));
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                cooked.cancelled = true;
                return;
            }
            cooked.material_planes.insert((source.node, mask), result);
        }
    }
}

/// Scene units across a built-in mesh: a meter
const MESH_SIZE: f32 = 100.0;

impl Session {
    pub(crate) fn account_material_planes(&self) {
        let bytes = std::iter::once(&self.cooked).chain(self.material_cooked.values()).map(materialcraft_eval::Cooked::material_bytes).sum();
        self.cache.lock().unwrap_or_else(PoisonError::into_inner).set_material_bytes(bytes);
    }

    fn material_bindings(&self) -> BoundSources {
        let mut held = self.material_bindings.lock().unwrap_or_else(PoisonError::into_inner);
        let graphs = &self.pkg.graphs;
        if let Some(old) = held.as_ref()
            && old.preview == self.material_preview
            && old.graphs.len() == graphs.len()
            && old.graphs.iter().zip(graphs).all(|(snapshot, graph)| std::ptr::eq(snapshot.as_ptr(), &**graph))
        {
            return old.sources.clone();
        }
        let images = self.material_preview.sources(&self.pkg);
        let model = self.material_preview.preview_model(&self.pkg, &images);
        let scalars = self.material_preview.scalar_bindings(&self.pkg, &images);
        let bindings: Arc<[_]> = images
            .into_iter()
            .map(|(channel, source)| {
                let port = source.port_index(&self.pkg);
                let mask = mask_for(&source, &self.pkg, channel);
                Binding { channel, source, port, mask }
            })
            .collect();
        let sources = BoundSources { channels: bindings, scalars, model };
        *held = Some(MaterialBindings {
            preview: self.material_preview.clone(),
            graphs: graphs.iter().map(|graph| graph.weak_snapshot()).collect(),
            sources: sources.clone(),
        });
        sources
    }

    /// The shader to use while following the current material graph.
    pub fn preview_model(&self) -> Option<Shader> {
        self.material_bindings().model
    }

    /// The 3D view as it renders. With `physical_size` on, the material is sized by the physical
    /// size of the graph it comes from: a graph a meter wide covers the mesh once, one half a
    /// meter wide twice
    pub fn rendered_view3d(&self) -> crate::View3d {
        self.rendered_view3d_for(&self.material_preview, &self.pkg)
    }

    /// Apply the physical scale of the material displayed by a particular view.
    pub fn rendered_view3d_for(&self, material: &MaterialPreview, package: &Package) -> crate::View3d {
        let current = std::ptr::eq(package, &self.pkg);
        let (model, scalars) = if current && material == &self.material_preview {
            let bindings = self.material_bindings();
            (bindings.model, MaterialScalars::resolve(&bindings.scalars, self))
        } else {
            let images = material.sources(package);
            let scalars = if current { MaterialScalars::resolve(&material.scalar_bindings(package, &images), self) } else { MaterialScalars::default() };
            (material.preview_model(package, &images), scalars)
        };
        self.rendered_view3d_with_inputs(material, package, model, &scalars)
    }

    /// A pinned view retains its graph values alongside the images while another document is active.
    pub fn rendered_view3d_with_inputs(
        &self,
        material: &MaterialPreview,
        package: &Package,
        model: Option<Shader>,
        scalars: &MaterialScalars,
    ) -> crate::View3d {
        let mut view = self.view3d.clone();
        if view.follow_graph_model
            && let Some(model) = model
        {
            view.shader = model;
        }
        scalars.apply_to(&mut view);
        if !view.physical_size {
            return view;
        }

        let graph = material.graph.or_else(|| material.channels.values().next().map(|source| source.graph));
        let Some([width, height, _]) = graph.and_then(|index| package.graphs.get(index)).map(|graph| graph.physical_size) else { return view };

        // A graph without a physical size leaves the material as it is
        let (lowest, highest) = (*crate::View3d::REPEATS.start(), *crate::View3d::REPEATS.end());
        if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
            view.uv_scale = [(view.uv_scale[0] * MESH_SIZE / width).clamp(lowest, highest), (view.uv_scale[1] * MESH_SIZE / height).clamp(lowest, highest)];
        }
        view
    }

    /// Show a material graph on open, retaining the material while editing functions
    pub(crate) fn open_material_preview(&mut self) {
        if self.view_outputs_on_open && self.graph().is_ok_and(|graph| graph.function.is_none()) {
            self.material_preview = MaterialPreview::for_graph(&self.pkg, self.graph);
        }
        self.select_cooked_graph();
    }

    /// Node identifiers are local to a graph. Only a preview published for this graph can fill its editor.
    pub(crate) fn select_cooked_graph(&mut self) {
        if self.cooked_graph == Some(self.graph) {
            return;
        }

        self.preview_generation = self.preview_generation.wrapping_add(1);
        let selected = self.material_cooked.remove(&self.graph);
        let keep = self.material_preview.graphs();
        self.material_cooked.retain(|graph, _| keep.contains(graph));
        let old = std::mem::take(&mut self.cooked);
        if let Some(graph) = self.cooked_graph.take().filter(|graph| keep.contains(graph)) {
            self.material_cooked.insert(graph, old);
        }

        if let Some(cooked) = selected {
            self.cooked = cooked;
            self.cooked_graph = Some(self.graph);
        }
        self.account_material_planes();
    }

    pub(crate) fn clear_preview_results(&mut self) {
        self.preview_generation = self.preview_generation.wrapping_add(1);
        self.cooked = Default::default();
        self.cooked_graph = None;
        self.material_cooked.clear();
        self.account_material_planes();
    }

    /// Published pixels can change between edits when a background cook finishes.
    pub fn preview_generation(&self) -> u64 {
        self.preview_generation
    }

    /// Release results no longer needed by either preview panel without disturbing the editor.
    pub fn retain_background_previews(&mut self, graphs: &BTreeSet<usize>) {
        let previous = self.material_cooked.len();
        self.material_cooked.retain(|graph, _| graphs.contains(graph));
        if self.material_cooked.len() != previous {
            self.account_material_planes();
            self.preview_generation = self.preview_generation.wrapping_add(1);
        }
    }

    pub fn material_image(&self, source: &MaterialSource) -> Option<&Image> {
        self.material_output(source)?.as_image()
    }

    /// The cooked port of an explicit channel source, including a device-resident image.
    pub fn material_output(&self, source: &MaterialSource) -> Option<&NodeOutput> {
        let port = source.port_index(&self.pkg)?;
        let cooked = self.preview_cooked(source.graph)?;
        cooked.nodes.get(&source.node)?.outputs.get(port)
    }

    /// Material view of this port, with its channel-specific component mask applied.
    pub fn channel_output(&self, channel: MaterialChannel, source: &MaterialSource) -> Option<&NodeOutput> {
        channel_plane(self.preview_cooked(source.graph)?, source.node, source.port_index(&self.pkg)?, mask_for(source, &self.pkg, channel))
    }

    /// A failed extraction is distinct from waiting for the next worker result.
    pub fn channel_error(&self, channel: MaterialChannel, source: &MaterialSource) -> Option<&str> {
        let mask = mask_for(source, &self.pkg, channel);
        self.preview_cooked(source.graph)?.material_planes.get(&(source.node, mask))?.as_ref().err().map(String::as_str)
    }

    /// Last published preview for a graph in the active package, including additional displayed graphs.
    pub fn preview_cooked(&self, graph: usize) -> Option<&materialcraft_eval::Cooked> {
        if self.cooked_graph == Some(graph) { Some(&self.cooked) } else { self.material_cooked.get(&graph) }
    }

    /// Assigned image channels, including sources outside the open graph
    pub fn material_maps(&self) -> Vec<(&'static str, &Image)> {
        self.material_bindings()
            .channels
            .iter()
            .filter_map(|binding| {
                let cooked = self.preview_cooked(binding.source.graph)?;
                Some((binding.channel.id(), channel_plane(cooked, binding.source.node, binding.port?, binding.mask)?.as_image()?))
            })
            .collect()
    }

    /// Nodes in this graph assigned to the material, including while their images are cooking.
    pub fn material_source_nodes(&self, graph: usize) -> BTreeSet<NodeId> {
        self.material_bindings().channels.iter().filter(|binding| binding.source.graph == graph).map(|binding| binding.source.node).collect()
    }

    /// Unmasked channels retain the original device-backed pixels.
    pub fn material_outputs(&self) -> Vec<(&'static str, &NodeOutput)> {
        self.material_bindings()
            .channels
            .iter()
            .filter_map(|binding| {
                let cooked = self.preview_cooked(binding.source.graph)?;
                let output = channel_plane(cooked, binding.source.node, binding.port?, binding.mask)?;
                output.image_info()?;
                Some((binding.channel.id(), output))
            })
            .collect()
    }

    /// A source's identity, selected port and cooked content
    pub fn material_source_key(&self, source: &MaterialSource) -> u64 {
        self.source_key_at(source, source.port_index(&self.pkg), "RGBA")
    }

    pub fn channel_source_key(&self, channel: MaterialChannel, source: &MaterialSource) -> u64 {
        self.source_key_at(source, source.port_index(&self.pkg), mask_for(source, &self.pkg, channel))
    }

    fn source_key_at(&self, source: &MaterialSource, port: Option<usize>, mask: &'static str) -> u64 {
        let cooked = self.preview_cooked(source.graph);
        let result = cooked.and_then(|cooked| cooked.nodes.get(&source.node));
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (source, port, mask, result.map(|result| result.key)).hash(&mut hash);
        if mask != "RGBA" {
            // The same source pixels can have a pending, failed or available plane.
            cooked.and_then(|cooked| cooked.material_planes.get(&(source.node, mask))).map(Result::is_ok).hash(&mut hash);
        }
        hash.finish()
    }

    /// The current source and cook key for one assignment, as used for displacement.
    pub fn material_channel_key(&self, channel: MaterialChannel) -> Option<u64> {
        let bindings = self.material_bindings();
        let binding = bindings.channels.iter().find(|binding| binding.channel == channel)?;
        Some(self.source_key_at(&binding.source, binding.port, binding.mask))
    }

    /// Assignment and cooked content both invalidate the rendered preview
    pub fn material_key(&self) -> u64 {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        let bindings = self.material_bindings();
        MaterialScalars::resolve(&bindings.scalars, self).hash(&mut hash);
        for binding in bindings.channels.iter() {
            (binding.channel, self.source_key_at(&binding.source, binding.port, binding.mask)).hash(&mut hash);
        }
        hash.finish()
    }
}
