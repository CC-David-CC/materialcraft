//! Preserve the spelling and surrounding expression when a value input changes its identifier.
use crate::{Result, commands::bad};
use materialcraft_core::{Graph, NodeId};
use materialcraft_eval::identifier;
use std::{ops::Range, sync::Arc};

pub(super) fn update(graph: &mut Graph, id: NodeId, previous: &str, next: Option<&str>, command: &str) -> Result<()> {
    if graph.node(id)?.def != "input_value"
        || graph.exposed.iter().any(|input| input.id == previous)
        || graph.nodes.iter().any(|other| other.id != id && other.def == "input_value" && identifier(other) == previous)
    {
        return Ok(());
    }

    for input in &mut graph.exposed {
        if let Some(changed) = rewrite(&input.visible_if, previous, next, command)? {
            input.visible_if = changed;
        }
    }
    for port in &mut graph.nodes {
        if (next.is_some() || port.id != id)
            && let Some(metadata) = &mut port.port_metadata
            && let Some(changed) = rewrite(&metadata.visible_if, previous, next, command)?
        {
            Arc::make_mut(metadata).visible_if = changed;
        }
    }
    Ok(())
}

fn identifier_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

// Return the name span and full accessor length, consuming quoted names even if they contain "input.".
fn accessor(text: &str) -> Option<(Range<usize>, usize)> {
    if let Some(rest) = text.strip_prefix('.') {
        let end = 1 + rest.find(|c| !identifier_char(c)).unwrap_or(rest.len());
        return (end > 1).then_some((1..end, end));
    }
    let quoted = text.strip_prefix('[')?.trim_start();
    let quote = quoted.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let (name, tail) = quoted[1..].split_once(quote)?;
    let rest = tail.trim_start().strip_prefix(']')?;
    let start = text.len() - quoted.len() + 1;
    Some((start..start + name.len(), text.len() - rest.len()))
}

fn references<'a>(condition: &'a str, id: &'a str) -> impl Iterator<Item = (Range<usize>, Range<usize>)> + 'a {
    let mut consumed = 0;
    condition.match_indices("input").filter_map(move |(index, _)| {
        if index < consumed || condition[..index].ends_with(identifier_char) {
            return None;
        }
        let text = condition[index + "input".len()..].trim_start();
        let (name, length) = accessor(text)?;
        let start = condition.len() - text.len();
        consumed = start + length;
        (&text[name.clone()] == id).then_some((start..consumed, start + name.start..start + name.end))
    })
}

pub(crate) fn visibility_depends_on(graph: &Graph, id: &str) -> bool {
    let declarations = graph.exposed.iter().map(|input| &input.visible_if);
    let ports = graph.nodes.iter().filter_map(|node| node.port_metadata.as_ref().map(|metadata| &metadata.visible_if));
    declarations.chain(ports).any(|condition| references(condition, id).next().is_some())
}

fn rewrite(condition: &str, previous: &str, next: Option<&str>, command: &str) -> Result<Option<String>> {
    let mut output = String::new();
    let mut copied = 0;
    for (access, name) in references(condition, previous) {
        let next = next.ok_or_else(|| bad(command, format!("Update the Visible if conditions that use {previous} before removing it.")))?;
        let can_reuse = match condition[..name.start].chars().next_back() {
            Some('.') => next.chars().all(identifier_char),
            Some(quote) => !next.contains(quote),
            None => false,
        };
        if can_reuse {
            output.push_str(&condition[copied..name.start]);
            output.push_str(next);
            copied = name.end;
        } else {
            let quote = ['"', '\''].into_iter().find(|&c| !next.contains(c)).ok_or_else(|| bad(command, "Choose an identifier that Visible if can quote."))?;
            output.push_str(&condition[copied..access.start]);
            output.push_str(&format!("[{quote}{next}{quote}]"));
            copied = access.end;
        }
    }
    if copied == 0 {
        return Ok(None);
    }
    output.push_str(&condition[copied..]);
    Ok(Some(output))
}
