//! The search of a material graph's nodes.

use materialcraft_core::{FunctionGraph, FunctionNode, Graph, Node, NodeId, Package, PatternNode, Value};
use std::collections::{HashMap, HashSet};

/// How many graphs deep a recursive search looks, which a file that nests its graphs without end cannot pass.
const MAX_DEPTH: usize = 32;

/// What to search a graph's nodes for, and how.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeSearch {
    /// Lowercase, without the blanks around it
    query: String,
    /// A node also matches when a node inside it does: in its functions, its FX-Map or the graph it instances
    recursive: bool,
    /// Also look for abbreviations and mistyped names.
    fuzzy: bool,
    /// A toolbar abbreviation can skip letters within one word of a displayed name.
    within_word: bool,
}

/// Whether an instanced graph matches at a given depth in this search.
type Seen = HashMap<(usize, usize, usize), bool>;

impl NodeSearch {
    /// Material graph inputs share one choice in the type filter.
    pub fn material_type_id(def: &str) -> &str {
        match def {
            "input_color" | "input_grayscale" | "input_value" => "input",
            _ => def,
        }
    }

    /// Match a material type filter or an exact catalog id supplied by automation.
    pub fn matches_material_type(node: &Node, kind: Option<&str>) -> bool {
        let def = if node.instance.is_some() { "graph_instance" } else { node.def.as_str() };
        kind.is_none_or(|kind| kind == def || kind == Self::material_type_id(def))
    }

    pub fn new(query: &str, recursive: bool, fuzzy: bool) -> Self {
        Self { query: query.trim().to_lowercase(), recursive, fuzzy, within_word: false }
    }

    /// The toolbar finds abbreviated words. Command callers may abbreviate across word boundaries too.
    pub fn finder(query: &str, recursive: bool, fuzzy: bool) -> Self {
        Self { within_word: true, ..Self::new(query, recursive, fuzzy) }
    }

    /// Look for a substring, or in fuzzy mode an abbreviation or a name with one mistyped letter.
    pub fn matches_text(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        if text.contains(&self.query) {
            return true;
        }

        if !self.fuzzy {
            return false;
        }

        let abbreviated = |name: &str| {
            let mut letters = name.chars();
            self.query.chars().filter(|letter| !letter.is_whitespace()).all(|wanted| letters.any(|letter| letter == wanted))
        };
        if self.within_word {
            text.split(|c: char| !c.is_alphanumeric()).any(|word| abbreviated(word) || one_typo(&self.query, word)) || one_typo(&self.query, &text)
        } else {
            abbreviated(&text) || one_typo(&self.query, &text)
        }
    }

    /// The nodes of `graph`, a graph of `package`, whose name (label or node type), a variable they read or UID
    /// matches. An empty query matches every node.
    pub fn matches(&self, package: &Package, graph: &Graph) -> HashSet<NodeId> {
        let mut seen = Seen::new();
        let found =
            |node: &&Node| node.id.0.to_string() == self.query || self.node(node) || self.recursive && self.inside(package, package, node, &mut seen, 0);
        graph.nodes.iter().filter(found).map(|node| node.id).collect()
    }

    fn node(&self, node: &Node) -> bool {
        self.query.is_empty() || names(node).any(|name| self.matches_text(name)) || variables(node).any(|name| self.matches_text(name))
    }

    /// Whether a node inside `node` matches. `current` is the package that holds it and `registry` the open one, which
    /// keeps the packages every instance refers to.
    fn inside(&self, registry: &Package, current: &Package, node: &Node, seen: &mut Seen, depth: usize) -> bool {
        if depth >= MAX_DEPTH {
            return false;
        }

        if functions(node).any(|function| self.function(function, depth)) || patterns(node).any(|name| self.matches_text(name)) {
            return true;
        }

        let source = match &node.instance {
            Some(instance) if !instance.package.is_empty() => registry.dependencies.get(&instance.package).map(AsRef::as_ref),
            _ => Some(current),
        };

        let Some((package, (index, graph))) = source.zip(instanced(node)).and_then(|(package, name)| Some((package, package.graph_by_name(name)?))) else {
            return false;
        };

        // A graph reached later can have more levels left to search
        let key = (std::ptr::from_ref(package) as usize, index, depth);
        if let Some(found) = seen.get(&key) {
            return *found;
        }

        let found = graph.nodes.iter().any(|node| self.node(node) || self.inside(registry, package, node, seen, depth + 1))
            || graph.function.as_ref().is_some_and(|function| self.function(function, depth + 1));
        seen.insert(key, found);
        found
    }

    /// Match a function card by its UID, operation, label or variable. Recursive mode also checks its source.
    pub fn matches_function_node(&self, node: &FunctionNode) -> bool {
        node.id.to_string() == self.query
            || self.matches_text(&node.op)
            || self.matches_text(materialcraft_nodes::function::node_label(node))
            || matches!(&node.value, Some(Value::Text(name)) if self.matches_text(name))
            || self.recursive && matches!(&node.source, Some(Ok(source)) if self.function(source, 0))
    }

    /// Match a pattern card and the variables it reads. Recursive mode includes its parameter functions.
    pub fn matches_pattern_node(&self, node: &PatternNode) -> bool {
        node.id.to_string() == self.query
            || self.matches_text(node.kind.native_id())
            || self.matches_text(node.kind.label())
            || node.parameters.values().any(|value| {
                let Value::Function(function) = value else { return false };
                function.nodes.iter().filter_map(crate::function_variables::variable_name).any(|name| self.matches_text(name))
                    || self.recursive && self.function(function, 0)
            })
    }

    fn function(&self, function: &FunctionGraph, depth: usize) -> bool {
        let matches = |node: &FunctionNode| {
            self.matches_text(materialcraft_nodes::function::node_label(node))
                || matches!(&node.value, Some(Value::Text(name)) if self.matches_text(name))
                || matches!(&node.source, Some(Ok(source)) if self.function(source, depth + 1))
        };
        depth < MAX_DEPTH && function.nodes.iter().any(matches)
    }
}

/// A single substitution or adjacent transposition. Only a short name gets typo matching; comparing the
/// common suffix takes one linear pass and allocates no edit-distance table.
fn one_typo(query: &str, name: &str) -> bool {
    const MAX_BYTES: usize = 256;
    if query.len() > MAX_BYTES || name.len() > MAX_BYTES || query.chars().take(3).count() < 3 {
        return false;
    }

    let (mut query, mut name) = (query.chars(), name.chars());
    while let (Some(left), Some(right)) = (query.next(), name.next()) {
        if left != right {
            return query.clone().eq(name.clone()) || query.next() == Some(right) && name.next() == Some(left) && query.eq(name);
        }
    }
    false
}

/// The name of the graph `node` instances.
fn instanced(node: &Node) -> Option<&str> {
    node.instance.as_ref().map(|instance| instance.graph.as_str()).or_else(|| match node.params.get("graph") {
        Some(Value::Text(name)) => Some(name.as_str()),
        _ => None,
    })
}

/// The names a node goes by: its label, its node type and the graph it instances.
fn names(node: &Node) -> impl Iterator<Item = &str> {
    let definition = materialcraft_nodes::find(&node.def).map(|definition| definition.label);
    let instance = node.instance.iter().flat_map(|instance| [instance.graph.as_str(), instance.label.as_str()]);
    [node.label.as_str(), node.def.as_str()].into_iter().chain(definition).chain(instance)
}

/// The variables a node reads: the inputs it is bound to, and the names its functions' get operations take.
fn variables(node: &Node) -> impl Iterator<Item = &str> {
    let read = functions(node).flat_map(|function| &function.nodes).filter(|node| node.op.starts_with("get_")).filter_map(|node| match &node.value {
        Some(Value::Text(name)) => Some(name.as_str()),
        _ => None,
    });
    node.bindings.values().map(String::as_str).chain(read)
}

/// The functions a node holds: its own, its parameters' and those of its FX-Map's nodes.
fn functions(node: &Node) -> impl Iterator<Item = &FunctionGraph> {
    node.base.functions.values().chain(node.functions.values()).chain(node.params.values().flat_map(parameter_functions))
}

/// The functions a parameter value holds: a function, or the parameter functions of a pattern graph's nodes.
fn parameter_functions(value: &Value) -> Vec<&FunctionGraph> {
    fn function(value: &Value) -> Option<&FunctionGraph> {
        if let Value::Function(function) = value { Some(function.as_ref()) } else { None }
    }

    match value {
        Value::PatternGraph(pattern) => pattern.nodes.iter().flat_map(|node| node.parameters.values()).filter_map(function).collect(),
        value => function(value).into_iter().collect(),
    }
}

/// The names of a node's FX-Map nodes.
fn patterns(node: &Node) -> impl Iterator<Item = &'static str> {
    node.params
        .values()
        .filter_map(|value| if let Value::PatternGraph(pattern) = value { Some(pattern) } else { None })
        .flat_map(|pattern| pattern.nodes.iter().map(|node| node.kind.label()))
}
