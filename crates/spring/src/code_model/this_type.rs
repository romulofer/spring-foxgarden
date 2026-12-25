//! What `this` is at a place, in a type, an extension or a lambda.

use fg_extension::{MemberStep, MemberView, ReceiverType, StepKind, Walk, walk_tree};
use tree_sitter::Node;

use super::{MAX_LAMBDAS, MAX_VALUES, Model, only, unqualified};
use crate::identifier_type::{
    LambdaCall, This, child_by_kind, declared_kotlin, last_child, this_kotlin, this_labelled, this_of_lambda,
};
use crate::library_types::call;
use crate::receiver_chain::Link;
use crate::type_names::declared_name;
use crate::types_around::{TypeAround, types_around};
use crate::{KOTLIN, library_types};

impl<'a> Model<'a> {
    /// What a name written alone at `byte` may be a member of, the nearest
    /// first: what `this` is there, then the type around, then the same around
    /// that type. Of a type that no value is there of, what it has without one.
    pub fn implicit_receivers(&self, byte: usize) -> Vec<ReceiverType> {
        let named = |around: &TypeAround, view| Some(self.receiver(self.types.name_of(around.type_node, self.source)?, view));
        self.around(byte, MAX_VALUES, |around| {
            let of_value = around.has_value.then(|| named(around, MemberView::Inside)).flatten();
            of_value.into_iter().chain(named(around, MemberView::StaticInside)).collect()
        })
    }

    /// What `this` is at `byte` and around it, the nearest first, with what
    /// `of_type` gives for each type around in its place.
    pub(super) fn around(&self, byte: usize, values_left: usize, of_type: impl Fn(&TypeAround) -> Vec<ReceiverType>) -> Vec<ReceiverType> {
        let Some(node) = self.tree.root_node().named_descendant_for_byte_range(byte, byte) else { return Vec::new() };
        let types = types_around(self.language_id, self.types, node, self.source);
        let mut all = Vec::new();
        for around in &types {
            all.extend(self.receivers(around.seen_from, values_left).into_iter().map(|(this, _)| this));
            all.extend(of_type(around));
        }
        // An extension's or a lambda's outside of any type.
        let outermost = types.last().map_or(Some(node), |around| around.type_node.parent());
        let outermost = outermost.map(|node| self.receivers(node, values_left)).unwrap_or_default();
        all.extend(outermost.into_iter().map(|(this, _)| this));
        all
    }

    /// What `this` may be at `node` before it is the type around, the nearest
    /// first, and whether each is one for certain.
    pub(super) fn receivers(&self, node: Node<'a>, values_left: usize) -> Vec<(ReceiverType, bool)> {
        let mut receivers = Vec::new();
        let all = if self.language_id == KOTLIN { this_kotlin(node, self.source) } else { Vec::new() };
        for this in all.into_iter().take(MAX_LAMBDAS) {
            let is_certain = !matches!(this, This::Given(_));
            receivers.extend(self.type_of_this(this, values_left).map(|found| (found, is_certain)));
        }
        receivers
    }

    fn type_of_this(&self, this: This<'a>, values_left: usize) -> Option<ReceiverType> {
        match this {
            This::Extended(extended) => {
                let extended = self.type_named("", &self.source[extended.byte_range()]);
                Some(self.receiver(extended, MemberView::Outside))
            }
            This::Value(value) => self.value_type(value, values_left),
            // Found when it is asked for: `this_in_function`.
            This::Given(call) => {
                let step = MemberStep { arguments: None, kind: StepKind::This { at: call.lambda }, ..library_types::call("") };
                Some(ReceiverType { library_names: Vec::new(), steps: vec![step], ..only(String::new()) })
            }
        }
    }

    /// What `this@label` is at `byte`: what it is in the lambda given to a
    /// function of that name, or labelled so, and in an extension of that name,
    /// else the type.
    pub(super) fn this_named(&self, label: &str, byte: usize, values_left: usize) -> ReceiverType {
        let node = self.tree.root_node().named_descendant_for_byte_range(byte, byte);
        let around = std::iter::successors(node, |node| node.parent());
        // A type of that name may be nearer.
        let is_it = |node: &Node| declared_name(*node, self.source).as_deref() == Some(label);
        let mut around = around.take_while(|node| !(matches!(node.kind(), "class_declaration" | "object_declaration") && is_it(node)));
        let this = around.find_map(|node| this_labelled(node, self.source, label));
        let found = this.and_then(|this| self.type_of_this(this, values_left));
        found.unwrap_or_else(|| self.receiver(label.to_string(), MemberView::Inside))
    }

    /// What a name may be a member of at `byte` before it is one of the type
    /// `type_node` around it.
    pub(super) fn nearer_than(&self, type_node: Node<'a>, byte: usize, values_left: usize) -> Vec<ReceiverType> {
        let Some(node) = self.tree.root_node().named_descendant_for_byte_range(byte, byte) else { return Vec::new() };
        let mut nearer = Vec::new();
        for around in types_around(self.language_id, self.types, node, self.source) {
            nearer.extend(self.receivers(around.seen_from, values_left).into_iter().map(|(this, _)| this));
            if around.type_node == type_node {
                break;
            }
            nearer.extend(self.types.name_of(around.type_node, self.source).map(|name| self.receiver(name, MemberView::Inside)));
        }
        nearer
    }

    /// What `buildList`, `buildSet` or `buildMap`, called without type
    /// arguments, gives, told by what `lambda` puts in: what `listOf` gives for
    /// the same values. With `is_open`, what `this` is in the lambda.
    pub(super) fn built(&self, function: &str, lambda: Node<'a>, is_open: bool, values_left: usize) -> Option<ReceiverType> {
        let values_left = values_left.checked_sub(1)?;
        let (made, copied) = match (function, is_open) {
            ("buildList", false) => ("listOf", "toList"),
            ("buildList", true) => ("mutableListOf", "toMutableList"),
            ("buildSet", false) => ("setOf", "toSet"),
            ("buildSet", true) => ("mutableSetOf", "toMutableSet"),
            ("buildMap", false) => ("", "toMap"),
            ("buildMap", true) => ("", "toMutableMap"),
            _ => return None,
        };
        let (added, copies) = self.put_in(lambda);
        // One is enough for a map, whose keys are of one type as a rule.
        let (owner, name, added) = match added.first() {
            Some(first) if first.len() == 1 && !made.is_empty() => {
                let link = Link { name: made, start: lambda.start_byte(), arguments: Some(1), given: Vec::new() };
                (self.owner_of(&link, lambda.start_byte(), values_left)?, made, added.concat())
            }
            Some(entry) if made.is_empty() && entry.len() == 2 => {
                (self.receiver("java.util.Collections".to_string(), MemberView::Static), "singletonMap", entry.clone())
            }
            _ => {
                let mut copied_from = self.value_type(*copies.first()?, values_left)?;
                copied_from.follow_with(&[call(copied)]);
                return Some(copied_from);
            }
        };
        let step = MemberStep {
            arguments: Some(added.len()),
            given: added.iter().map(|value| self.given(value.byte_range())).collect(),
            ..call(name)
        };
        if made.is_empty() {
            let mut map = owner;
            map.follow_with(&[step, call(copied)]);
            return Some(map);
        }
        Some(unqualified(owner, vec![step]))
    }

    /// What the function `lambda`, whose `this` is a collection, adds to that:
    /// the values of each call for one or, of a map, an entry, and those that
    /// all of another collection's are taken from.
    fn put_in(&self, lambda: Node<'a>) -> (Vec<Vec<Node<'a>>>, Vec<Node<'a>>) {
        let (mut added, mut copied) = (Vec::new(), Vec::new());
        walk_tree(lambda, |node, _| {
            if node.kind() == "lambda_literal" && node != lambda && this_of_lambda(node, self.source).is_some_and(|this| self.changes_this(&this)) {
                return Walk::Skip;
            }
            if matches!(node.kind(), "class_body" | "function_declaration") {
                return Walk::Skip;
            }
            if node.kind() == "assignment"
                && let Some(entry) = node.named_child(0).filter(|entry| entry.kind() == "index_expression")
                && let (Some(collection), Some(key), Some(value)) = (entry.named_child(0), entry.named_child(1), last_child(node))
                && &self.source[collection.byte_range()] == "this"
            {
                added.push(vec![key, value]);
            }
            if node.kind() != "call_expression" {
                return Walk::Descend;
            }
            let (Some(callee), Some(list)) = (node.named_child(0), child_by_kind(node, "value_arguments")) else { return Walk::Descend };
            let callee = &self.source[callee.byte_range()];
            let mut cursor = list.walk();
            let values: Vec<Node> = list.named_children(&mut cursor).filter(|value| value.kind() == "value_argument").filter_map(last_child).collect();
            match (callee.strip_prefix("this.").unwrap_or(callee), &values[..]) {
                // At a place, or last.
                ("add" | "addFirst" | "addLast", [.., value]) => added.push(vec![*value]),
                ("put" | "set", [key, value]) => added.push(vec![*key, *value]),
                ("addAll" | "putAll", [.., value]) => copied.push(*value),
                _ => {}
            }
            Walk::Descend
        });
        (added, copied)
    }

    /// Whether `this` is not what it is around the lambda, as far as the name
    /// of the function tells that is given it.
    fn changes_this(&self, this: &This) -> bool {
        match this {
            This::Given(call) => call.function.starts_with("build") || call.function == "run",
            _ => true,
        }
    }

    /// What `call` makes `this` in the lambda it is given.
    pub(super) fn this_given_by(&self, call: &LambdaCall<'a, 'a>, values_left: usize) -> Option<ReceiverType> {
        let link = Link { name: call.function, start: call.name.start_byte(), arguments: Some(call.given.len()), given: Vec::new() };
        if call.value.is_none()
            && self.type_arguments_after(&link).is_empty()
            && let Some(lambda) = self.value_at(&call.given[call.at])
            && let Some(built) = self.built(call.function, lambda, true, values_left)
        {
            return Some(built);
        }
        let step = MemberStep {
            arguments: link.arguments,
            given: call.given.iter().map(|range| self.given(range.clone())).collect(),
            type_arguments: self.written_type_arguments(&link),
            kind: StepKind::LambdaReceiver { function: call.at },
            ..library_types::call(call.function)
        };
        let created = call.created(self.source).and_then(|name| self.of_creation(name, std::slice::from_ref(&step)));
        match call.value {
            Some(value) => {
                let found = self.value_type(value, values_left).map(|mut found| {
                    found.follow_with(&[step]);
                    found
                });
                ReceiverType::first_of(created.into_iter().chain(found).collect())
            }
            None if call.name.kind() == "identifier" => {
                // `http { }` calls the `invoke` of a value of that name.
                let is_value = declared_kotlin(self.tree, self.source, call.name.start_byte(), call.function).is_some();
                let value = if is_value { self.value_type(call.name, values_left) } else { None };
                let invoked = value.map(|mut value| {
                    value.follow_with(&[MemberStep { name: "invoke".to_string(), ..step.clone() }]);
                    value
                });
                let of_function = self.of_function(call.name, vec![step], values_left);
                ReceiverType::first_of(created.into_iter().chain(of_function).chain(invoked).collect())
            }
            None => created,
        }
    }
}
