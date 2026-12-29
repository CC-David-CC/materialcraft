use crate::{Result, Session, commands::bad};
use materialcraft_core::{BaseParameter, FunctionGraph, NodeId, Value};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FunctionGraphTarget {
    #[default]
    Graph,
    /// A material graph's own driver, independent of every node's base settings.
    GraphBase {
        parameter: BaseParameter,
    },
    Parameter {
        node: NodeId,
        parameter: String,
    },
    Dynamic {
        node: NodeId,
        parameter: String,
    },
    Base {
        node: NodeId,
        parameter: BaseParameter,
    },
    Pattern {
        owner: NodeId,
        node: u32,
        parameter: String,
    },
}

impl FunctionGraphTarget {
    pub fn owner(&self) -> Option<NodeId> {
        match self {
            Self::Parameter { node, .. } | Self::Dynamic { node, .. } | Self::Base { node, .. } => Some(*node),
            Self::Pattern { owner, .. } => Some(*owner),
            Self::Graph | Self::GraphBase { .. } => None,
        }
    }

    pub fn variables(&self, session: &Session, id: u32) -> Result<Vec<crate::FunctionVariable>> {
        self.variables_in(session.graph()?, id)
    }

    pub fn variables_in(&self, document: &materialcraft_core::Graph, id: u32) -> Result<Vec<crate::FunctionVariable>> {
        crate::function_variables::suggestions(self, document, id)
    }

    /// The scope this target's functions run in.
    pub fn scope(&self, session: &Session) -> materialcraft_nodes::function::FunctionScope {
        session.graph().map(|document| self.scope_in(document)).unwrap_or_default()
    }

    pub fn scope_in(&self, document: &materialcraft_core::Graph) -> materialcraft_nodes::function::FunctionScope {
        crate::function_variables::variable_scope(self, document)
    }

    /// All function targets accept the native catalog, including samplers for processor image inputs.
    pub fn available_operations(&self, _session: &Session) -> impl Iterator<Item = &'static materialcraft_nodes::function::FunctionDefinition> + use<> {
        materialcraft_nodes::function::FUNCTIONS.iter()
    }

    pub fn current<'a>(&self, session: &'a Session) -> Result<&'a FunctionGraph> {
        self.in_graph(session.graph()?)
    }

    /// Resolve the function relative to its owning graph.
    pub fn in_graph<'a>(&self, document: &'a materialcraft_core::Graph) -> Result<&'a FunctionGraph> {
        let value = match self {
            Self::Graph => return document.function.as_ref().ok_or_else(|| bad("graph.function.edit", "no Function Graph is open")),
            Self::GraphBase { parameter } => {
                if document.function.is_some() {
                    return Err(bad("graph.function.edit", "choose a material graph for a graph base function"));
                }
                let driver = match parameter {
                    BaseParameter::RandomSeed => &document.seed_function,
                    BaseParameter::OutputSize => &document.output_size_function,
                    _ => return Err(bad("graph.function.edit", "choose randomseed or outputsize")),
                };
                return driver.as_ref().ok_or_else(|| bad("graph.function.edit", format!("missing graph {} function", parameter.identifier())));
            }
            Self::Dynamic { node, parameter } => {
                return document.node(*node)?.functions.get(parameter).ok_or_else(|| bad("graph.function.edit", "missing parameter function"));
            }

            Self::Base { node, parameter } => {
                return document.node(*node)?.base.functions.get(parameter).ok_or_else(|| bad("graph.function.edit", "missing base parameter function"));
            }

            Self::Parameter { node, parameter } => {
                let node = document.node(*node)?;
                node.params.get(parameter).or_else(|| materialcraft_nodes::find(&node.def)?.param(parameter).map(|parameter| &parameter.default))
            }
            Self::Pattern { owner, node, parameter } => {
                let Some(Value::PatternGraph(graph)) = document.node(*owner)?.params.get("pattern") else {
                    return Err(bad("graph.function.edit", "missing FX-Map graph"));
                };

                graph.nodes.iter().find(|candidate| candidate.id == *node).and_then(|node| node.parameters.get(parameter))
            }
        };

        match value {
            Some(Value::Function(graph)) => Ok(graph),
            _ => Err(bad("graph.function.edit", "missing function")),
        }
    }

    pub(crate) fn replace(&self, session: &mut Session, function: FunctionGraph) -> Result<()> {
        self.replace_in(session.graph_mut()?, function)
    }

    pub(crate) fn replace_in(&self, document: &mut materialcraft_core::Graph, function: FunctionGraph) -> Result<()> {
        self.in_graph(document)?;
        match self {
            Self::Graph => document.function = Some(function),
            Self::GraphBase { parameter } => Self::set_graph_base(document, *parameter, Some(function))?,
            Self::Dynamic { node, parameter } => {
                let owner = document.node_mut(*node)?;
                owner.bindings.remove(parameter);
                owner.functions.insert(parameter.clone(), function);
            }
            Self::Base { node, parameter } => {
                document.node_mut(*node)?.base.functions.insert(*parameter, function);
            }
            Self::Parameter { node, parameter } => {
                document.node_mut(*node)?.params.insert(parameter.clone(), Value::Function(Box::new(function)));
            }
            Self::Pattern { owner, node, parameter } => {
                let Some(Value::PatternGraph(graph)) = document.node_mut(*owner)?.params.get_mut("pattern") else {
                    return Err(bad("graph.function.edit", "missing FX-Map graph"));
                };

                let node = graph.nodes.iter_mut().find(|candidate| candidate.id == *node).ok_or_else(|| bad("graph.function.edit", "missing FX-Map node"))?;
                node.parameters.insert(parameter.clone(), Value::Function(Box::new(function)));
            }
        }
        Ok(())
    }

    /// Changing or removing the driver never overwrites its stored literal or inheritance mode.
    pub(crate) fn set_graph_base(graph: &mut materialcraft_core::Graph, parameter: BaseParameter, driver: Option<FunctionGraph>) -> Result<()> {
        match parameter {
            BaseParameter::RandomSeed => graph.seed_function = driver,
            BaseParameter::OutputSize => graph.output_size_function = driver,
            _ => return Err(bad("graph.baseFunction", "choose randomseed or outputsize")),
        }
        Ok(())
    }
}
