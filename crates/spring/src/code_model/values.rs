//! The type of a value written in the code.

use fg_extension::{GivenValue, MemberStep, MemberView, ReceiverType, StepKind, TypeMember};
use tree_sitter::Node;

use super::{MAX_BRANCHES, Model, only, type_arguments_at, without_creation};
use crate::branches::values_of_branches;
use crate::identifier_type::{expression_type_kotlin, is_open_creation};
use crate::imported_functions::type_of_imported_functions;
use crate::kotlin_members::kotlin_enclosing_class;
use crate::library_types::{UNKNOWN, call, name_and_arguments, steps_to_element};
use crate::lombok_members::returns_its_builder;
use crate::receiver_chain::{Link, chain_before};
use crate::type_names::{declared_name, type_path};
use crate::type_parameters::type_parameters;
use crate::type_signature::TypeArguments;
use crate::types_around::types_around;
use crate::{JAVA, KOTLIN};

impl<'a> Model<'a> {
    /// The type of the expression `value`, when it is a chain, a cast or an
    /// object created there; Kotlin's `value ?: other` and `value!!` are
    /// `value`'s.
    pub fn value_type(&self, value: Node, values_left: usize) -> Option<ReceiverType> {
        let values_left = values_left.checked_sub(1)?;
        let around = || self.type_around(value.start_byte()).unwrap_or_default();
        let written = |node: Node| self.type_named(&around(), &self.source[node.byte_range()]);
        if self.language_id == KOTLIN
            && !is_open_creation(value)
            && let Some(told) = expression_type_kotlin(value, self.source)
        {
            return Some(self.receiver(self.type_named(&around(), &told), MemberView::Outside));
        }
        if self.language_id == KOTLIN
            && let Some((name, class)) = self.source[value.byte_range()].split_once("::class")
            && value.kind() == "navigation_expression"
            && matches!(class, "" | ".java" | ".javaObjectType")
        {
            let class = if class.is_empty() { "kotlin.reflect.KClass" } else { "java.lang.Class" };
            return Some(self.receiver(self.type_named(&around(), &format!("{class}<{name}>")), MemberView::Outside));
        }
        match value.kind() {
            "in_expression" | "is_expression" => Some(self.receiver("Boolean".to_string(), MemberView::Outside)),
            "parenthesized_expression" => self.value_type(value.named_child(0)?, values_left),
            // One of the values, which is what the parameter takes.
            "spread_expression" => {
                let mut values = self.value_type(value.named_child(0)?, values_left)?;
                values.follow_with(&steps_to_element());
                Some(values)
            }
            "cast_expression" => Some(self.receiver(written(value.child_by_field_name("type")?), MemberView::Outside)),
            "as_expression" => Some(self.receiver(written(value.child_by_field_name("right")?), MemberView::Outside)),
            "binary_expression" | "unary_expression" | "range_expression" | "infix_expression" => self.operation_type(value, values_left),
            "ternary_expression" | "if_expression" | "when_expression" | "try_expression" | "switch_expression" => {
                self.type_of_all(&values_of_branches(value, self.source)?, values_left)
            }
            // `new Box<Foo>()`, but not `new Box<>()`.
            "object_creation_expression"
                if value.child_by_field_name("type").is_some_and(|type_| self.is_with_arguments(type_)) =>
            {
                Some(self.receiver(written(value.child_by_field_name("type")?), MemberView::Outside))
            }
            "identifier" | "this" | "this_expression" | "field_access" | "method_invocation"
            | "object_creation_expression" | "navigation_expression" | "call_expression" | "array_access"
            | "index_expression" => {
                // From its start: a lambda's scope may end where its value does.
                self.follow(&chain_before(self.tree, self.source, value.end_byte())?, value.start_byte(), values_left)
            }
            _ => {
                let type_name = literal_type_java(value, self.source).filter(|_| self.language_id == JAVA)?;
                Some(self.receiver(self.type_named(&around(), &type_name), MemberView::Outside))
            }
        }
    }

    fn is_with_arguments(&self, type_: Node) -> bool {
        name_and_arguments(&self.source[type_.byte_range()]).is_some_and(|(_, arguments)| arguments != [""])
    }

    /// The type that each of `values` is of: one that they all extend where they
    /// differ. Those of a type that is not known are left out.
    pub(super) fn type_of_all(&self, values: &[Node], values_left: usize) -> Option<ReceiverType> {
        let mut types: Vec<ReceiverType> = Vec::new();
        for type_ in values.iter().take(MAX_BRANCHES).filter_map(|value| self.value_type(*value, values_left)) {
            // Two of a type that are given other values may have other type
            // arguments.
            let same = types.iter_mut().find(|known| without_creation(known) == without_creation(&type_));
            match same {
                Some(known) if *known != type_ => *known = without_creation(known),
                Some(_) => {}
                None => types.push(type_),
            }
        }
        let others = types.split_off(types.len().min(1));
        let mut first = types.pop()?;
        if !others.is_empty() {
            first.follow_with(&[MemberStep { arguments: None, kind: StepKind::Common { others }, ..call("") }]);
        }
        Some(first)
    }

    /// The type of `a + b`, `!a`, `a to b` and the like. In Kotlin most are
    /// calls of a function of `a`'s type.
    fn operation_type(&self, operation: Node, values_left: usize) -> Option<ReceiverType> {
        let known = |type_name: &str| Some(self.receiver(type_name.to_string(), MemberView::Outside));
        let is_kotlin = self.language_id == KOTLIN;
        let mut cursor = operation.walk();
        let parts: Vec<Node> = operation.children(&mut cursor).filter(|part| !part.is_extra()).collect();
        let written = |part: Node| &self.source[part.byte_range()];
        let (left, operator, right) = match parts[..] {
            [left, operator, right] => (left, written(operator), right),
            [value, operator] if written(operator) == "!!" => return self.value_type(value, values_left),
            [operator, value] => {
                return match written(operator) {
                    "!" => known(if is_kotlin { "Boolean" } else { "boolean" }),
                    "-" | "+" if !is_kotlin => self.value_type(value, values_left),
                    _ => None,
                };
            }
            _ => return None,
        };
        match operator {
            "?:" => {
                let is_given = right.kind() != "return_expression" && right.kind() != "throw_expression";
                return self.type_of_all(&[left, right][..1 + usize::from(is_given)], values_left);
            }
            "==" | "!=" | "===" | "!==" | "<" | ">" | "<=" | ">=" | "&&" | "||" => {
                return known(if is_kotlin { "Boolean" } else { "boolean" });
            }
            "+" if !is_kotlin => {
                let is_text = |value: Node| self.value_type(value, values_left).is_some_and(|type_| type_.type_name == "String" && type_.steps.is_empty());
                return if is_text(left) || is_text(right) { known("String") } else { None };
            }
            _ if !is_kotlin => return None,
            _ => {}
        }
        let function = match operator {
            "+" => "plus",
            "-" => "minus",
            "*" => "times",
            "/" => "div",
            "%" => "rem",
            ".." => "rangeTo",
            "..<" => "rangeUntil",
            _ if operation.kind() == "infix_expression" => operator,
            _ => return None,
        };
        // `to` extends every type, one that no library knows too.
        let is_to = function == "to";
        let mut found = if is_to { only(type_of_imported_functions(&[], KOTLIN)?) } else { self.value_type(left, values_left)? };
        let given: Vec<GivenValue> = [left, right][usize::from(!is_to)..].iter().map(|value| self.given(value.byte_range())).collect();
        found.follow_with(&[MemberStep { arguments: Some(given.len()), given, ..call(function) }]);
        Some(found)
    }

    /// The type `byte` sits in.
    pub(super) fn type_around(&self, byte: usize) -> Option<String> {
        match self.language_id {
            JAVA => {
                let node = self.tree.root_node().named_descendant_for_byte_range(byte, byte)?;
                self.types.name_of(self.types.around(node)?, self.source)
            }
            _ => kotlin_enclosing_class(self.tree, self.source, byte),
        }
    }

    /// The type `byte` sits in and those around it, the nearest first.
    pub fn types_around(&self, byte: usize) -> Vec<String> {
        let node = self.tree.root_node().named_descendant_for_byte_range(byte, byte);
        let all = node.map(|node| types_around(self.language_id, self.types, node, self.source)).unwrap_or_default();
        all.into_iter().filter_map(|around| self.types.name_of(around.type_node, self.source)).collect()
    }

    /// The type arguments written after the name of `link`, none for `<>`.
    pub fn type_arguments_after(&self, link: &Link) -> &'a str {
        type_arguments_at(self.source, link.start + link.name.len()).unwrap_or_default()
    }

    /// What `this` is at `byte`.
    pub(super) fn this(&self, byte: usize, values_left: usize) -> Option<ReceiverType> {
        let mut all = Vec::new();
        let node = self.tree.root_node().named_descendant_for_byte_range(byte, byte)?;
        for (this, is_certain) in self.receivers(node, values_left) {
            all.push(this);
            if is_certain {
                return ReceiverType::first_of(all);
            }
        }
        all.extend(self.type_around(byte).map(|around| self.receiver(around, MemberView::Inside)));
        ReceiverType::first_of(all)
    }

    /// The type of `((Foo) bar)`, of any other expression in parentheses or of
    /// a string, which starts at `start`.
    pub(super) fn group_type(&self, start: usize, values_left: usize) -> Option<ReceiverType> {
        if self.source[start..].starts_with('"') {
            return Some(self.receiver("String".to_string(), MemberView::Outside));
        }
        let group = self.tree.root_node().descendant_for_byte_range(start, start + 1)?.parent()?;
        self.value_type(Some(group).filter(|group| group.kind() == "parenthesized_expression")?, values_left)
    }

    /// Whether `method` of the Java type `type_name` returns what it is called
    /// on, be it of a type that extends this one: `B` of
    /// `Builder<B extends Builder<B>>`, as the builders of Lombok's
    /// `@SuperBuilder` do too.
    pub(super) fn returns_its_receiver(&self, type_name: &str, method: &TypeMember) -> bool {
        if self.language_id != JAVA {
            return false;
        }
        let of_itself = || {
            let declaration = self.types.find(self.tree, self.source, type_name)?;
            let own_name = declared_name(declaration, self.source)?;
            let parameters = type_parameters(declaration, self.source);
            let (_, bound) = parameters.into_iter().find(|(name, _)| *name == method.type_text)?;
            Some(type_path(&bound?) == own_name)
        };
        of_itself() == Some(true) || returns_its_builder(self.tree, self.source, type_name, &method.type_text)
    }

    /// `type_name`, which may be named with type arguments (`receiver`), without
    /// them, and what each parameter of its declaration here stands for. A
    /// library's type stays as it is.
    pub fn with_its_arguments<'n>(&self, type_name: &'n str) -> (&'n str, TypeArguments) {
        let Some((path, arguments)) = name_and_arguments(type_name).filter(|(path, _)| self.declared(path).is_some()) else {
            return (type_name, Vec::new());
        };
        // One that Lombok adds has those of the type it is in.
        let outer = || self.types.find(self.tree, self.source, path.rsplit_once('.')?.0);
        let declaration = self.types.find(self.tree, self.source, path).or_else(outer);
        let parameters = declaration.map(|declaration| type_parameters(declaration, self.source)).unwrap_or_default();
        let known = parameters.into_iter().zip(arguments).filter(|(_, argument)| *argument != UNKNOWN);
        (path, known.map(|((name, _), argument)| (name, argument.to_string())).collect())
    }
}

/// The type Java's `value` has by its form alone.
fn literal_type_java(value: Node, source: &str) -> Option<String> {
    let text = &source[value.byte_range()];
    Some(match value.kind() {
        "string_literal" => "String".to_string(),
        "character_literal" => "char".to_string(),
        "true" | "false" | "instanceof_expression" => "boolean".to_string(),
        "decimal_integer_literal" | "hex_integer_literal" | "octal_integer_literal" | "binary_integer_literal" => {
            if text.ends_with(['l', 'L']) { "long" } else { "int" }.to_string()
        }
        "decimal_floating_point_literal" | "hex_floating_point_literal" => {
            if text.ends_with(['f', 'F']) { "float" } else { "double" }.to_string()
        }
        "class_literal" => format!("Class<{}>", &source[value.named_child(0)?.byte_range()]),
        "array_creation_expression" => {
            let mut cursor = value.walk();
            let dimensions = value.children_by_field_name("dimensions", &mut cursor);
            let count: usize = dimensions.map(|dimensions| source[dimensions.byte_range()].matches("[").count()).sum();
            source[value.child_by_field_name("type")?.byte_range()].to_string() + &"[]".repeat(count)
        }
        _ => return None,
    })
}

/// Whether `node` is a lambda or a reference to a function. The grammar takes
/// Kotlin's `Order::customer` for a member of `Order`.
pub(super) fn is_function(node: Node, source: &str) -> bool {
    match node.kind() {
        "lambda_expression" | "lambda_literal" | "method_reference" | "callable_reference" => true,
        "navigation_expression" => node.child(1).is_some_and(|joint| &source[joint.byte_range()] == "::"),
        _ => false,
    }
}
