//! The steps an expression stands for, and what the method a call names takes.

use std::ops::Range;

use fg_extension::{GivenValue, LambdaParameter, MemberStep, MemberView, ReceiverType, StepKind, TypeMember};

use super::values::is_function;
use super::{Model, members_named, values_to_implement};
use crate::constructors::constructors;
use crate::imports::imported_paths;
use crate::inferred_arguments::{Signature, Taken};
use crate::kotlin_view::with_arguments;
use crate::library_types::{CONSTRUCTOR, call, is_its_receiver, is_made_of_what_is_returned, name_and_arguments};
use crate::methods::MethodSignature;
use crate::receiver_chain::{Link, before_type_arguments};
use crate::static_members::static_members;
use crate::type_parameters::type_parameters;
use crate::type_signature::TypeArguments;
use crate::{JAVA, KOTLIN};

impl<'a> Model<'a> {
    /// The members `link` stands for: more than one for some collectors, none
    /// for a call that gives what it is called on.
    pub(super) fn steps(&self, link: &Link, values_left: usize) -> Vec<MemberStep> {
        let function = self.function_given(link);
        if self.language_id == KOTLIN && function.is_some() && is_its_receiver(link.name) {
            return Vec::new();
        }
        if link.name == "collect"
            && let Some(steps) = self.collected(link, values_left)
        {
            return steps;
        }
        let returns = function
            .filter(|_| is_made_of_what_is_returned(link.name))
            .and_then(|function| self.returned_by(function, values_left));
        vec![MemberStep {
            name: link.name.to_string(),
            arguments: link.arguments,
            returns: returns.map(Box::new),
            given: link.given.iter().map(|range| self.given(range.clone())).collect(),
            type_arguments: self.written_type_arguments(link),
            ..call(link.name)
        }]
    }

    /// `step`, which may only tell where the values are that it is given.
    pub(super) fn with_given(&self, mut step: MemberStep) -> MemberStep {
        step.given = step.given.into_iter().map(|given| self.given(given.range)).collect();
        step
    }

    pub(super) fn given(&self, range: Range<usize>) -> GivenValue {
        let value = self.value_at(&range);
        let is_function = value.is_some_and(|value| is_function(value, self.source));
        let before = value.and_then(|value| self.source.get(range.start..value.start_byte())).unwrap_or_default();
        let name = before.trim_end().strip_suffix('=').map(|name| name.trim_end().to_string());
        GivenValue { supertypes: Vec::new(), range, is_function, name, type_: None }
    }

    /// The step that tells the type arguments of `created`, which `link`
    /// creates, by the values it is given. `None` where they are written, or the
    /// type has none; Java's `new Foo(1)` without `<>` does without them.
    pub(super) fn creation(&self, link: &Link, created: &ReceiverType) -> Option<MemberStep> {
        let after = &self.source[link.start + link.name.len()..];
        let is_open = match self.language_id {
            JAVA => after.trim_start().strip_prefix('<').is_some_and(|after| after.trim_start().starts_with('>')),
            _ => !after.trim_start().starts_with('<'),
        };
        let is_generic = || !created.in_this_file || !self.constructors(&created.type_name).is_empty();
        (is_open && !link.given.is_empty() && is_generic()).then(|| MemberStep {
            arguments: link.arguments,
            given: link.given.iter().map(|range| self.given(range.clone())).collect(),
            kind: StepKind::Creation,
            ..call(link.name)
        })
    }

    /// The type arguments that the call `link` is written with, by their names
    /// in full: after its name in Kotlin, before it in Java.
    pub(super) fn written_type_arguments(&self, link: &Link) -> Vec<String> {
        let is_name = self.source.get(link.start..).is_some_and(|rest| !link.name.is_empty() && rest.starts_with(link.name));
        if link.arguments.is_none() || !is_name {
            return Vec::new();
        }
        let written = match self.language_id {
            JAVA => {
                let before = self.source[..link.start].trim_end();
                &before[before_type_arguments(before)..]
            }
            _ => self.type_arguments_after(link),
        };
        let around = self.type_around(link.start).unwrap_or_default();
        let imports = imported_paths(self.tree.root_node(), self.source, self.language_id);
        let arguments = name_and_arguments(written).map(|(_, arguments)| arguments).unwrap_or_default();
        arguments.into_iter().map(|argument| self.in_full(&self.type_named(&around, argument), &imports)).collect()
    }

    /// What `step`, a call of a member of `type_name` or of its constructor, may
    /// be of, the type being given `arguments`.
    pub(super) fn signatures_of(&self, type_name: &str, arguments: &TypeArguments, step: &MemberStep) -> Vec<Signature> {
        if step.name != CONSTRUCTOR {
            let methods = members_named(self.language_id, self.tree, self.source, type_name, step);
            return self.signatures(type_name, arguments, &methods);
        }
        // Those that are not written are told by the other values.
        let declaration = self.types.find(self.tree, self.source, type_name).filter(|_| arguments.is_empty());
        let parameters = declaration.map(|declaration| type_parameters(declaration, self.source)).unwrap_or_default();
        let all = constructors(self.language_id, self.tree, self.source, type_name).into_iter();
        all.map(|created| Signature { parameters: parameters.clone(), takes: created.params, returns: String::new() }).collect()
    }

    /// What creates a value of the type `type_name` of this source, none when
    /// it takes no type arguments.
    pub(super) fn constructors(&self, type_name: &str) -> Vec<Signature> {
        let declaration = self.types.find(self.tree, self.source, type_name);
        let parameters = declaration.map(|declaration| type_parameters(declaration, self.source)).unwrap_or_default();
        if parameters.is_empty() {
            return Vec::new();
        }
        let names: Vec<&str> = parameters.iter().map(|(name, _)| name.as_str()).collect();
        let returns = format!("{type_name}<{}>", names.join(", "));
        let all = constructors(self.language_id, self.tree, self.source, type_name).into_iter();
        all.map(|created| Signature { parameters: parameters.clone(), takes: created.params, returns: returns.clone() }).collect()
    }

    /// The type of `parameter`, of a function given to a member of `type_name`,
    /// from what the member's declaration tells of it.
    pub fn taken(&self, type_name: &str, arguments: &TypeArguments, taken: Taken, parameter: &LambdaParameter) -> Option<ReceiverType> {
        let of = |written: &str| self.seen_in(type_name, arguments, written);
        Some(match taken {
            Taken::Value(written) => of(&written),
            Taken::By(function) => {
                let kind = StepKind::ValueTaken { index: parameter.index, count: parameter.count };
                let mut function = of(&function);
                function.steps.push(MemberStep { arguments: None, kind, ..call("") });
                function
            }
        })
    }

    /// What `this` is in a function given to a member of `type_name`, from what
    /// the member's declaration tells of it.
    pub fn receiver_taken(&self, type_name: &str, arguments: &TypeArguments, taken: Taken) -> ReceiverType {
        match taken {
            Taken::Value(written) => self.seen_in(type_name, arguments, &written),
            Taken::By(function) => {
                let mut function = self.seen_in(type_name, arguments, &function);
                function.steps.push(MemberStep { arguments: None, kind: StepKind::LambdaReceiver { function: 0 }, ..call("") });
                function
            }
        }
    }

    /// The type `written` in the body of `type_name`, given `arguments`.
    pub(super) fn seen_in(&self, type_name: &str, arguments: &TypeArguments, written: &str) -> ReceiverType {
        let written = self.standing_for(type_name, arguments, written);
        self.receiver(self.type_named(type_name, &written), MemberView::Outside)
    }

    /// The `index`th of the `count` values that a function takes which stands
    /// for a value of `type_name`: those of the one method it has to implement.
    pub(super) fn value_taken(&self, type_name: &str, arguments: &TypeArguments, index: usize, count: usize) -> Option<ReceiverType> {
        let values = values_to_implement(self.language_id, self.types.find(self.tree, self.source, type_name)?, self.source)?;
        let (_, written) = values.get(index).filter(|_| values.len() == count)?;
        let written = self.standing_for(type_name, arguments, written);
        Some(self.receiver(self.type_named(type_name, &written), MemberView::Outside))
    }

    /// `methods`, which `type_name` declares, for one that is given `arguments`.
    pub(super) fn signatures(&self, type_name: &str, arguments: &TypeArguments, methods: &[TypeMember]) -> Vec<Signature> {
        let signature = |method: &TypeMember| {
            let parameters = self.parameters_of(type_name, method);
            let is_own = |name: &str| parameters.iter().any(|(own, _)| own == name);
            // Its own hide the type's of the same name.
            let arguments: TypeArguments = arguments.iter().filter(|(name, _)| !is_own(name)).cloned().collect();
            let returns = if is_own(method.type_text.trim_end_matches('?')) {
                method.type_text.clone()
            } else {
                self.standing_for(type_name, &arguments, &method.type_text)
            };
            let given = |type_: &String| match type_.strip_suffix("...") {
                Some(repeated) => with_arguments(repeated, &arguments) + "...",
                None => with_arguments(type_, &arguments),
            };
            let takes = method.params.iter().map(|(type_, name)| (given(type_), name.clone())).collect();
            Signature { parameters, takes, returns }
        };
        methods.iter().map(signature).collect()
    }

    /// The type parameters that `method` of `type_name` has of its own.
    fn parameters_of(&self, type_name: &str, method: &TypeMember) -> Vec<(String, Option<String>)> {
        let is_it = |found: &MethodSignature| found.name == method.name && found.params == method.params;
        if let Some((written, _)) = self.methods_named(type_name, &method.name).into_iter().find(|(_, found)| is_it(found)) {
            return type_parameters(written, self.source);
        }
        // A static one that Lombok adds has the type's: `<T> Reply<T> of(T data)`.
        let is_static = || self.language_id == JAVA && static_members(self.tree, self.source, type_name, false).1.iter().any(is_it);
        let declaration = self.types.find(self.tree, self.source, type_name).filter(|_| is_static());
        declaration.map(|declaration| type_parameters(declaration, self.source)).unwrap_or_default()
    }
}
