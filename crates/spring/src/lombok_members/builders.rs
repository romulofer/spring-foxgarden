//! What `@Builder` and `@SuperBuilder` make.

use tree_sitter::{Node, Tree};

use super::names::{all_of_collection, capitalized, one_of_collection, singular_of, without_prefix};
use super::{Access, Field, Generated, Lombok, simple_type_name};
use crate::fields::{body_members, has_modifier, type_body_java};
use crate::type_names::{JAVA_TYPES, declared_name, type_path};

/// What one `@Builder` generates.
pub(super) struct Builder<'a> {
    annotation: Node<'a>,
    /// The type, constructor or method it is on, whose fields or parameters it
    /// sets.
    declaration: Node<'a>,
    /// The builder's own name, without the type it is declared in.
    pub(super) class_name: String,
    /// The type arguments it is written with.
    type_arguments: String,
    /// The type `build()` returns.
    built: String,
    is_static: bool,
    /// `@SuperBuilder`'s, which extends the builder of the superclass.
    is_open: bool,
}

/// The builder that a builder extends.
pub(crate) struct ExtendedBuilder {
    /// The type the builder that extends it is in.
    pub owner: String,
    /// The type it is in itself, as `owner` names its superclass.
    pub superclass: String,
    pub class_name: String,
}

/// What the builder `type_name` of a `@SuperBuilder` extends. `None` for any
/// other type, and when the type it is in extends none.
pub(crate) fn extended_builder(tree: &Tree, source: &str, type_name: &str) -> Option<ExtendedBuilder> {
    let lombok = Lombok::of(tree, source)?;
    let (owner, _) = lombok.builder_named(tree, type_name).filter(|(_, builder)| builder.is_open)?;
    let superclass = owner.child_by_field_name("superclass")?.named_child(0)?;
    let superclass = source[superclass.byte_range()].split('<').next()?.trim().to_string();
    let pattern = lombok.config.builder.as_deref().unwrap_or("*Builder");
    let class_name = pattern.replace('*', &capitalized(simple_type_name(&superclass)));
    Some(ExtendedBuilder { owner: JAVA_TYPES.name_of(owner, source)?, superclass, class_name })
}

/// Whether a method of the builder `type_name` that returns `returned` gives the
/// builder it is called on, which may be one that extends it: a
/// `@SuperBuilder`'s do.
pub(crate) fn returns_its_builder(tree: &Tree, source: &str, type_name: &str, returned: &str) -> bool {
    // Before the file's annotations are read: most methods are no builder's.
    if type_name.rsplit('.').next() != Some(type_path(returned).as_str()) {
        return false;
    }
    let builder = Lombok::of(tree, source).and_then(|lombok| lombok.builder_named(tree, type_name));
    builder.is_some_and(|(_, builder)| builder.is_open)
}

impl<'a> Lombok<'a> {
    /// `builder()` and `toBuilder()`.
    pub(super) fn ways_to_builders(&self, type_node: Node) -> Vec<Generated> {
        let mut methods = Vec::new();
        for builder in self.builders(type_node) {
            let Some(access) = self.access(builder.annotation, "access") else {
                continue;
            };
            let returned = format!("{}{}", builder.class_name, builder.type_arguments);
            let name = self.text(builder.annotation, "builderMethodName").unwrap_or("builder");
            if !name.is_empty() {
                methods.push(Generated::new(access, builder.is_static, returned.clone(), name.to_string(), Vec::new()));
            }
            let builds_this = Some(type_path(&builder.built)) == declared_name(type_node, self.source);
            if builds_this && self.flag(builder.annotation, "toBuilder") == Some(true) {
                methods.push(Generated::new(access, false, returned, "toBuilder".to_string(), Vec::new()));
            }
        }
        methods
    }

    /// The builders of `type_node`: its own, and those of its constructors and
    /// methods.
    pub(super) fn builders<'t>(&self, type_node: Node<'t>) -> Vec<Builder<'t>> {
        let mut builders = Vec::new();
        if let Some(annotation) = self.annotation(type_node, "Builder").or_else(|| self.annotation(type_node, "SuperBuilder")) {
            builders.extend(self.builder(annotation, type_node, type_node));
        }
        let members = type_body_java(type_node).map(body_members).unwrap_or_default();
        for member in members.into_iter().filter(|member| matches!(member.kind(), "constructor_declaration" | "method_declaration")) {
            if let Some(annotation) = self.annotation(member, "Builder") {
                builders.extend(self.builder(annotation, member, type_node));
            }
        }
        builders
    }

    pub(super) fn builder<'t>(&self, annotation: Node<'t>, declaration: Node<'t>, type_node: Node) -> Option<Builder<'t>> {
        let method = Some(declaration).filter(|declaration| declaration.kind() == "method_declaration");
        let built = match method {
            Some(method) => self.source[method.child_by_field_name("type")?.byte_range()].to_string(),
            None => self.written_type(type_node),
        };
        let named = self.text(annotation, "builderClassName").filter(|name| !name.is_empty());
        let is_open = type_path(&self.source[annotation.child_by_field_name("name")?.byte_range()]) == "SuperBuilder";
        let pattern = self.config.builder.as_deref().unwrap_or("*Builder");
        Some(Builder {
            annotation,
            declaration,
            class_name: named.map_or_else(|| pattern.replace('*', &capitalized(&type_path(&built))), str::to_string),
            is_open,
            type_arguments: if is_open { "<?, ?>".to_string() } else { self.type_arguments(method.unwrap_or(type_node)) },
            built,
            is_static: method.is_none_or(|method| has_modifier(method, "static")),
        })
    }

    /// What `builder` sets, each with what declares it.
    fn fields_of_builder<'t>(&self, builder: &Builder<'t>) -> Vec<(Node<'t>, Field)> {
        if matches!(builder.declaration.kind(), "constructor_declaration" | "method_declaration") {
            let parameters = builder.declaration.child_by_field_name("parameters");
            return parameters.map(|list| self.parameters(list)).unwrap_or_default();
        }
        let is_set = |(declaration, field): &(Node, Field)| {
            let is_set_for_good = field.is_final && field.is_initialized;
            !field.is_static
                && !field.name.starts_with('$')
                && (!is_set_for_good || self.annotation(*declaration, "Builder.Default").is_some())
        };
        self.fields(builder.declaration).into_iter().filter(is_set).collect()
    }

    /// The builder `type_name` (`Order.OrderBuilder`) and the type it is in.
    pub(super) fn builder_named<'t>(&self, tree: &'t Tree, type_name: &str) -> Option<(Node<'t>, Builder<'t>)> {
        let (owner, class_name) = type_name.rsplit_once('.')?;
        let owner = JAVA_TYPES.find(tree, self.source, owner)?;
        let builder = self.builders(owner).into_iter().find(|builder| builder.class_name == class_name)?;
        Some((owner, builder))
    }

    /// A method per field, and `build()`.
    pub(super) fn methods_of_builder(&self, builder: &Builder) -> Vec<Generated> {
        let returned = format!("{}{}", builder.class_name, builder.type_arguments);
        let prefix = self.text(builder.annotation, "setterPrefix").unwrap_or_default();
        let named = |name: &str| if prefix.is_empty() { name.to_string() } else { format!("{prefix}{}", capitalized(name)) };
        let method = |name: String, params: Vec<(String, String)>| Generated::new(Access::Wider, false, returned.clone(), name, params);
        let mut methods = Vec::new();
        let around = self.style_of_type(builder.declaration);
        for (declaration, field) in &self.fields_of_builder(builder) {
            let prefixes = self.style_or(*declaration, around.clone(), true).prefixes;
            let name = without_prefix(&field.name, prefixes.as_deref()).unwrap_or_else(|| field.name.clone());
            let Some(singular) = self.annotation(*declaration, "Singular") else {
                methods.push(method(named(&name), vec![(field.java_type.clone(), name)]));
                continue;
            };
            let one = self.text(singular, "value").map(str::to_string).or_else(|| singular_of(&name));
            methods.extend(one.map(|one| method(named(&one), one_of_collection(&field.java_type, &one))));
            methods.push(method(named(&name), vec![(all_of_collection(&field.java_type), name.clone())]));
            methods.push(method(format!("clear{}", capitalized(&name)), Vec::new()));
        }
        let build = self.text(builder.annotation, "buildMethodName").unwrap_or("build").to_string();
        methods.push(Generated::new(Access::Wider, false, builder.built.clone(), build, Vec::new()));
        methods
    }
}
