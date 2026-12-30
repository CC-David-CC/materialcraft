//! The node library. Each MaterialCraft or SBS package discovered outside the app's graph starter folder
//! is loaded once per process and lends its graphs: function graphs go under Functions (sorted by
//! their classification tags, with folder fallbacks), other graphs under the category their
//! attributes name (`library_category`); graphs marked hidden stay out. Native nodes, function operations,
//! FX-Map nodes and graph items fill the rest of the tree. A package whose titled frames are library
//! categories ("Filters - Blurs") can also lay the library out: each node inside a frame becomes an
//! entry in that category, listed as missing until a package provides it.

mod library_canvas;
mod library_entry;
mod library_item;
mod library_placement;
mod library_source;
pub use library_canvas::LibraryCanvas;
pub use library_entry::LibraryEntry;
pub use library_item::LibraryItem;
use library_placement::LibraryPlacement;

use materialcraft_core::{Package, PatternNodeKind};
use materialcraft_formats::sbs::{LayoutItem, library};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The library tree in display order: top-level categories and their sub-categories. The UI adds
/// Favorites above it
pub const CATEGORIES: &[(&str, &[&str])] = &[
    ("Graph items", &[]),
    ("Atomic nodes", &[]),
    ("FX-Map nodes", &[]),
    ("Function nodes", &["Constant", "Vector", "Variables", "Samplers", "Cast", "Operator", "Logical", "Comparison", "Function", "Control"]),
    ("Texture generators", &["Noises", "Patterns"]),
    ("Filters", &["Adjustments", "Blending", "Blurs", "Channels", "Effects", "Normal map", "Tiling", "Transforms"]),
    ("Material filters", &["1-click", "Effects", "Transforms", "Blending", "PBR utilities", "Scan processing"]),
    ("Mesh-based generators", &["Mask generators", "Weathering", "Utilities"]),
    ("Spline & Path tools", &["Spline tools", "Path tools"]),
    ("MCF functions", &["Primitives", "Operators", "Transforms"]),
    ("Functions", &["Color", "Comparison", "Constant", "Conversion", "Maths", "Parity", "Random", "Transformation", "Various", "Easings"]),
    ("3D view", &["HDRI environments", "HDRI tools"]),
    ("PBR materials", &["Bricks", "Concrete", "Fabric", "Ground", "Metal", "Paper", "Pavement", "Tiles", "Wood", "Stone"]),
    ("Values", &["Constant"]),
];

/// The current name of a library category that MaterialCraft renamed, for a saved choice or a request that still
/// uses the old spelling ("FxMap nodes" is now "FX-Map nodes").
pub fn current_category(name: &str) -> &str {
    if name == "FxMap nodes" { "FX-Map nodes" } else { name }
}

/// Older layouts name categories MaterialCraft has renamed: (old, current)
const RENAMED: &[(&str, &str)] = &[("SDF functions", "MCF functions")];

/// Words that place a material in a sub-category when its layout frame names only the top level
const SUB_KEYWORDS: &[(&str, &str, &[&str])] = &[
    ("PBR materials", "Bricks", &["brick"]),
    ("PBR materials", "Concrete", &["concrete", "cement"]),
    ("PBR materials", "Fabric", &["fabric", "cloth", "textile", "leather"]),
    ("PBR materials", "Ground", &["ground", "gravel", "soil", "sand", "dirt", "grass", "mud"]),
    ("PBR materials", "Metal", &["metal", "steel", "iron", "copper", "rust"]),
    ("PBR materials", "Paper", &["paper", "cardboard"]),
    ("PBR materials", "Pavement", &["pavement", "paving", "cobble", "asphalt"]),
    ("PBR materials", "Tiles", &["tile"]),
    ("PBR materials", "Wood", &["wood", "plank", "bark"]),
    ("PBR materials", "Stone", &["stone", "rock", "marble", "granite"]),
];

/// Category names packages use in their attributes, and the library category they mean
const PACKAGE_CATEGORIES: &[(&str, &str)] = &[
    ("Generator", "Texture generators"),
    ("Filter", "Filters"),
    ("Material Filter", "Material filters"),
    ("Material Filters", "Material filters"),
    ("Mesh Adaptive", "Mesh-based generators"),
    ("Splines & Paths", "Spline & Path tools"),
    ("Material", "PBR materials"),
    ("Scan", "Material filters/Scan processing"),
    ("SDF function", "MCF functions"),
    ("3D Function", "MCF functions"),
    ("3D Functions", "MCF functions"),
];

/// Tags that name a sub-category in other words: (tag, sub-category)
const TAG_SUB_CATEGORIES: &[(&str, &str)] = &[
    ("Noise", "Noises"),
    ("Pattern", "Patterns"),
    ("Blur", "Blurs"),
    ("Effect", "Effects"),
    ("Transformation", "Transforms"),
    ("Transform", "Transforms"),
    ("Primitive", "Primitives"),
    ("Operator", "Operators"),
    ("Splines", "Spline tools"),
    ("Paths", "Path tools"),
];

/// Tags that move a graph to another category whatever its own says: (tag, category)
const TAG_CATEGORIES: &[(&str, &str)] = &[("Mesh Adaptive", "Mesh-based generators/Utilities")];

/// Graphs whose attributes name no usable category: (graph identifier, category)
const GRAPH_CATEGORIES: &[(&str, &str)] = &[
    ("base_color_2_inputs", "Mesh-based generators/Utilities"),
    ("base_color_4_inputs", "Mesh-based generators/Utilities"),
    ("base_color_8_inputs", "Mesh-based generators/Utilities"),
    ("clamp", "Filters/Adjustments"),
    ("diffusion_uv", "Filters/Effects"),
    ("fibonacci_sphere", "Functions/Maths"),
    ("hemisphere", "Texture generators/Patterns"),
    ("normal_color", "Texture generators/Patterns"),
    ("quaternion_axis_angle", "Functions/Maths"),
    ("quaternion_multiply", "Functions/Maths"),
    ("quaternion_to_mat3", "Functions/Maths"),
    ("spot_emboss", "Filters/Effects"),
    ("vec3_rotate_by_quaternion", "Functions/Maths"),
];

/// Everything loaded from the library folder
#[derive(Debug, Default)]
pub struct NodeLibrary {
    /// Library packages (layouts excluded) and their own dependencies, by `sbs://` path
    pub packages: BTreeMap<String, Arc<Package>>,
    /// The `sbs://` files that laid the library out
    pub layouts: Vec<String>,
    pub warnings: Vec<String>,
    placements: Vec<LibraryPlacement>,
    sources: BTreeMap<String, library_source::LibrarySource>,
    layout_sources: BTreeMap<String, ([u8; 32], std::ops::Range<usize>)>,
    pub(crate) preview_revisions: crate::preview_fingerprint::PreviewRevisions,
}

mod shared_library;
use shared_library::SharedLibrary;

static SHARED: std::sync::LazyLock<SharedLibrary> = std::sync::LazyLock::new(SharedLibrary::default);

impl NodeLibrary {
    /// The process's library, loaded on first use
    pub fn shared() -> Arc<NodeLibrary> {
        SHARED.get(false, |_| Self::load(&library::files()))
    }

    /// Read the library folder again (after packages were added or changed on disk)
    pub fn reload() -> Arc<NodeLibrary> {
        SHARED.get(true, |previous| Self::load_with_previous(&library::files(), previous))
    }

    /// Load the supplied library paths in their declared order.
    pub fn load(files: &[String]) -> NodeLibrary {
        Self::load_with_previous(files, None)
    }

    fn load_with_previous(files: &[String], previous: Option<&Self>) -> NodeLibrary {
        let mut out = NodeLibrary::default();
        let mut seen = BTreeSet::new();
        let unique: Vec<_> = files.iter().filter(|uri| seen.insert(*uri)).collect();
        let read_package = library::package_reader();
        let load = |uri: &String| library_source::load(uri, previous, &read_package);

        #[cfg(not(target_arch = "wasm32"))]
        let loaded: Vec<_> = {
            use rayon::prelude::*;

            // Use a separate pool so a cook worker can wait for the library safely
            const MAX_PARSERS: usize = 8;
            let workers = rayon::current_num_threads().min(crate::CookResources::available_threads() as usize).min(unique.len()).min(MAX_PARSERS);
            if workers > 1
                && let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads(workers).build()
            {
                pool.install(|| unique.par_iter().map(|uri| load(uri)).collect())
            } else {
                unique.iter().map(|uri| load(uri)).collect()
            }
        };
        #[cfg(target_arch = "wasm32")]
        let loaded = unique.iter().map(|uri| load(uri));

        for (uri, result) in unique.iter().copied().zip(loaded) {
            match result {
                Ok(library_source::Loaded::Package(package, source)) => {
                    out.warnings.extend(source.warnings.iter().cloned());
                    out.packages.extend(source.dependencies.clone());
                    out.sources.insert(uri.clone(), source);
                    out.packages.insert(uri.clone(), package);
                }
                Ok(library_source::Loaded::Layout(layout, digest)) => {
                    let start = out.placements.len();
                    out.placements.extend(layout);
                    out.layout_sources.insert(uri.clone(), (digest, start..out.placements.len()));
                    out.layouts.push(uri.clone());
                }
                Err(error) => out.warnings.push(format!("Library package {uri}: {error}")),
            }
        }

        let mut registry = Package::new("Library");
        registry.dependencies = std::mem::take(&mut out.packages);
        let pending = registry.dependencies.keys().cloned().collect();
        out.warnings.extend(crate::linked_files::load_references(&mut registry, pending));
        out.packages = registry.dependencies;

        // Package identities stay distinct while equal immutable resource payloads share storage
        let mut buffers = BTreeMap::<u64, materialcraft_core::ResourceBytes>::new();
        for package in out.packages.values().filter(|package| Arc::strong_count(package) > 1) {
            for resource in &package.resources {
                buffers.entry(resource.bytes.content_hash()).or_insert_with(|| resource.bytes.clone());
            }
        }
        for package in out.packages.values_mut().filter_map(Arc::get_mut) {
            for resource in &mut package.resources {
                match buffers.get(&resource.bytes.content_hash()) {
                    Some(bytes) if bytes == &resource.bytes => resource.bytes = bytes.clone(),
                    _ => {
                        buffers.insert(resource.bytes.content_hash(), resource.bytes.clone());
                    }
                }
            }
        }

        out
    }

    /// Every entry, resolved against `dependencies` (a session's loaded packages): layout
    /// placements first, then graph items and native nodes no layout placed, then graphs of
    /// `sbs://` packages no layout placed
    pub fn entries(&self, dependencies: &BTreeMap<String, Arc<Package>>) -> Vec<LibraryEntry> {
        let mut out = Vec::new();
        let mut ids = BTreeSet::new();
        let mut placed_graphs = BTreeSet::new();
        let mut push = |out: &mut Vec<LibraryEntry>, mut entry: LibraryEntry| {
            // Reroute nodes are placed through the shared Graph items entry
            if matches!(&entry.item, LibraryItem::Operation { operation } if operation == "passthrough")
                || matches!(&entry.item, LibraryItem::Pattern { kind: PatternNodeKind::Dot })
                || matches!(&entry.item, LibraryItem::Node { def } if def == "dot" && entry.category != "Graph items")
            {
                return;
            }

            // The same node may sit in two categories; the id keeps each placement apart
            if !ids.insert(entry.id.clone()) {
                entry.id = format!("{}@{}", entry.id, entry.category);
                if !ids.insert(entry.id.clone()) {
                    return;
                }
            }

            out.push(entry);
        };

        for (item, category) in [(LibraryItem::Comment, "Comment"), (LibraryItem::Frame, "Frame"), (LibraryItem::Pin, "Pin")] {
            let id = format!("item:{}", category.to_ascii_lowercase());
            push(&mut out, entry(id, category, "Graph items", "", item, None));
        }

        push(&mut out, entry("node:dot".into(), "Dot node", "Graph items", "A reroute point for wires.", LibraryItem::Node { def: "dot".into() }, None));
        for (_, filename) in materialcraft_geom::view::ENVIRONMENTS {
            let item = LibraryItem::Environment { file: (*filename).into() };
            push(
                &mut out,
                entry(format!("environment:{filename}"), filename, "3D view/HDRI environments", "Drop onto the 3D view to set its environment.", item, None),
            );
        }

        for placement in &self.placements {
            if let LayoutItem::Instance { package, graph, .. } | LayoutItem::FunctionInstance { package, graph } = &placement.item {
                placed_graphs.insert((package.clone(), graph.clone()));
            }
            if let Some(entry) = resolve(placement, dependencies) {
                push(&mut out, entry);
            }
        }

        let listed: BTreeSet<String> = out.iter().map(|entry| entry.id.clone()).collect();
        for definition in materialcraft_nodes::catalog() {
            let id = format!("node:{}", definition.id);
            if definition.id == "graph_instance" || listed.contains(&id) {
                continue;
            }

            let item = LibraryItem::Node { def: definition.id.into() };

            // Graph inputs and outputs sit with the atomic nodes; Graph items holds annotations and the Dot
            let category =
                if matches!(definition.id, "input_color" | "input_grayscale" | "input_value" | "output") { "Atomic nodes" } else { definition.category };
            push(&mut out, entry(id, definition.label, category, definition.description, item, None));
        }

        for operation in materialcraft_nodes::function::FUNCTIONS {
            let id = format!("function:{}", operation.id);
            if operation.id == "passthrough" || listed.contains(&id) {
                continue;
            }

            let category = category_path("Function nodes", Some(operation.category));
            push(&mut out, entry(id, operation.label, &category, "", LibraryItem::Operation { operation: operation.id.into() }, None));
        }

        for kind in PatternNodeKind::ALL.into_iter().filter(|kind| *kind != PatternNodeKind::Dot) {
            let id = format!("pattern:{}", kind.native_id());
            push(&mut out, entry(id, kind.label(), "FX-Map nodes", "", LibraryItem::Pattern { kind }, None));
        }

        for (path, package) in dependencies.iter().filter(|(path, _)| path.starts_with("sbs://")) {
            for resource in &package.resources {
                let attributes = &resource.attributes;
                if attributes.hide_in_library
                    || !matches!(
                        materialcraft_formats::resource_kind(&resource.file),
                        materialcraft_formats::ResourceKind::Bitmap | materialcraft_formats::ResourceKind::Svg
                    )
                {
                    continue;
                }

                let item = LibraryItem::ImageResource {
                    package: path.clone(),
                    resource: resource.name.clone(),
                    file: resource.file.clone(),
                    author: attributes.author.clone(),
                    tags: attributes.tags.clone(),
                    user_data: attributes.user_data.clone(),
                };
                let label = if attributes.label.is_empty() { &resource.name } else { &attributes.label };
                let category = if attributes.category.is_empty() { "Other" } else { &attributes.category };
                let missing = resource.bytes.is_empty().then(|| "Missing resource".to_string());
                push(&mut out, entry(format!("image:{path}#{}", resource.sbs_path()), label, category, &attributes.description, item, missing));
            }

            // Loose functions beside material graphs are those graphs' helpers
            let helpers_hidden = package.graphs.iter().any(|graph| graph.function.is_none());
            for graph in &package.graphs {
                let name = graph.sbs_path();
                if graph.attributes.hide_in_library || placed_graphs.contains(&(path.clone(), name.clone())) {
                    continue;
                }

                if graph.function.is_some() {
                    for category in function_categories(graph, helpers_hidden) {
                        let placement = LibraryPlacement { category, item: LayoutItem::FunctionInstance { package: path.clone(), graph: name.clone() } };
                        if let Some(entry) = resolve(&placement, dependencies) {
                            push(&mut out, entry);
                        }
                    }
                    continue;
                }

                let placement = if graph.nodes.iter().any(|node| node.def == "output") {
                    let category = library_category(graph).unwrap_or_else(|| "Other".into());
                    LibraryPlacement { category, item: LayoutItem::Instance { package: path.clone(), graph: name, outputs: Vec::new() } }
                } else {
                    continue;
                };

                if let Some(entry) = resolve(&placement, dependencies) {
                    push(&mut out, entry);
                }
            }
        }

        out
    }
}

/// Build an entry with a canvas derived from its item kind.
fn entry(id: String, label: &str, category: &str, description: &str, item: LibraryItem, missing: Option<String>) -> LibraryEntry {
    let canvas = item.canvas();
    LibraryEntry { id, label: label.into(), category: category.into(), description: description.into(), item, canvas, missing, warning: None }
}

/// A layout item as an entry, its label and availability taken from the loaded packages
fn resolve(placement: &LibraryPlacement, dependencies: &BTreeMap<String, Arc<Package>>) -> Option<LibraryEntry> {
    let category = placement.category.as_str();
    Some(match &placement.item {
        LayoutItem::Atomic { node: Some(def), .. } | LayoutItem::Node(def) => {
            let definition = materialcraft_nodes::find(def)?;
            entry(format!("node:{def}"), definition.label, category, definition.description, LibraryItem::Node { def: def.to_string() }, None)
        }
        LayoutItem::Atomic { filter, node: None } => {
            let item = LibraryItem::Node { def: filter.clone() };
            entry(format!("atomic:{filter}"), &humanize(filter), category, "", item, Some(format!("The atomic `{filter}` node is not in MaterialCraft yet")))
        }
        LayoutItem::Operation(operation) => {
            let definition = materialcraft_nodes::function::FUNCTIONS.iter().find(|definition| definition.id == operation);
            let label = definition.map_or_else(|| humanize(operation), |definition| definition.label.to_string());
            let missing = definition.is_none().then(|| format!("The `{operation}` function node is not in MaterialCraft yet"));
            entry(format!("function:{operation}"), &label, category, "", LibraryItem::Operation { operation: operation.clone() }, missing)
        }
        LayoutItem::Instance { package, graph, .. } | LayoutItem::FunctionInstance { package, graph } => {
            let function = matches!(placement.item, LayoutItem::FunctionInstance { .. });
            let source = dependencies.get(package).and_then(|source| source.graph_by_name(graph)).map(|(_, graph)| graph);
            let source = source.filter(|source| source.function.is_some() == function);
            let label = source.map_or_else(|| humanize(graph), |source| source.display_name().to_string());
            let description = source.map(|source| source.attributes.description.clone()).unwrap_or_default();
            let missing = source.is_none().then(|| format!("Not in MaterialCraft yet: needs {graph} from {package}"));
            let item = if function {
                LibraryItem::FunctionInstance { package: package.clone(), graph: graph.clone() }
            } else {
                LibraryItem::Instance { package: package.clone(), graph: graph.clone() }
            };
            let mut out = entry(format!("{package}#{graph}"), &label, category, &description, item, missing);
            out.category = sub_category(category, graph);
            out.warning = source
                .and_then(|source| source.function.as_ref())
                .filter(|function| function.output.is_none() || function.nodes.iter().any(|node| node.missing.is_some()))
                .map(|_| "This function uses nodes MaterialCraft does not have yet".to_string());
            out
        }

        // A bitmap anywhere but the 3D view stands for the atomic Bitmap node, not its image
        LayoutItem::Bitmap { .. } if !category.starts_with("3D view") => {
            let definition = materialcraft_nodes::find("bitmap")?;
            entry("node:bitmap".into(), definition.label, category, definition.description, LibraryItem::Node { def: "bitmap".into() }, None)
        }
        LayoutItem::Bitmap { resource } => {
            let name = resource.rsplit('/').next().unwrap_or(resource);
            let missing = Some(format!("Not in MaterialCraft yet: the {} image is not bundled", humanize(name)));
            entry(format!("bitmap:{resource}"), &humanize(name), category, "", LibraryItem::Bitmap { resource: resource.clone() }, missing)
        }
    })
}

/// The categories of a layout's frames, and what each places
fn placements(frames: &[materialcraft_formats::sbs::LayoutFrame]) -> Vec<LibraryPlacement> {
    let mut out = Vec::new();
    for frame in frames {
        let native = frame.items.iter().any(|item| matches!(item, LayoutItem::Operation(_)));
        let Some(category) = frame_category(&frame.title, frame.function, native) else { continue };
        out.extend(frame.items.iter().map(|item| LibraryPlacement { category: category.clone(), item: item.clone() }));
    }
    out
}

/// Letters and digits, lower case: "Spline &amp; Path Tools", "spline & path tools" and
/// "Spline-and-path tools" differ, but "1 click" and "1-click" match
fn key(text: &str) -> String {
    text.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// `Top/Sub` for a frame title. Graph frames read "Top - Sub" (or "Top"); function frames name
/// only the sub-category, under Function nodes when they hold native operations and Functions
/// otherwise
pub fn frame_category(title: &str, function: bool, native_operations: bool) -> Option<String> {
    if function {
        let top = if native_operations { "Function nodes" } else { "Functions" };
        let (_, subs) = CATEGORIES.iter().find(|(name, _)| *name == top)?;
        let sub = subs.iter().find(|sub| key(sub) == key(title))?;
        return Some(category_path(top, Some(sub)));
    }

    let (top, sub) = title.split_once(" - ").map_or((title, None), |(top, sub)| (top, Some(sub)));
    let top = RENAMED.iter().find(|(old, _)| key(old) == key(top)).map_or(top, |(_, current)| current);
    let (top, subs) = CATEGORIES.iter().find(|(name, _)| key(name) == key(top))?;
    match sub {
        None => Some((*top).to_string()),
        Some(sub) => subs.iter().find(|name| key(name) == key(sub)).map(|sub| category_path(top, Some(sub))),
    }
}

/// A category text from a graph's attributes, when it names a library category
fn known_category(text: &str) -> Option<String> {
    let mut parts = text.split('/');
    let top = parts.next()?;
    let (top, subs) = CATEGORIES.iter().find(|(name, _)| key(name) == key(top))?;

    // A sub-category the tree doesn't have names no category ("Functions/colorValues" is a folder)
    let sub = match parts.next() {
        None => None,
        Some(sub) => Some(*subs.iter().find(|name| key(name) == key(sub))?),
    };
    Some(category_path(top, sub))
}

/// The library category a graph's attributes place it in: its category names the top level, in the
/// tree's words or a package's, and its first matching tag the sub-category
fn library_category(graph: &materialcraft_core::Graph) -> Option<String> {
    let attributes = &graph.attributes;
    let tags = || attributes.tags.split([',', ';']).map(str::trim).filter(|tag| !tag.is_empty());
    let named = |table: &[(&str, &str)], text: &str| table.iter().find(|(name, _)| key(name) == key(text)).map(|(_, category)| (*category).to_string());

    if let Some(category) = named(GRAPH_CATEGORIES, graph.sbs_path().rsplit('/').next().unwrap_or_default()) {
        return Some(category);
    }

    if let Some(category) = tags().find_map(|tag| named(TAG_CATEGORIES, tag)) {
        return Some(category);
    }

    let category = named(PACKAGE_CATEGORIES, &attributes.category).or_else(|| known_category(&attributes.category))?;
    if category.contains('/') {
        return Some(category);
    }

    let (top, subs) = CATEGORIES.iter().find(|(name, _)| *name == category)?;
    let sub = tags().find_map(|tag| {
        let tag = TAG_SUB_CATEGORIES.iter().find(|(name, _)| key(name) == key(tag)).map_or(tag, |(_, sub)| sub);
        subs.iter().find(|sub| key(sub) == key(tag))
    });
    Some(sub.map_or_else(|| sub_category(top, &graph.sbs_path()), |sub| category_path(top, Some(sub))))
}

/// Function tags select filters; explicit category paths and package paths remain fallbacks. With
/// `helpers_hidden`, a function that names no category outside the `Functions` folder is not listed
fn function_categories(graph: &materialcraft_core::Graph, helpers_hidden: bool) -> Vec<String> {
    let subcategories = CATEGORIES.iter().find(|(name, _)| *name == "Functions").map_or(&[][..], |(_, subcategories)| *subcategories);
    let mut categories = Vec::new();
    for tag in graph.attributes.tags.split([',', ';']) {
        let tag = key(tag);
        let tag = if tag == "easing" { "easings" } else { tag.as_str() };
        if let Some(subcategory) = subcategories.iter().find(|subcategory| key(subcategory) == tag) {
            let category = category_path("Functions", Some(subcategory));
            if !categories.contains(&category) {
                categories.push(category);
            }
        }
    }

    if categories.is_empty() {
        let path = graph.sbs_path();
        match library_category(graph) {
            Some(category) => categories.push(category),
            None if helpers_hidden && !path.starts_with("Functions/") => {}
            None => categories.push(function_category(&path)),
        }
    }

    categories
}

/// Join a top-level category with its optional subcategory.
fn category_path(top: &str, sub: Option<&str>) -> String {
    match sub {
        Some(sub) => format!("{top}/{sub}"),
        None => top.to_string(),
    }
}

/// The sub-category a graph's name suggests, for layouts that name only a top level
fn sub_category(category: &str, graph: &str) -> String {
    if category.contains('/') {
        return category.to_string();
    }

    let name = graph.rsplit('/').next().unwrap_or(graph).to_ascii_lowercase();
    SUB_KEYWORDS
        .iter()
        .find(|(top, _, words)| *top == category && words.iter().any(|word| name.contains(word)))
        .map_or_else(|| category.to_string(), |(top, sub, _)| category_path(top, Some(sub)))
}

/// Function graphs whose name decides their Functions sub-category
const FUNCTION_NAMES: &[(&str, &str)] = &[
    ("Pi", "Constant"),
    ("2Pi", "Constant"),
    ("deg_to_rad", "Conversion"),
    ("Degrees_to_Turn", "Conversion"),
    ("Curve_Function", "Various"),
    ("Roughness", "Various"),
];
/// Name prefixes that decide a function graph's sub-category
const FUNCTION_PREFIXES: &[(&str, &str)] = &[("Equality_", "Comparison"), ("NotEqual_", "Comparison")];
/// Library folders (below `Functions/`) and the Functions sub-category of the graphs in them; the
/// first folder that holds the graph wins
const FUNCTION_FOLDERS: &[(&str, &str)] = &[
    ("colorValues", "Color"),
    ("Tonemappers", "Color"),
    ("easings", "Easings"),
    ("Math/Parity", "Parity"),
    ("Random", "Random"),
    ("Ranges", "Conversion"),
    ("typeConverters", "Conversion"),
    ("Transforms", "Transformation"),
    ("switch", "Various"),
    ("Various", "Various"),
    ("Cycles", "Various"),
    ("Math", "Maths"),
];

/// The Functions sub-category of a function graph, from its path in the library package
/// (`Functions/Math/Pi` → `Functions/Constant`); `Functions` when nothing matches
pub fn function_category(path: &str) -> String {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let folder = folder.strip_prefix("Functions").map_or(folder, |rest| rest.trim_start_matches('/'));
    let sub = FUNCTION_NAMES
        .iter()
        .find(|(known, _)| *known == name)
        .or_else(|| FUNCTION_PREFIXES.iter().find(|(prefix, _)| name.starts_with(prefix)))
        .or_else(|| FUNCTION_FOLDERS.iter().find(|(known, _)| folder == *known || folder.strip_prefix(known).is_some_and(|rest| rest.starts_with('/'))))
        .map(|(_, sub)| *sub);
    category_path("Functions", sub)
}

/// A readable label from an SBS identifier: `3D_perlin_noise` → "3D Perlin Noise"
pub fn humanize(identifier: &str) -> String {
    const WORDS: &[(&str, &str)] = &[
        ("2d", "2D"),
        ("3d", "3D"),
        ("acescg", "ACEScg"),
        ("ao", "AO"),
        ("bnw", "BnW"),
        ("hdr", "HDR"),
        ("hdri", "HDRI"),
        ("hq", "HQ"),
        ("id", "ID"),
        ("mg", "MG"),
        ("pbr", "PBR"),
        ("rgb", "RGB"),
        ("rgba", "RGBA"),
        ("rgb-a", "RGB-A"),
        ("srgb", "sRGB"),
        ("uv", "UV"),
    ];
    let name = identifier.rsplit('/').next().unwrap_or(identifier);
    name.split(['_', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            if let Some((_, known)) = WORDS.iter().find(|(from, _)| *from == lower) {
                return (*known).to_string();
            }

            let mut chars = word.chars();
            chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
#[path = "node_library.test.rs"]
mod tests;
