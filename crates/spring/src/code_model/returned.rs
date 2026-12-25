//! What a method gives where its declaration does not say it: collectors, the
//! values of its body.

use std::ops::Range;

use fg_extension::{MemberStep, MemberView, ReceiverType};
use tree_sitter::Node;

use super::Model;
use super::values::is_function;
use crate::branches::returned_values;
use crate::call_types::boxed;
use crate::fields::{body_members, type_body_java};
use crate::identifier_type::{last_child, receiver_type_node, type_body_kotlin};
use crate::kotlin_members::kotlin_function_signature;
use crate::library_types::{call, steps_to_lambda_parameter};
use crate::methods::{MethodSignature, method_signature};
use crate::receiver_chain::{Link, chain_before};
use crate::type_names::starts_with_a_capital;
use crate::{JAVA, KOTLIN, library_types};

impl<'a> Model<'a> {
    /// The methods `name` written in the body of `type_name`, or in that of its
    /// companion.
    pub(super) fn methods_named(&self, type_name: &str, name: &str) -> Vec<(Node<'a>, MethodSignature)> {
        let Some(declaration) = self.types.find(self.tree, self.source, type_name) else {
            return Vec::new();
        };
        let is_named = |member: &Node| member.child_by_field_name("name").is_some_and(|found| &self.source[found.byte_range()] == name);
        if self.language_id == JAVA {
            let members = type_body_java(declaration).map(body_members).unwrap_or_default().into_iter().filter(is_named);
            return members.filter_map(|member| Some((member, method_signature(member, self.source)?))).collect();
        }
        let children = |body: Node<'a>| body.named_children(&mut body.walk()).collect::<Vec<_>>();
        let own = type_body_kotlin(declaration).map(children).unwrap_or_default();
        let companions = own.iter().filter(|member| member.kind() == "companion_object").filter_map(|companion| type_body_kotlin(*companion));
        let of_companions: Vec<Node> = companions.flat_map(children).collect();
        let functions = own.into_iter().chain(of_companions).filter(|member| is_named(member) && receiver_type_node(*member).is_none());
        functions.filter_map(|member| Some((member, kotlin_function_signature(member, self.source, true)?))).collect()
    }

    /// The members that give what `collect(Collectors.toList())` and its like
    /// do, by their Kotlin names. `None` for a collector that is not known.
    pub(super) fn collected(&self, link: &Link, values_left: usize) -> Option<Vec<MemberStep>> {
        let collector = self.last_argument(link)?;
        let name = self.tree.root_node().descendant_for_byte_range(link.start, link.start + link.name.len())?;
        let stream = name.parent().and_then(|call| self.value_type(call.child_by_field_name("object")?, values_left));
        self.collected_by(collector, stream, values_left)
    }

    /// What the function given to `collector` takes as the `index`th of `count`
    /// values.
    pub(super) fn taken_by_collector(&self, collector: Node<'a>, (index, count): (usize, usize), values_left: usize) -> Option<ReceiverType> {
        let mut stream = self.stream_collected_by(collector, values_left)?;
        let name = &self.source[collector.child_by_field_name("name")?.byte_range()];
        let steps = match name {
            // What the others made of it.
            "collectingAndThen" | "teeing" => {
                let made = collector.child_by_field_name("arguments")?.named_children(&mut collector.walk()).filter(|made| !made.is_extra()).nth(index)?;
                self.collected_by(made, Some(stream.clone()), values_left)?
            }
            _ => steps_to_lambda_parameter(name, index, count)?,
        };
        stream.follow_with(&steps);
        Some(stream)
    }

    /// The values that `collector` is given, as a stream of them.
    fn stream_collected_by(&self, collector: Node<'a>, values_left: usize) -> Option<ReceiverType> {
        let values_left = values_left.checked_sub(1)?;
        let list = collector.parent()?;
        let call = list.parent().filter(|call| call.kind() == "method_invocation")?;
        let name = &self.source[call.child_by_field_name("name")?.byte_range()];
        let first = list.named_children(&mut list.walk()).find(|value| !value.is_extra())?;
        let changed = match name {
            "collect" => return self.value_type(call.child_by_field_name("object")?, values_left),
            "mapping" => Some("map"),
            "flatMapping" => Some("flatMap"),
            _ => None,
        };
        let mut stream = self.stream_collected_by(call, values_left)?;
        if let Some(changed) = changed {
            let returns = self.returned_by(first, values_left).map(Box::new);
            stream.follow_with(&[MemberStep { arguments: Some(1), returns, ..library_types::call(changed) }]);
        }
        Some(stream)
    }

    /// `collected`, for what `collector` makes of the values of `stream`.
    fn collected_by(&self, collector: Node<'a>, stream: Option<ReceiverType>, values_left: usize) -> Option<Vec<MemberStep>> {
        let values_left = values_left.checked_sub(1)?;
        let list = Some(collector).filter(|collector| collector.kind() == "method_invocation")?.child_by_field_name("arguments")?;
        let mut cursor = list.walk();
        let arguments: Vec<Node> = list.named_children(&mut cursor).filter(|argument| !argument.is_extra()).collect();
        let giving = |name: &str, returns: Option<ReceiverType>| MemberStep { arguments: Some(1), returns: returns.map(Box::new), ..call(name) };
        let made = |name: &str, function: Node| giving(name, self.returned_by(function, values_left));
        // `fold` gives what its function returns, whatever it is called on.
        let a = |type_name: &str| Some(vec![giving("fold", Some(self.receiver(type_name.to_string(), MemberView::Outside)))]);
        // What `collector` makes of the values once `first` has changed them.
        let after = |first: Vec<MemberStep>, collector: Node<'a>| {
            let mut stream = stream.clone();
            stream.iter_mut().for_each(|stream| stream.follow_with(&first));
            let then = self.collected_by(collector, stream, values_left)?;
            Some([first, then].concat())
        };
        Some(match (&self.source[collector.child_by_field_name("name")?.byte_range()], &arguments[..]) {
            ("toList" | "toUnmodifiableList" | "toCollection", _) => vec![call("toList")],
            ("toSet" | "toUnmodifiableSet", _) => vec![call("toSet")],
            ("groupingBy" | "groupingByConcurrent" | "partitioningBy", [key]) => vec![made("groupBy", *key)],
            ("groupingBy" | "groupingByConcurrent" | "partitioningBy", [key, .., each]) => {
                let mut value = stream.clone()?;
                value.follow_with(&self.collected_by(*each, stream, values_left)?);
                vec![made("groupBy", *key), giving("mapValues", Some(value))]
            }
            ("mapping", [function, each]) => return after(vec![made("map", *function)], *each),
            ("flatMapping", [function, each]) => return after(vec![made("flatMap", *function)], *each),
            ("filtering", [_, each]) => return after(Vec::new(), *each),
            ("collectingAndThen", [each, function]) => {
                let written = &self.source[function.byte_range()];
                let (owner, name) = written.split_once("::").unwrap_or_default();
                // `Collections::unmodifiableList` and `List::copyOf`.
                if ["unmodifiable", "synchronized", "copyOf"].iter().any(|copies| name.trim_start().starts_with(copies)) {
                    return after(Vec::new(), *each);
                }
                // `Optional::get`, of what the other made.
                let is_of_library = starts_with_a_capital(owner) && name.trim() != "new" && self.types.find(self.tree, self.source, owner.trim()).is_none();
                if is_of_library {
                    return Some([after(Vec::new(), *each)?, vec![call(name.trim())]].concat());
                }
                vec![giving("fold", Some(self.returned_by(*function, values_left)?))]
            }
            ("teeing", [_, _, function]) => vec![giving("fold", Some(self.returned_by(*function, values_left)?))],
            ("counting" | "summingLong", _) => return a("Long"),
            ("summingInt", _) => return a("Integer"),
            ("summingDouble" | "averagingInt" | "averagingLong" | "averagingDouble", _) => return a("Double"),
            ("joining", _) => return a("String"),
            ("minBy" | "maxBy", _) | ("reducing", [_]) => vec![call("max")],
            ("reducing", [first, _]) => vec![giving("fold", Some(self.value_type(*first, values_left)?))],
            ("toMap" | "toUnmodifiableMap" | "toConcurrentMap", [key, value, ..]) if is_function(*value, self.source) => {
                vec![made("associateBy", *key), made("mapValues", *value)]
            }
            // `Function.identity()`
            ("toMap" | "toUnmodifiableMap" | "toConcurrentMap", [key, ..]) => vec![made("associateBy", *key)],
            _ => return None,
        })
    }

    /// The function `link` is called with, as its last argument.
    pub(super) fn function_given(&self, link: &Link) -> Option<Node<'a>> {
        self.last_argument(link).filter(|argument| is_function(*argument, self.source))
    }

    fn last_argument(&self, link: &Link) -> Option<Node<'a>> {
        self.value_at(link.given.last()?)
    }

    /// The value given to a call at `range`.
    pub(super) fn value_at(&self, range: &Range<usize>) -> Option<Node<'a>> {
        let start = range.start;
        let mut node = self.tree.root_node().descendant_for_byte_range(start, start + 1)?;
        while let Some(parent) = node.parent().filter(|parent| parent.start_byte() == start && parent.end_byte() <= range.end)
            && !matches!(parent.kind(), "value_argument" | "annotated_lambda")
        {
            node = parent;
        }
        // `order` of Kotlin's `find(id = order)`.
        let argument = node.parent().filter(|parent| parent.kind() == "value_argument" && parent.named_child_count() > 1);
        match argument.filter(|argument| argument.start_byte() == start && argument.end_byte() <= range.end) {
            Some(argument) => last_child(argument),
            None => Some(node),
        }
    }

    /// The type `function`, a lambda or a reference (`Order::getCustomer`),
    /// returns.
    pub(super) fn returned_by(&self, function: Node, values_left: usize) -> Option<ReceiverType> {
        if !matches!(function.kind(), "lambda_expression" | "lambda_literal") {
            return self.returned_by_reference(function, values_left);
        }
        let returned = self.type_of_all(&returned_values(function, self.source), values_left)?;
        // `Integer` for `x -> 1`: it is told as a type argument.
        match boxed(&returned.type_name) {
            class if class == returned.type_name || self.language_id == KOTLIN => Some(returned),
            class => Some(self.receiver(class, MemberView::Outside)),
        }
    }

    fn returned_by_reference(&self, reference: Node, values_left: usize) -> Option<ReceiverType> {
        let (owner, name) = self.source[reference.byte_range()].split_once("::")?;
        let (owner, name) = (owner.trim_end(), name.trim_start());
        // `Order::new`, and Kotlin's `::Order`.
        let created = if name == "new" { Some(owner) } else { Some(name).filter(|name| owner.is_empty() && starts_with_a_capital(name)) };
        if let Some(created) = created {
            let around = self.type_around(reference.start_byte()).unwrap_or_default();
            return Some(self.receiver(self.type_named(&around, created), MemberView::Outside));
        }
        let mut links = match owner {
            "" => Vec::new(),
            _ => chain_before(self.tree, self.source, reference.start_byte() + owner.len())?,
        };
        // A type's own member is called on what the function is given, else
        // that is its argument.
        let is_of_type = links.last().is_some_and(|link| link.arguments.is_none() && starts_with_a_capital(link.name));
        let arguments = match self.language_id {
            KOTLIN if is_of_type => None,
            _ => Some(usize::from(!is_of_type)),
        };
        links.push(Link { name, start: reference.end_byte() - name.len(), arguments, given: Vec::new() });
        self.follow(&links, reference.start_byte(), values_left.checked_sub(1)?)
    }
}
