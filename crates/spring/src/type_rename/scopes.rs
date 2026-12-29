//! The variables of a file, and which of them a name in it means.

use std::ops::Range;

use fg_extension::{Walk, walk_tree};
use tree_sitter::Node;

use super::references::is_argument_name;
use super::source::{Source, around, called_name, declared_name, enclosing_type, first_name, is_name_node};
use crate::KOTLIN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// Of a type, be it by its constructor.
    Field,
    /// A record's, or a property outside of any type.
    Exposed,
    Parameter,
    Local,
}

/// A declared variable.
pub(super) struct Variable<'t> {
    pub kind: Kind,
    pub name: Range<usize>,
    /// Where the name alone means it.
    pub scope: Range<usize>,
    /// The type as written.
    pub written: Option<Node<'t>>,
    pub value: Option<Node<'t>>,
    /// What has its modifiers and annotations.
    pub declaration: Node<'t>,
    /// The function or the type it belongs to.
    pub owner: Option<Node<'t>>,
}

/// What a name in the code means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Meaning {
    /// The variable with this index.
    Variable(usize),
    /// Something that this file does not declare.
    Unknown,
    /// Maybe a field called so: the receiver's type is not known.
    MaybeField,
    /// What another type has under that name.
    Other,
}

pub(super) struct Scopes<'s, 'a> {
    pub source: &'s Source<'a>,
    pub variables: Vec<Variable<'s>>,
}

impl<'s, 'a> Scopes<'s, 'a> {
    pub fn new(source: &'s Source<'a>) -> Self {
        let mut variables = Vec::new();
        walk_tree(source.tree.root_node(), |node, _| {
            // A Java `var` says nothing of the type.
            let is_told = |written: &Node| &source.text[written.byte_range()] != "var";
            variables.extend(declared_by(node).into_iter().map(|variable| Variable { written: variable.written.filter(is_told), ..variable }));
            Walk::Descend
        });
        Self { source, variables }
    }

    pub fn name_of(&self, variable: &Variable) -> &'a str {
        &self.source.text[variable.name.clone()]
    }

    /// The names in the file that are read or written as a variable's, each with
    /// its node. Not those that declare one.
    pub fn uses(&self, is_wanted: impl Fn(&str) -> bool) -> Vec<Node<'s>> {
        let mut found = Vec::new();
        self.source.each_name(|node, name| {
            if is_wanted(name) && self.is_use(node) {
                found.push(node);
            }
        });
        found
    }

    fn is_use(&self, node: Node) -> bool {
        let Some(parent) = node.parent() else { return false };
        let is_called = |callee: Node| {
            let call = callee.parent().filter(|call| call.kind() == "call_expression");
            call.is_some_and(|call| call.named_child(0) == Some(callee))
        };
        let is_other = match parent.kind() {
            "method_invocation" | "element_value_pair" => {
                parent.child_by_field_name("name") == Some(node) || parent.child_by_field_name("key") == Some(node)
            }
            "call_expression" => is_called(node),
            "navigation_expression" => parent.named_child(0) != Some(node) && is_called(parent),
            "infix_expression" => parent.named_child(1) == Some(node),
            "value_argument" => is_argument_name(self.source.text, node),
            "method_declaration" | "function_declaration" | "constructor_declaration" | "enum_constant" | "enum_entry" | "user_type"
            | "labeled_statement" | "break_statement" | "continue_statement" | "package_declaration" | "package_header" | "import" => true,
            _ => false,
        };
        let is_declared = || self.variables.iter().any(|variable| variable.name == node.byte_range());
        let is_in_header = || around(node).any(|node| matches!(node.kind(), "import_declaration" | "import" | "package_declaration" | "package_header"));
        node.kind() == "identifier" && !is_other && !is_declared() && !is_in_header()
    }

    pub fn meaning(&self, node: Node) -> Meaning {
        let name = self.source.text_of(node);
        if !self.source.is_member(node) {
            return self.meaning_alone(node, name);
        }
        let before = self.source.before(node);
        // A chain may go on in the next line, a `return ::order` has no receiver.
        let before = before.strip_suffix("::").or_else(|| before.strip_suffix('.').map(str::trim_end)).unwrap_or(before);
        let before = before.trim_end_matches(['?', '!']);
        let receiver = &before[before.trim_end_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '@')).len()..];
        let is_chained = before[..before.len() - receiver.len()].trim_end().ends_with('.');
        if (receiver == "this" && !is_chained) || (receiver.is_empty() && self.source.before(node).ends_with("::")) {
            // What `this` is in the function given to a function is not known.
            let lambda = self.source.language == KOTLIN && around(node).take_while(|node| !is_type(*node)).any(|node| node.kind() == "lambda_literal");
            return match around(node).find(|node| is_type(*node)).and_then(|of| self.field(name, of)) {
                Some(_) if lambda => Meaning::MaybeField,
                Some(field) => Meaning::Variable(field),
                None => Meaning::Other,
            };
        }
        if receiver.is_empty() || is_chained || receiver.contains('@') {
            return Meaning::MaybeField;
        }
        self.meaning_in(receiver, node, name)
    }

    /// What `name` is in the value or the type called `receiver`.
    fn meaning_in(&self, receiver: &str, node: Node, name: &str) -> Meaning {
        let written = self.variable_at(node, receiver).map(|variable| self.variables[variable].written);
        let of = match written {
            Some(Some(written)) => self.source.text_of(written),
            Some(None) => return Meaning::MaybeField,
            None => receiver,
        };
        let of = of.trim_end_matches('?').split('<').next().unwrap_or(of);
        let is_it = |variable: &Variable| {
            let owner = variable.owner.filter(|_| variable.kind == Kind::Field).and_then(declared_name);
            owner.is_some_and(|owner| self.source.text_of(owner) == of)
        };
        match (0..self.variables.len()).find(|at| self.name_of(&self.variables[*at]) == name && is_it(&self.variables[*at])) {
            Some(field) => Meaning::Variable(field),
            None if of.starts_with(char::is_uppercase) => Meaning::Other,
            None => Meaning::MaybeField,
        }
    }

    fn field(&self, name: &str, of: Node) -> Option<usize> {
        let is_it = |variable: &Variable| variable.kind == Kind::Field && variable.owner == Some(of) && self.name_of(variable) == name;
        self.variables.iter().position(is_it)
    }

    fn meaning_alone(&self, node: Node, name: &str) -> Meaning {
        let Some(found) = self.variable_at(node, name) else { return Meaning::Unknown };
        // A member of what `this` is in `order.apply { }` goes before the field.
        let mut inside = around(node).take_while(|node| !is_type(*node));
        let is_scoped = |lambda: Node| {
            let call = around(lambda).find(|node| node.kind() == "call_expression");
            call.and_then(|call| scoping_name(call, self.source.text)).is_some_and(|called| matches!(called, "apply" | "run" | "with"))
        };
        let is_field = self.variables[found].kind == Kind::Field;
        if is_field && inside.any(|node| node.kind() == "lambda_literal" && is_scoped(node)) { Meaning::MaybeField } else { Meaning::Variable(found) }
    }

    /// The variable `name` that is nearest to `node`.
    fn variable_at(&self, node: Node, name: &str) -> Option<usize> {
        let at = node.start_byte();
        let is_seen = |variable: &Variable| variable.scope.contains(&at) && self.name_of(variable) == name && !self.is_out_of_reach(variable, node);
        let seen = self.variables.iter().enumerate().filter(|(_, variable)| is_seen(variable));
        // Of two in one block the later one: each `instanceof` has its own.
        seen.min_by_key(|(_, variable)| (variable.scope.len(), std::cmp::Reverse(variable.name.start))).map(|(at, _)| at)
    }

    /// A parameter of a Kotlin class is there while it is made, not in its
    /// functions.
    fn is_out_of_reach(&self, variable: &Variable, node: Node) -> bool {
        let Some(owner) = variable.owner.filter(|owner| variable.kind == Kind::Parameter && owner.kind() == "class_declaration") else { return false };
        let is_later = |node: &Node| matches!(node.kind(), "function_declaration" | "secondary_constructor" | "getter" | "setter") || is_type(*node);
        around(node).take_while(|node| *node != owner).any(|node| is_later(&node))
    }
}

/// What the function that a lambda is given to is called.
fn scoping_name<'a>(call: Node, text: &'a str) -> Option<&'a str> {
    let inner = call.named_child(0).filter(|callee| callee.kind() == "call_expression");
    called_name(inner.unwrap_or(call), text)
}

/// Whether `this` is another inside of it.
fn is_type(node: Node) -> bool {
    enclosing_type_kinds(node) || (node.kind() == "object_creation_expression" && has_body(node))
}

fn enclosing_type_kinds(node: Node) -> bool {
    super::source::TYPE_DECLARATIONS.contains(&node.kind()) || matches!(node.kind(), "companion_object" | "object_literal")
}

fn has_body(creation: Node) -> bool {
    (0..creation.named_child_count()).filter_map(|at| creation.named_child(at as u32)).any(|child| child.kind() == "class_body")
}

/// Every variable that `node` alone declares.
fn declared_by(node: Node<'_>) -> Vec<Variable<'_>> {
    let field = |name: &str| node.child_by_field_name(name);
    let local = |name: Option<Node<'_>>, written, value, scope: Option<Node<'_>>| {
        let (name, scope) = (name?.byte_range(), scope?);
        let scope = name.start.max(scope.start_byte())..scope.end_byte();
        Some(Variable { kind: Kind::Local, name, scope, written, value, declaration: node, owner: None })
    };
    let one = match node.kind() {
        "variable_declarator" => declared_in_java(node),
        "formal_parameter" => {
            let owner = node.parent().and_then(|parameters| parameters.parent());
            let kind = if owner.is_some_and(|owner| owner.kind() == "record_declaration") { Kind::Exposed } else { Kind::Parameter };
            parameter(node, field("name"), field("type"), owner, kind)
        }
        "enhanced_for_statement" | "resource" => {
            let scope = if node.kind() == "resource" { around(node).nth(1) } else { Some(node) };
            local(field("name"), field("type"), None, scope)
        }
        "catch_formal_parameter" => local(field("name"), node.named_child(0), None, node.parent()),
        "instanceof_expression" => local(field("name"), field("right"), None, block_around(node)),
        "type_pattern" | "record_pattern_component" => local(node.named_child(1), node.named_child(0), None, block_around(node)),
        "lambda_expression" => {
            let parameters = field("parameters");
            local(parameters.filter(|name| is_name_node(*name)), None, None, Some(node))
        }
        "inferred_parameters" => {
            let names = (0..node.named_child_count()).filter_map(|at| node.named_child(at as u32));
            return names.filter_map(|name| local(Some(name), None, None, node.parent())).collect();
        }
        "class_parameter" => {
            let owner = around(node).find(|node| node.kind() == "class_declaration");
            let is_property = (0..node.child_count()).filter_map(|at| node.child(at as u32)).any(|child| matches!(child.kind(), "val" | "var"));
            let kind = if is_property { Kind::Field } else { Kind::Parameter };
            parameter(node, first_name(node), after_name(node), owner, kind)
        }
        "parameter" => parameter(node, first_name(node), after_name(node), around(node).nth(1), Kind::Parameter),
        "variable_declaration" => declared_in_kotlin(node),
        "catch_block" => local(first_name(node), after_name(node), None, Some(node)),
        _ => None,
    };
    one.into_iter().collect()
}

fn parameter<'t>(node: Node<'t>, name: Option<Node<'t>>, written: Option<Node<'t>>, owner: Option<Node<'t>>, kind: Kind) -> Option<Variable<'t>> {
    let scope = owner?.byte_range();
    Some(Variable { kind, name: name?.byte_range(), scope, written, value: None, declaration: node, owner })
}

/// `order = value` of a field, a local variable, or a `Order... orders`.
fn declared_in_java(node: Node<'_>) -> Option<Variable<'_>> {
    let name = node.child_by_field_name("name")?.byte_range();
    let around_it = node.parent()?;
    let value = node.child_by_field_name("value");
    let written = around_it.child_by_field_name("type");
    let (kind, scope, owner) = match around_it.kind() {
        "field_declaration" | "constant_declaration" => {
            let owner = around(node).find(|node| is_type(*node))?;
            (Kind::Field, owner.byte_range(), Some(owner))
        }
        "local_variable_declaration" => (Kind::Local, name.start..around_it.parent()?.end_byte(), None),
        "spread_parameter" => {
            let owner = around(around_it).nth(1)?;
            let mut children = (0..around_it.named_child_count()).filter_map(|at| around_it.named_child(at as u32));
            let written = children.rfind(|child| *child != node && child.kind() != "modifiers");
            return Some(Variable { kind: Kind::Parameter, name, scope: owner.byte_range(), written, value, declaration: around_it, owner: Some(owner) });
        }
        _ => return None,
    };
    Some(Variable { kind, name, scope, written, value, declaration: around_it, owner })
}

fn declared_in_kotlin(node: Node<'_>) -> Option<Variable<'_>> {
    let name = first_name(node)?.byte_range();
    let written = after_name(node);
    let around_it = node.parent()?;
    let (kind, scope, owner, value) = match around_it.kind() {
        "property_declaration" => {
            let value = node.next_named_sibling().filter(|value| !matches!(value.kind(), "getter" | "setter" | "property_delegate" | "type_constraints"));
            let body = around_it.parent()?;
            match body.kind() {
                "class_body" | "enum_class_body" => {
                    let owner = enclosing_type(around_it)?;
                    (Kind::Field, owner.byte_range(), Some(owner), value)
                }
                "source_file" => (Kind::Exposed, body.byte_range(), None, value),
                _ => (Kind::Local, name.start..body.end_byte(), None, value),
            }
        }
        // `val (order, count) = ..`, or a lambda's.
        "multi_variable_declaration" => {
            let holder = around_it.parent()?;
            let scope = match holder.kind() {
                "property_declaration" => holder.parent()?,
                "lambda_parameters" => holder.parent()?,
                _ => holder,
            };
            (Kind::Local, name.start..scope.end_byte(), None, None)
        }
        "lambda_parameters" | "when_subject" => (Kind::Local, name.start..around_it.parent()?.end_byte(), None, None),
        _ => (Kind::Local, name.start..around_it.end_byte(), None, None),
    };
    Some(Variable { kind, name, scope, written, value, declaration: around_it, owner })
}

/// The type behind a Kotlin parameter's name.
fn after_name(node: Node<'_>) -> Option<Node<'_>> {
    first_name(node)?.next_named_sibling().filter(|next| next.kind().ends_with("type"))
}

/// What a variable of a pattern may be used in.
fn block_around(node: Node<'_>) -> Option<Node<'_>> {
    around(node).find(|node| {
        matches!(node.kind(), "block" | "constructor_body" | "switch_rule" | "switch_block_statement_group" | "lambda_expression") || is_type(*node)
    })
}
