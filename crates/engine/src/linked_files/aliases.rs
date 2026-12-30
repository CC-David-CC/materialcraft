//! Keep the author's spelling on each reference while cooks share the actual source file.
use materialcraft_core::{BaseParameter, DependencyAliases, DependencySite, FunctionGraph, MetadataEntry, Node, Package, Value};
use std::{collections::BTreeMap, sync::Arc};

fn records(package: &Package) -> impl Iterator<Item = &DependencyAliases> {
    std::iter::once(&package.dependency_aliases).chain(
        package.graphs.iter().flat_map(|graph| std::iter::once(&graph.dependency_aliases).chain(graph.nodes.iter().map(|node| &node.dependency_aliases))),
    )
}

pub(super) fn has_aliases(package: &Package) -> bool {
    records(package).any(Option::is_some)
}

pub(crate) fn alias_targets(package: &Package) -> BTreeMap<String, String> {
    records(package).flatten().flat_map(|rows| rows.iter()).map(|(_, alias, target)| (alias.clone(), target.clone())).collect()
}

pub(crate) fn apply_aliases(package: &mut Package, targets: &BTreeMap<String, String>) {
    if !targets.is_empty() {
        remap(package, Some(targets));
    }
}

pub(crate) fn restore_aliases(package: &mut Package) {
    if has_aliases(package) {
        remap(package, None);
    }
}

pub(crate) fn restore_private_aliases(package: &mut Package) -> materialcraft_formats::Result<()> {
    for key in materialcraft_formats::project::ProjectFiles::bundled_dependency_paths(package)? {
        if let Some(source) = package.dependencies.get_mut(&key)
            && has_aliases(source)
        {
            restore_aliases(Arc::make_mut(source));
        }
    }
    Ok(())
}

type Targets<'a> = Option<&'a BTreeMap<String, String>>;

fn replace(site: DependencySite, file: &mut String, records: &mut DependencyAliases, targets: Targets<'_>) {
    if let Some(targets) = targets {
        if file.starts_with("sbs://")
            && let Some(target) = targets.get(file)
        {
            let alias = std::mem::replace(file, target.clone());
            Arc::make_mut(records.get_or_insert_with(Arc::default)).push((site, alias, target.clone()));
        }
    } else if let Some(rows) = records
        && let Some((_, alias, _)) = rows.iter().find(|(key, _, target)| key == &site && target == file)
    {
        file.clone_from(alias);
    }
}

fn metadata(entries: &mut [MetadataEntry], records: &mut DependencyAliases, targets: Targets<'_>) {
    for (entry, item) in entries.iter_mut().enumerate() {
        if item.dependency().is_some() {
            replace(DependencySite::Metadata { entry }, &mut item.package, records, targets);
        }
    }
}

/// Commands replace the whole table. Follow unchanged rows across moves and deletions,
/// and keep the slot of an edited row even when its key is no longer unique.
pub(crate) fn edit_metadata(records: &mut DependencyAliases, before: &[MetadataEntry], after: &[MetadataEntry]) {
    let Some(rows) = records else { return };
    if !rows.iter().any(|(site, ..)| matches!(site, DependencySite::Metadata { .. })) {
        return;
    }

    let mut slots = BTreeMap::new();
    for (index, item) in after.iter().enumerate().rev() {
        if before.get(index) != Some(item)
            && let Some(file) = item.dependency()
        {
            slots.entry((&item.key, &item.value, file)).or_insert_with(Vec::new).push(index);
        }
    }
    let mut used = vec![false; after.len()];
    let mut moved = vec![None; before.len()];
    for (index, item) in before.iter().enumerate() {
        if after.get(index) == Some(item) {
            moved[index] = Some(index);
            used[index] = true;
        } else if let Some(file) = item.dependency()
            && let Some(next) = slots.get_mut(&(&item.key, &item.value, file)).and_then(Vec::pop)
        {
            moved[index] = Some(next);
            used[next] = true;
        }
    }
    Arc::make_mut(rows).retain_mut(|(site, _, file)| {
        let DependencySite::Metadata { entry } = site else { return true };
        if let Some(next) = moved.get(*entry).copied().flatten() {
            *entry = next;
            return true;
        }
        after.get(*entry).is_some_and(|item| !used[*entry] && item.dependency() == Some(file.as_str()))
    });
    if rows.is_empty() {
        *records = None;
    }
}

fn function(body: &mut FunctionGraph, site: impl Fn(u32) -> DependencySite, records: &mut DependencyAliases, targets: Targets<'_>) {
    for node in &mut body.nodes {
        if let Some(instance) = &mut node.instance {
            replace(site(node.id), &mut instance.package, records, targets);
        }
    }
}

// Use the same owners as graph.node.function. Changing a sibling function must not shift a link.
fn node_functions(owner: &mut Node, records: &mut DependencyAliases, targets: Targets<'_>) {
    for (&parameter, body) in &mut owner.base.functions {
        function(body, |node| DependencySite::BaseFunction { parameter, node }, records, targets);
    }
    for (parameter, body) in &mut owner.functions {
        function(body, |node| DependencySite::ParameterFunction { parameter: parameter.clone(), node }, records, targets);
    }
    for (key, value) in &mut owner.params {
        match value {
            Value::Function(body) => function(body, |node| DependencySite::DynamicFunction { parameter: key.clone(), node }, records, targets),
            Value::PatternGraph(pattern) => {
                for part in &mut pattern.nodes {
                    for (parameter, value) in &mut part.parameters {
                        if let Value::Function(body) = value {
                            function(
                                body,
                                |node| DependencySite::PatternFunction { owner: key.clone(), pattern: part.id, parameter: parameter.clone(), node },
                                records,
                                targets,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn remap(package: &mut Package, targets: Targets<'_>) {
    metadata(&mut package.metadata, &mut package.dependency_aliases, targets);
    if targets.is_none() {
        package.dependency_aliases = None;
    }
    for owner in &mut package.graphs {
        // Only copy shared graphs that actually contain affected links
        let affected = if let Some(targets) = targets {
            owner.instances().any(|instance| targets.contains_key(&instance.package))
                || owner.metadata.iter().filter_map(MetadataEntry::dependency).any(|file| targets.contains_key(file))
                || owner.nodes.iter().flat_map(|node| node.metadata_dependencies()).any(|file| targets.contains_key(file))
        } else {
            owner.dependency_aliases.is_some() || owner.nodes.iter().any(|node| node.dependency_aliases.is_some())
        };
        if !affected {
            continue;
        }

        let graph = &mut **owner;
        metadata(&mut graph.metadata, &mut graph.dependency_aliases, targets);
        if let Some(body) = &mut graph.function {
            function(body, |node| DependencySite::GraphFunction { node }, &mut graph.dependency_aliases, targets);
        }
        for (parameter, body) in [(BaseParameter::OutputSize, &mut graph.output_size_function), (BaseParameter::RandomSeed, &mut graph.seed_function)] {
            if let Some(body) = body {
                function(body, |node| DependencySite::BaseFunction { parameter, node }, &mut graph.dependency_aliases, targets);
            }
        }
        if targets.is_none() {
            graph.dependency_aliases = None;
        }

        for node in &mut graph.nodes {
            if targets.is_none() && node.dependency_aliases.is_none() {
                continue;
            }

            let mut records = node.dependency_aliases.take();
            if let Some(instance) = &mut node.instance {
                let source = node.params.get_mut("sbs_package").filter(|value| matches!(value, Value::Text(file) if *file == instance.package));
                replace(DependencySite::Instance, &mut instance.package, &mut records, targets);
                if let Some(Value::Text(file)) = source {
                    file.clone_from(&instance.package);
                }
            }
            if let Some(port) = &mut node.port_metadata
                && port.entries.iter().any(|item| item.dependency().is_some())
            {
                metadata(&mut Arc::make_mut(port).entries, &mut records, targets);
            }
            node_functions(node, &mut records, targets);
            if targets.is_some() {
                node.dependency_aliases = records;
            }
        }
    }
}
