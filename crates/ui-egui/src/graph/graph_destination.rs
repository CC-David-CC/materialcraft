use crate::{MaterialCraftApp, function::FunctionTarget, i18n::tr};
use materialcraft_engine::core::{BaseParameter, Graph, NodeId, Package, Value};
use serde_json::json;

/// One editor reachable from a graph header segment.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum GraphDestination {
    Root,
    GraphBase(BaseParameter),
    Function { owner: NodeId, target: FunctionTarget },
    Pattern(NodeId),
    Reference(NodeId),
}

impl GraphDestination {
    pub(super) fn icon(&self, graph: &Graph) -> &'static str {
        match self {
            Self::Pattern(_) => "mc-node-fx-map",
            Self::GraphBase(_) | Self::Function { .. } => "mc-function",
            _ if graph.function.is_some() => "mc-function-graph",
            _ => "mc-graph",
        }
    }

    /// The source package path (empty for a local instance) and graph index of this reference.
    pub(super) fn reference<'a>(&self, id: NodeId, package: &Package, graph: &'a Graph) -> Option<(&'a str, usize)> {
        if let Some(function) = self.function(graph) {
            let instance = function.node(u32::try_from(id.0).ok()?)?.instance.as_ref()?;
            let source = if instance.package.is_empty() { package } else { package.dependencies.get(&instance.package)? };
            return Some((&instance.package, source.graph_by_name(&instance.graph)?.0));
        }

        let node = graph.node(id).ok()?;
        Some((node.instance.as_ref().map_or("", |instance| &instance.package), package.instance_graph(node)?.0))
    }

    pub(super) fn label(&self, package: &Package, graph: &Graph) -> String {
        match self {
            Self::Root => graph.display_name().to_owned(),
            Self::GraphBase(parameter) => tr(parameter.label()).to_owned(),
            Self::Pattern(owner) | Self::Reference(owner) => graph.node(*owner).map_or_else(|_| owner.0.to_string(), super::node_label),
            Self::Function { owner, target } => {
                let Ok(node) = graph.node(*owner) else { return target.parameter().to_owned() };
                if let FunctionTarget::Pattern { node: id, parameter } = target
                    && let Some(Value::PatternGraph(pattern)) = node.params.get("pattern")
                    && let Some(child) = pattern.nodes.iter().find(|child| child.id == *id)
                {
                    let parameter = materialcraft_engine::nodes::pattern::definition(child.kind)
                        .and_then(|def| def.params.iter().find(|p| p.id == parameter))
                        .map_or(parameter.as_str(), |p| p.label);
                    return format!("{} [{}]", tr(parameter), tr(child.kind.label()));
                }

                let parameter = match target {
                    FunctionTarget::Base(base) => tr(base.label()).to_owned(),
                    FunctionTarget::Dynamic(id) => {
                        materialcraft_engine::nodes::ParameterDescriptor::for_node(package, node, id).map_or_else(|| id.clone(), |p| tr(&p.label).to_owned())
                    }
                    _ => materialcraft_engine::nodes::find(&node.def)
                        .and_then(|def| def.param(target.parameter()))
                        .map_or_else(|| target.parameter().to_owned(), |p| tr(p.label).to_owned()),
                };
                format!("{parameter} [{}]", super::node_style::default_node_label(node))
            }
        }
    }

    fn function<'a>(&self, graph: &'a Graph) -> Option<&'a materialcraft_engine::core::FunctionGraph> {
        match self {
            Self::Root => graph.function.as_ref(),
            Self::GraphBase(parameter) => materialcraft_engine::FunctionGraphTarget::GraphBase { parameter: *parameter }.in_graph(graph).ok(),
            Self::Function { owner, target } => target.command_target(Some(*owner)).and_then(|target| target.in_graph(graph).ok()),
            _ => None,
        }
    }

    pub(super) fn exists(&self, graph: &Graph) -> bool {
        match self {
            Self::Pattern(id) => {
                graph.node(*id).is_ok_and(|node| node.def == "fx_map" && node.params.get("pattern").is_none_or(|value| matches!(value, Value::PatternGraph(_))))
            }
            Self::GraphBase(_) | Self::Function { .. } => self.function(graph).is_some(),
            Self::Root => true,
            Self::Reference(_) => false,
        }
    }

    pub(super) fn owner(&self, parent: &Self, graph: &Graph) -> Option<crate::properties::OwnerProperties> {
        use crate::properties::OwnerProperties;
        match self {
            Self::Root => None,
            Self::GraphBase(parameter) => Some(OwnerProperties::GraphBase(*parameter)),
            Self::Function { owner, target: FunctionTarget::Pattern { node, .. } } => Some(OwnerProperties::Pattern { owner: *owner, node: *node }),
            Self::Reference(id) if parent.function(graph).is_some() => {
                let target = match parent {
                    Self::Root => materialcraft_engine::FunctionGraphTarget::Graph,
                    Self::GraphBase(parameter) => materialcraft_engine::FunctionGraphTarget::GraphBase { parameter: *parameter },
                    Self::Function { owner, target } => target.command_target(Some(*owner))?,
                    _ => return None,
                };

                Some(OwnerProperties::Function { target, node: u32::try_from(id.0).ok()? })
            }
            Self::Reference(id) | Self::Pattern(id) | Self::Function { owner: id, .. } => Some(OwnerProperties::Material(*id)),
        }
    }

    pub(super) fn owner_type<'a>(&self, parent: &Self, graph: &'a Graph) -> Option<super::NodeType<'a>> {
        use crate::properties::OwnerProperties;
        match self.owner(parent, graph)? {
            OwnerProperties::GraphBase(_) => None,
            OwnerProperties::Material(id) => Some(super::NodeType::Material(&graph.node(id).ok()?.def)),
            OwnerProperties::Pattern { owner, node } => {
                let Value::PatternGraph(pattern) = graph.node(owner).ok()?.params.get("pattern")? else { return None };
                Some(super::NodeType::Pattern(pattern.nodes.iter().find(|candidate| candidate.id == node)?.kind))
            }
            OwnerProperties::Function { target, node } => {
                let node = target.in_graph(graph).ok()?.node(node)?;
                Some(super::NodeType::Function(if node.instance.is_some() { "instance" } else { &node.op }))
            }
        }
    }

    pub(super) fn open(&self, app: &mut MaterialCraftApp, ctx: &egui::Context) {
        match self {
            Self::Root => {}
            Self::GraphBase(parameter) => super::subgraph_navigation::open_graph_base(app, materialcraft_engine::GraphTarget::active(&app.session), *parameter),
            Self::Pattern(owner) => {
                app.run("graph.select", json!({"ids":[owner]}));
                super::actions::invoke(app, ctx, "graph.node.edit", &json!({}));
            }
            Self::Function { owner, target } => {
                if let FunctionTarget::Pattern { node, .. } = target {
                    if let Some(editor) = &mut app.pattern_editor {
                        editor.selection = vec![*node];
                        editor.inspected_node = Some(*node);
                    }
                } else {
                    app.run("graph.select", json!({"ids":[owner]}));
                }
                super::subgraph_navigation::open_function(app, *owner, target.clone());
            }
            Self::Reference(id) => {
                if app.function_editor.is_none() && app.session.graph().is_ok_and(|g| g.function.is_some()) {
                    app.function_editor = Some(crate::function::FunctionEditor::standalone(app.session.graph));
                }

                if app.function_editor.is_some() {
                    super::actions::invoke(app, ctx, "ui.function.openReference", &json!({"id":id}));
                } else {
                    app.run("graph.select", json!({"ids":[id]}));
                    super::actions::invoke(app, ctx, "graph.node.edit", &json!({}));
                }
            }
        }
    }
}
