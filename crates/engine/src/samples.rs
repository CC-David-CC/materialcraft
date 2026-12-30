//! Embedded MaterialCraft projects for the New dialog, CLI and headless sessions.
mod catalog;
mod starter;

use crate::{EngineError, Result};
pub use catalog::{CatalogEntry, TemplateSource, catalog};
pub(crate) use catalog::{instantiate, resolve};
use materialcraft_core::{Graph, Package};
use materialcraft_formats::project;
pub use starter::{CATEGORIES, STARTERS, Starter, starter};

/// Opaque sample cases for clients exercising the older material template API.
pub const TEMPLATES: &[(&str, &str)] = &[("empty", "Empty"), ("layered", "Base"), ("standard", "Metallic Roughness"), ("layered_direction", "Anisotropy")];

pub fn valid_name(name: &str) -> bool {
    crate::folder_path::name(name).is_ok()
}

/// Inspect the starter's root. Use `template_package` when cooking or saving to include resolved dependencies.
pub fn template(id: &str, name: &str, size_log2: u32) -> Result<Graph> {
    template_package(id, name, size_log2)?.graphs.pop().ok_or_else(|| EngineError::Other(format!("No root graph in template `{id}`")))
}

/// Build a single editable root with graph instances backed by shared library packages.
pub fn template_package(id: &str, name: &str, size_log2: u32) -> Result<Package> {
    let entry = starter(id).ok_or_else(|| EngineError::Other(format!("unknown template `{id}`")))?;
    let mut package = match entry.id {
        "package" => return Err(EngineError::Other("an empty package has no graph".into())),
        "function" | "empty" => {
            let mut package = Package::new(name);
            let mut graph = Graph::new(name);
            if entry.id == "function" {
                graph.function = Some(Default::default());
            }
            package.graphs.push(graph);
            package
        }
        _ => read_project(entry)?,
    };
    let graph = package.graph_mut(0)?;
    graph.name = name.into();
    // Use the new graph's own name in Explorer and graph tabs.
    graph.attributes.label.clear();
    if graph.function.is_none() {
        let side = size_log2.min(materialcraft_core::MAX_SIZE_LOG2);
        graph.size = [side, entry.linked_height(1 << side).ilog2()];
    }
    Ok(package)
}

/// Load the starter and its library links without granting filesystem access to loose references.
fn read_project(entry: &Starter) -> Result<Package> {
    let file = format!("{}.mcraft", entry.id);
    let identity = format!("starter://{file}");
    let archive = project::unpack(entry.archive)?;
    let mut read = project::read_files(&archive, &identity, None, &|_| None)?;
    let mut package = read.pkg;

    // Drop the root snapshot before attaching the shared library graphs
    package.dependencies.remove(&format!("{}{}", project::dependency_prefix(&identity), archive.entry));
    read.warnings.extend(crate::linked_files::load_scoped(&mut package, None, &|_| None));
    if !read.warnings.is_empty() {
        return Err(EngineError::Other(format!("Cannot load {file}: {}", read.warnings.join(", "))));
    }

    let [source] = package.graphs.as_slice() else {
        return Err(EngineError::Other(format!("Expected a single graph in {file}")));
    };

    let complete = |owner: &Package| {
        owner.resources.is_empty()
            && crate::linked_packages::references(owner).all(|path| path.starts_with("sbs://") && package.dependencies.contains_key(path))
            && owner.graphs.iter().flat_map(Graph::instances).all(|instance| {
                let target = if instance.package.is_empty() { Some(owner) } else { package.dependencies.get(&instance.package).map(AsRef::as_ref) };
                target.is_some_and(|package| package.graph_by_name(&instance.graph).is_some())
            })
    };
    if source.function.is_some() || !complete(&package) || !package.dependencies.values().all(|dependency| complete(dependency)) {
        return Err(EngineError::Other(format!("Expected a material graph with resolved library references in {file}")));
    }

    // Resolve instance labels and typed defaults as when opening the same project in a session
    let dependencies = std::mem::take(&mut package.dependencies);
    crate::linked_packages::interfaces(&mut package, &dependencies);
    package.dependencies = dependencies;
    Ok(package)
}
