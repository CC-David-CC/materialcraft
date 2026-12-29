//! Package and resource attributes belong to the inspected document, including when it is inactive.
use crate::{
    Result, Session, cmd,
    commands::{CommandSpec, bad, has_package, strp},
};
use materialcraft_core::{MetadataEntry, Resource};
use serde_json::{Value, json};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!("package.properties", "Inspect package properties", [], None, "{document?}", has_package, |session, params| {
            inspect(session, document(session, params)?)
        }),
        cmd!(
            "package.attributes",
            "Package attributes",
            [],
            None,
            "{document?, name?, description?, metadata?: [{type, key, value, package?}]}",
            has_package,
            attributes
        ),
        cmd!(
            "resource.properties",
            "Inspect resource properties",
            [],
            None,
            "{document?, resource} includes image or mesh details",
            has_package,
            resource_properties
        ),
        cmd!(
            "resource.attributes",
            "Resource attributes",
            [],
            None,
            "{document?, resource, identifier?, label?, description?, author?, authorUrl?, tags?, category?, userData?, group?, hideInLibrary?}",
            has_package,
            resource_attributes
        ),
        cmd!(
            "resource.replace",
            "Replace resource",
            [],
            None,
            "{document?, resource, sourceResource or path} keeps graph references and validates the replacement first",
            has_package,
            replace_resource
        ),
    ]
}

pub(crate) fn document(session: &Session, params: &Value) -> Result<u64> {
    match params.get("document") {
        None | Some(Value::Null) => Ok(session.document_id),
        Some(id) => id.as_u64().ok_or_else(|| bad("package", "document must be an open document id")),
    }
}

impl Session {
    pub fn package_warnings(&self, document: u64) -> &[String] {
        if document == self.document_id { &self.load_warnings } else { self.documents.get(&document).map_or(&[], |other| other.load_warnings.as_slice()) }
    }

    /// The package shares its lookup table with the library, so only list authored references.
    pub fn package_references(&self, document: u64) -> Result<std::collections::BTreeSet<&str>> {
        Ok(crate::linked_packages::references(self.package(document)?).collect())
    }
}

pub(crate) fn inspect(session: &Session, document: u64) -> Result<Value> {
    let (_, package, path, modified) = session
        .open_packages()
        .into_iter()
        .find(|entry| entry.0 == document)
        .ok_or_else(|| bad("package.properties", "The inspected package is no longer open"))?;
    Ok(json!({
        "document": document, "name": package.name, "path": path, "modified": modified,
        "version": package.version, "formatVersion": package.format_version,
        "saveFormatVersion": materialcraft_formats::sbs::output_format_version(package.format_version.as_deref()),
        "description": package.description, "metadata": package.metadata,
        "dependencies": session.package_references(document)?,
        "folders": package.folder_paths(), "folderDescriptions": package.folder_descriptions,
        "warnings": session.package_warnings(document),
        "resources": package.resources.iter().map(summary).collect::<Vec<_>>()
    }))
}

fn summary(entry: &Resource) -> Value {
    json!({
        "name": entry.name, "folder": entry.folder, "file": entry.file, "source": entry.source,
        "description": entry.attributes.description, "attributes":entry.attributes, "kind": materialcraft_formats::resource_kind(&entry.file),
        "missing": entry.bytes.is_empty(), "bytes": entry.bytes.len()
    })
}

fn text<'a>(params: &'a Value, field: &str) -> Result<Option<&'a str>> {
    params
        .get(field)
        .map(|value| value.as_str().filter(|s| valid_text(s)).ok_or_else(|| bad("attributes", format!("{field} must be valid XML text"))))
        .transpose()
}

pub(crate) fn valid_text(value: &str) -> bool {
    value.chars().all(|c| matches!(c, '\n' | '\r' | '\t') || (c >= ' ' && !matches!(c, '\u{fffe}' | '\u{ffff}')))
}

fn attributes(session: &mut Session, params: &Value) -> Result<Value> {
    let document = document(session, params)?;
    let name = text(params, "name")?.map(crate::folder_path::name).transpose()?;
    let description = text(params, "description")?;
    let entries = params
        .get("metadata")
        .map(|value| {
            serde_json::from_value::<Vec<MetadataEntry>>(value.clone())
                .map_err(|_| bad("package.attributes", "expected metadata entries with type, key and value"))
        })
        .transpose()?;
    if name.is_none() && description.is_none() && entries.is_none() {
        return Err(bad("package.attributes", "supply name, description or metadata"));
    }

    // This placeholder is replaced with the file stem by the shared package reader
    if name == Some("Unsaved Package") {
        return Err(bad("package.attributes", "Choose a different package name"));
    }

    if let Some(entries) = &entries {
        for row in entries {
            if !valid_text(&row.key) || !valid_text(&row.value) || !valid_text(&row.package) || (!row.package.is_empty() && row.dependency().is_none()) {
                return Err(bad("package.attributes", "Invalid metadata text or resource reference"));
            }
        }
    }

    let key = (name.is_none() && description.is_none()).then_some("package-metadata");
    session.edit_package(document, "Package attributes", key, |package| {
        if let Some(name) = name {
            package.name = name.into();
        }
        if let Some(description) = description {
            package.description = description.into();
        }
        if let Some(entries) = entries {
            crate::linked_files::edit_metadata(&mut package.dependency_aliases, &package.metadata, &entries);
            package.metadata = entries;
        }
        Ok(json!({"document":document}))
    })
}

fn resource<'a>(session: &'a Session, params: &Value) -> Result<(u64, &'a Resource)> {
    let document = document(session, params)?;
    let name = strp(params, "resource").ok_or_else(|| bad("resource", "resource is required"))?;
    let resource = session.package(document)?.resource(name).ok_or_else(|| bad("resource", "Resource not found"))?;
    Ok((document, resource))
}

fn resource_properties(session: &mut Session, params: &Value) -> Result<Value> {
    let (document, resource) = resource(session, params)?;
    let mut data = summary(resource);
    data["document"] = json!(document);
    if !resource.bytes.is_empty() {
        match materialcraft_formats::resource_details(resource) {
            Ok(details) => data["details"] = json!(details),
            Err(error) => data["detailsError"] = json!(error.to_string()),
        }
    }
    Ok(data)
}

fn resource_attributes(session: &mut Session, params: &Value) -> Result<Value> {
    let (document, resource) = resource(session, params)?;
    let mut attributes = resource.attributes.clone();
    let identifier = text(params, "identifier")?.map(crate::folder_path::name).transpose()?;
    let mut supplied = identifier.is_some();
    for (field, slot) in [
        ("label", &mut attributes.label),
        ("description", &mut attributes.description),
        ("author", &mut attributes.author),
        ("authorUrl", &mut attributes.author_url),
        ("tags", &mut attributes.tags),
        ("category", &mut attributes.category),
        ("userData", &mut attributes.user_data),
        ("group", &mut attributes.group),
    ] {
        if let Some(value) = text(params, field)? {
            *slot = value.into();
            supplied = true;
        }
    }

    if let Some(value) = params.get("hideInLibrary") {
        if !matches!(
            materialcraft_formats::resource_kind(&resource.file),
            materialcraft_formats::ResourceKind::Bitmap | materialcraft_formats::ResourceKind::Svg
        ) {
            return Err(bad("resource.attributes", "Only bitmap and vector images can be added to the library"));
        }

        attributes.hide_in_library = value.as_bool().ok_or_else(|| bad("resource.attributes", "hideInLibrary must be a boolean"))?;
        supplied = true;
    }

    if !supplied {
        return Err(bad("resource.attributes", "Supply an identifier or a resource attribute"));
    }

    let name = resource.name.clone();
    let identifier = identifier.unwrap_or(&name);
    if name != identifier {
        let package = session.package(document)?;
        let destination = crate::folder_path::join(&resource.folder, identifier);
        if package.resource(identifier).is_some()
            || package.folder_paths().contains(&destination)
            || package.graphs.iter().any(|graph| graph.sbs_path() == destination)
        {
            return Err(bad("resource.attributes", "A resource or folder already has this name"));
        }
    } else if attributes == resource.attributes {
        return Ok(summary(resource));
    }

    session.edit_package(document, "Resource attributes", None, |package| {
        let target = package.resources.iter_mut().find(|item| item.name == name).ok_or_else(|| bad("resource.attributes", "Resource not found"))?;
        target.attributes = attributes;
        let old_path = target.sbs_path();
        target.name = identifier.to_owned();
        let updated = summary(target);
        if name != identifier {
            let paths = [(old_path, target.sbs_path())].into();
            crate::folder_commands::remap_resource_urls(package, &paths);
            rename_asset_references(package, &name, identifier);
        }
        Ok(updated)
    })
}

fn rename_asset_references(package: &mut materialcraft_core::Package, original: &str, replacement: &str) {
    use materialcraft_core::{Node, Value as Param};
    let field = |node: &Node| match node.def.as_str() {
        "bitmap" | "svg" => Some("resource"),
        "text" => Some("fontdata"),
        _ => None,
    };
    for graph in &mut package.graphs {
        if graph.icon == original {
            graph.icon = replacement.into();
        }
        if graph.input_images.values().any(|name| name == original) {
            for name in graph.input_images.values_mut().filter(|name| *name == original) {
                *name = replacement.into();
            }
        }
        // Avoid copying unrelated graph snapshots, and leave same-named instance parameters alone
        let affected = |node: &Node| field(node).is_some_and(|key| matches!(node.params.get(key),Some(Param::Text(name)) if name==original));
        if graph.nodes.iter().any(affected) {
            for node in graph.nodes.iter_mut().filter(|node| affected(node)) {
                if let Some(key) = field(node) {
                    node.params.insert(key.into(), Param::Text(replacement.into()));
                }
            }
        }
    }
}

fn replace_resource(session: &mut Session, params: &Value) -> Result<Value> {
    const COMMAND: &str = "resource.replace";
    let (document, resource) = resource(session, params)?;
    let name = resource.name.clone();

    let (file, source, bytes) = match (strp(params, "path"), strp(params, "sourceResource")) {
        (None, Some(other)) if other != name => {
            let replacement = session.package(document)?.resource(other).ok_or_else(|| bad(COMMAND, "Source resource not found"))?;
            (replacement.file.clone(), String::new(), replacement.bytes.clone())
        }
        (Some(path), None) => {
            #[cfg(target_arch = "wasm32")]
            return Err(bad(COMMAND, format!("Import {path} into the package first")));

            #[cfg(not(target_arch = "wasm32"))]
            {
                let path = std::path::Path::new(path).canonicalize().map_err(|e| bad(COMMAND, e.to_string()))?;
                let file = path.file_name().and_then(|file| file.to_str()).ok_or_else(|| bad(COMMAND, "Invalid file name"))?;
                let bytes = crate::linked_resource::read_regular(&path).map_err(|e| bad(COMMAND, e.to_string()))?;
                (materialcraft_formats::safe_file_name(file), path.to_string_lossy().into_owned(), materialcraft_core::ResourceBytes::new(bytes))
            }
        }
        _ => return Err(bad(COMMAND, "Choose one file or a different package resource")),
    };
    replace(session, document, &name, file, source, bytes)
}

/// Browser picks arrive with their bytes already read, with no local path.
pub fn replace_resource_bytes(session: &mut Session, document: u64, name: &str, file: &str, bytes: Vec<u8>) -> Result<Value> {
    replace(session, document, name, materialcraft_formats::safe_file_name(file), String::new(), materialcraft_core::ResourceBytes::new(bytes))
}

fn replace(session: &mut Session, document: u64, name: &str, file: String, source: String, bytes: materialcraft_core::ResourceBytes) -> Result<Value> {
    use materialcraft_formats::{ResourceKind, resource_kind};
    const COMMAND: &str = "resource.replace";
    let previous = session.package(document)?.resource(name).ok_or_else(|| bad(COMMAND, "Resource not found"))?;
    let kind = resource_kind(&previous.file);
    if kind != resource_kind(&file) || bytes.is_empty() {
        return Err(bad(COMMAND, "Choose a nonempty resource of the same type"));
    }

    match kind {
        ResourceKind::Mesh => {
            materialcraft_formats::mesh::load_mesh(&file, bytes.as_slice())?;
        }
        ResourceKind::Bitmap | ResourceKind::Svg => {
            materialcraft_formats::validate_image_replacement(&file, bytes.as_slice())?;
        }
        _ => return Err(bad(COMMAND, "This resource type cannot be replaced")),
    }
    session.edit_package(document, "Replace resource", None, |package| {
        let target = package.resources.iter_mut().find(|item| item.name == name).ok_or_else(|| bad(COMMAND, "Resource not found"))?;
        target.file = file;
        target.source = source;
        target.bytes = bytes;
        Ok(summary(target))
    })
}
