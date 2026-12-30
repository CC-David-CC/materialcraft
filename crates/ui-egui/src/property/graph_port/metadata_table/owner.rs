use crate::MaterialCraftApp;
use materialcraft_engine::{
    GraphTarget,
    core::{MetadataEntry, NodeId},
};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Hash)]
pub(in crate::properties) enum Owner {
    Package(u64),
    Graph(GraphTarget),
    Port(GraphTarget, NodeId),
}

impl Owner {
    pub(super) fn document(self) -> u64 {
        match self {
            Self::Package(document) => document,
            Self::Graph(target) | Self::Port(target, _) => target.document,
        }
    }

    pub(super) fn entries(self, app: &MaterialCraftApp) -> Option<&[MetadataEntry]> {
        match self {
            Self::Package(document) => Some(&app.session.package(document).ok()?.metadata),
            Self::Graph(target) => Some(&target.get(&app.session).ok()?.metadata),
            Self::Port(target, id) => {
                let node = target.get(&app.session).ok()?.node(id).ok()?;
                Some(node.port_metadata.as_ref().map_or(&[][..], |metadata| metadata.entries.as_slice()))
            }
        }
    }

    pub(super) fn command(self) -> &'static str {
        match self {
            Self::Package(_) => "package.attributes",
            Self::Graph(_) => "graph.attributes",
            Self::Port(_, _) => super::super::COMMAND,
        }
    }

    pub(super) fn params(self, entries: &[MetadataEntry]) -> Value {
        match self {
            Self::Package(document) => json!({"document":document, "metadata":entries}),
            Self::Graph(target) => json!({"document":target.document,"graph":target.graph,"metadata":entries}),
            Self::Port(target, id) => json!({"document":target.document,"graph":target.graph,"id":id.0,"metadata":entries}),
        }
    }
}
