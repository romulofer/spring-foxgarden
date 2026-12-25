//! What a call gives by its arguments.

use fg_extension::{LambdaParameter, MemberStep, StepKind};

use super::listing::{kotlin_property, suspended};
use super::types::{Method, Type, is_written};
use crate::call_types;
use crate::call_types::{Callee, Types};
use crate::class_file::{Member, SYNTHETIC, VARARGS};
use crate::library_types::CONSTRUCTOR;
use crate::type_signature::{MethodType, class_signature, dotted, field_type, method_type};

/// What a type has under the name a step says.
pub(crate) enum Found {
    /// A field or a property, `None` when its type is not told.
    Value(Option<String>),
    /// Those of its functions that the call may be of.
    Functions(Vec<Callee>),
}

impl Found {
    /// The type of the member `step`.
    pub fn told(self, step: &MemberStep, types: &dyn Types) -> Option<String> {
        match self {
            Self::Value(written) => written,
            Self::Functions(callees) if let StepKind::LambdaParameter(parameter) = &step.kind => {
                call_types::taken(&callees, step, parameter, types)
            }
            Self::Functions(callees) if let StepKind::LambdaReceiver { function } = step.kind => {
                call_types::receiver(&callees, step, function, types)
            }
            Self::Functions(callees) => call_types::told(callees, step, types)?,
        }
    }

    /// Whether it can be `step`, by the function that is given.
    pub fn can_be(&self, step: &MemberStep, types: &dyn Types) -> bool {
        match (self, &step.kind) {
            (Self::Functions(callees), StepKind::LambdaParameter(parameter)) => call_types::takes_function(callees, step, parameter, types),
            (Self::Functions(callees), StepKind::LambdaReceiver { function }) => call_types::has_receiver(callees, step, *function, types),
            _ => true,
        }
    }

    pub fn depends_on_arguments(&self, step: &MemberStep) -> bool {
        match (self, step.kind.is_of_function_given()) {
            (Self::Value(_), _) => false,
            (Self::Functions(callees), true) => call_types::taken_depends_on_arguments(callees, step),
            (Self::Functions(callees), _) => call_types::depends_on_arguments(callees, step),
        }
    }
}

/// The step to what a function takes that implements the interface itself, if
/// `step` is what the constructor of a type gives one: `Comparator { a, b -> }`.
pub(super) fn given_to_implement(step: &MemberStep) -> Option<StepKind> {
    let StepKind::LambdaParameter(LambdaParameter { index, count, .. }) = &step.kind else { return None };
    (step.name == CONSTRUCTOR).then_some(StepKind::ValueTaken { index: *index, count: *count })
}

/// The constructors of `owner` that `step` may be of, each as a function of the
/// type's own parameters. `None` for a type that has none, unless what one of
/// them is given is asked for.
pub(crate) fn created(owner: &Type, step: &MemberStep) -> Option<Found> {
    let of_class = owner.class.signature.as_deref().and_then(|signature| class_signature(signature, &Vec::new()));
    let of_class = of_class.map(|class| class.parameters).unwrap_or_default();
    let names: Vec<&str> = of_class.iter().map(|(name, _)| name.as_str()).collect();
    if names.is_empty() && step.name != CONSTRUCTOR {
        return None;
    }
    let returns = format!("{}<{}>", dotted(&owner.class.name), names.join(", "));
    let constructors = owner.class.methods.iter().filter(|method| method.name == "<init>" && method.access & SYNTHETIC == 0);
    let callees = constructors.filter_map(|member| {
        let MethodType { mut parameters, arguments, .. } = method_type(&member.signature, &Vec::new())?;
        parameters.extend(of_class.iter().cloned());
        called(member, MethodType { parameters, arguments, returns: returns.clone() }, step.arguments?)
    });
    Some(callees.collect::<Vec<_>>()).filter(|callees| !callees.is_empty()).map(Found::Functions)
}

/// The member `step` that `owner` itself declares.
pub(crate) fn found_in(owner: &Type, step: &MemberStep, is_kotlin: bool) -> Option<Found> {
    let Some(count) = step.arguments else {
        let field = owner.class.fields.iter().find(|field| field.name == step.name && is_written(field));
        if let Some(field) = field {
            return Some(Found::Value(field_type(&field.signature, &owner.arguments)));
        }
        let is_getter = |method: &Member| is_kotlin && kotlin_property(&method.name).as_deref() == Some(&step.name);
        let getter = owner.methods_that(is_getter).find(|method| method.type_.arguments.is_empty());
        return getter.map(|getter| Found::Value(Some(getter.type_.returns)));
    };
    let callees = owner.methods_that(|method| method.name == step.name).filter_map(|Method { member, mut type_ }| {
        if is_kotlin && let Some(result) = suspended(&type_.arguments) {
            type_.returns = result;
            type_.arguments.pop();
        }
        called(member, type_, count)
    });
    Some(callees.collect::<Vec<_>>()).filter(|callees| !callees.is_empty()).map(Found::Functions)
}

/// `member`, of the type `type_`, when it can be called with `count` values.
fn called(member: &Member, mut type_: MethodType, count: usize) -> Option<Callee> {
    let last = type_.arguments.last_mut().filter(|_| member.access & VARARGS != 0);
    // Of the array, one value.
    let is_variadic = last.is_some_and(|last| last.strip_suffix("[]").map(str::to_string).map(|value| *last = value).is_some());
    let takes = type_.arguments.len();
    let is_called = takes == count || (is_variadic && count + 1 >= takes);
    is_called.then(|| Callee { type_, variadic: is_variadic.then(|| takes - 1), names: Vec::new() })
}
