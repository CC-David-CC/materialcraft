//! Package-local template references use document and graph path. The path stays
//! stable while editing nodes and never resolves to the graph at a stale index.
use super::{STARTERS, Starter, starter};
use crate::{GraphTarget, Result, Session, commands::bad, folder_path};
use materialcraft_core::{Graph, MAX_SIZE_LOG2, Package};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub id: String,
    pub label: String,
    pub description: String,
    pub category: String,
    pub section: String,
    pub material_model: String,
    pub kind: &'static str,
    pub graph_type: String,
    pub aspect: Option<[u32; 2]>,
    pub capabilities: &'static [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<TemplateSource>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateSource {
    pub document: u64,
    pub package: String,
    pub path: String,
    pub icon: String,
    pub material_model: String,
    pub size: Option<[u32; 2]>,
}

impl From<&Starter> for CatalogEntry {
    fn from(entry: &Starter) -> Self {
        Self {
            id: entry.id.into(),
            label: entry.label.into(),
            description: entry.description.into(),
            category: entry.category.into(),
            section: entry.section.into(),
            material_model: entry.material_model.into(),
            kind: entry.kind,
            graph_type: entry.graph_type.into(),
            aspect: entry.aspect,
            capabilities: entry.capabilities,
            source: None,
        }
    }
}

impl CatalogEntry {
    fn local(document: u64, package: &Package, graph: &Graph) -> Self {
        let path = graph.sbs_path();
        let size = graph.function.is_none().then(|| graph.size.map(|power| 1_u32 << power.min(MAX_SIZE_LOG2)));
        let aspect = size.map(|[x, y]| [x / x.min(y), y / x.min(y)]);
        Self {
            id: format!("local:{document}:{path}"),
            label: graph.display_name().into(),
            description: graph.template.description.clone(),
            category: if graph.template.category.is_empty() { "Package templates".into() } else { graph.template.category.clone() },
            section: format!("{} (#{document})", package.name),
            material_model: graph.material_model.clone(),
            kind: if graph.function.is_some() { "function" } else { "material" },
            graph_type: graph.attributes.graph_type.clone(),
            aspect,
            capabilities: &["localCopy"],
            source: Some(TemplateSource {
                document,
                package: package.name.clone(),
                path,
                icon: graph.icon.clone(),
                material_model: graph.material_model.clone(),
                size,
            }),
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            "function" => "Function",
            "package" => "Package",
            _ => "Material",
        }
    }

    pub fn linked_height(&self, width: u32) -> u32 {
        let [w, h] = self.aspect.unwrap_or([1, 1]);
        (width / w.max(1)).saturating_mul(h).clamp(1, 1 << MAX_SIZE_LOG2)
    }
}

pub fn catalog(session: &Session) -> Vec<CatalogEntry> {
    let mut entries: Vec<_> = STARTERS.iter().map(CatalogEntry::from).collect();
    for (document, package, _, _) in session.open_packages() {
        entries.extend(package.graphs.iter().filter(|graph| graph.template.enabled).map(|graph| CatalogEntry::local(document, package, graph)));
    }
    entries
}

pub(crate) fn resolve(session: &Session, id: &str) -> Result<(CatalogEntry, Option<GraphTarget>)> {
    if let Some(card) = starter(id) {
        return Ok((card.into(), None));
    }
    let unknown = || bad("file.new", format!("Unknown or unavailable template `{id}`"));
    let (document, path) = id.strip_prefix("local:").and_then(|key| key.split_once(':')).ok_or_else(unknown)?;
    let document = document.parse().map_err(|_| unknown())?;
    let package = session.package(document)?;
    let (index, graph) = package.graph_by_name(path).filter(|(_, g)| g.template.enabled && g.sbs_path() == path).ok_or_else(unknown)?;
    Ok((CatalogEntry::local(document, package, graph), Some(GraphTarget { document, graph: index })))
}

/// Localize all dependencies before touching the destination. A copy should
/// continue working after its source is closed, renamed, or edited.
pub(crate) fn instantiate(session: &Session, source: GraphTarget, destination: &Package, folder: &str, name: &str) -> Result<Package> {
    let mut copied = materialcraft_formats::material::template_source(source.package(session)?, source.graph)?;
    let mut occupied = destination.clone();
    let mut paths = BTreeMap::new();
    // The copy walker emits children first, so allocate the root's name before its helpers.
    for graph in copied.graphs.iter_mut().rev() {
        let previous = graph.sbs_path();
        graph.name = if graph.folder.is_empty() { name.to_owned() } else { folder_path::unique(&occupied, folder, folder_path::name(&graph.name)?) };
        folder_path::name(&graph.name)?;
        graph.folder = folder.into();
        paths.insert(previous, graph.sbs_path());
        occupied.graphs.push(graph.clone());
    }
    crate::graph_references::remap(&mut copied, &paths);

    // Resource identifiers are package-wide, even across resource subfolders.
    let mut taken: BTreeSet<_> = destination.resources.iter().map(|r| r.name.clone()).collect();
    let mut changes = BTreeMap::new();
    let mut urls = BTreeMap::new();
    for resource in &mut copied.resources {
        let original = resource.name.clone();
        let old_path = resource.sbs_path();
        let mut next = original.clone();
        let mut index = 0;
        loop {
            let name = folder_path::unique(&occupied, &resource.folder, &next);
            if taken.insert(name.clone()) {
                resource.name = name;
                break;
            }
            index += 1;
            next = format!("{original}_{index}");
        }
        changes.insert(original, resource.name.clone());
        urls.insert(old_path, resource.sbs_path());
    }
    crate::folder_commands::remap_resource_urls(&mut copied, &urls);
    for graph in &mut copied.graphs {
        let graph = &mut **graph;
        for name in graph.input_images.values_mut().chain(std::iter::once(&mut graph.icon)) {
            if let Some(new) = changes.get(name) {
                name.clone_from(new);
            }
        }
        for node in &mut graph.nodes {
            let field = match node.def.as_str() {
                "bitmap" | "svg" => "resource",
                "text" => "fontdata",
                _ => continue,
            };
            if let Some(materialcraft_core::Value::Text(name)) = node.params.get_mut(field)
                && let Some(new) = changes.get(name)
            {
                name.clone_from(new);
            }
        }
    }
    Ok(copied)
}
