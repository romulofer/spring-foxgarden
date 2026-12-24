//! What a call of a library's function gives, told by what it is given:
//! `List<Order>` for `List.of(order)`, `Order` for `getBean(Order.class)`, and
//! which of several functions of the same name it is.

use fg_extension::{GivenValue, LambdaParameter, MemberStep};

use crate::library_types::{UNKNOWN, name_and_arguments, name_in_full, without_wildcard};
use crate::type_signature::{MethodType, OBJECT, TypeArguments, match_parameters};

/// A function that a call may be of.
pub(crate) struct Callee {
    pub type_: MethodType,
    /// The parameter that takes any number of values, whose type is that of
    /// one of them.
    pub variadic: Option<usize>,
    /// What its parameters are called, for a call that names them. Empty where
    /// that is not known.
    pub names: Vec<String>,
}

/// What a language tells of the types a library names.
pub(crate) trait Types {
    /// `written`, then every type it extends or implements with its arguments,
    /// the nearest first. Empty for a type that is not known.
    fn with_supertypes(&self, written: &str) -> Vec<String>;

    /// What a function returns that `written`, the type of a parameter, stands
    /// for: `R` of `Function<T, R>`. `None` for a type of another kind.
    fn result_of_function(&self, written: &str) -> Option<String>;

    /// The types of the values that function takes: `T` of it.
    fn values_of_function(&self, written: &str) -> Option<Vec<String>>;

    /// What `this` is in it: `T` of Kotlin's `T.() -> Unit`, nothing for most.
    fn receiver_of_function(&self, written: &str) -> Option<String>;
}

/// `types`, and what is told with the values given to a call: a library knows no
/// type of the project.
struct WithGiven<'a> {
    types: &'a dyn Types,
    step: &'a MemberStep,
}

impl Types for WithGiven<'_> {
    fn with_supertypes(&self, written: &str) -> Vec<String> {
        let known = self.types.with_supertypes(written);
        let is_it = |given: &&GivenValue| given.type_.as_ref().is_some_and(|type_| name_in_full(type_) == written);
        match self.step.given.iter().find(is_it).filter(|_| known.is_empty()) {
            Some(given) => std::iter::once(written.to_string()).chain(given.supertypes.iter().cloned()).collect(),
            None => known,
        }
    }

    fn result_of_function(&self, written: &str) -> Option<String> {
        self.types.result_of_function(written)
    }

    fn values_of_function(&self, written: &str) -> Option<Vec<String>> {
        self.types.values_of_function(written)
    }

    fn receiver_of_function(&self, written: &str) -> Option<String> {
        self.types.receiver_of_function(written)
    }
}

/// The type of the call `step`, which may be of any of `callees`: `None` when
/// there are none, `Some(None)` when it is not told.
pub(crate) fn told(callees: Vec<Callee>, step: &MemberStep, types: &dyn Types) -> Option<Option<String>> {
    let types = &WithGiven { types, step };
    let distances: Vec<Option<usize>> = callees.iter().map(|callee| callee.distance(step, types)).collect();
    let nearest = distances.iter().flatten().min().copied();
    let is_nearest = |distance: &Option<usize>| *distance == nearest;
    alike(callees.iter().zip(&distances).filter(|(_, distance)| is_nearest(distance)).map(|(callee, _)| callee.returned(step, types)))
}

/// What `parameter`, of a function given to the call `step`, is, the call being
/// of one of `callees`. `None` when it is not told, or may be one of several.
pub(crate) fn taken(callees: &[Callee], step: &MemberStep, parameter: &LambdaParameter, types: &dyn Types) -> Option<String> {
    let types = &WithGiven { types, step };
    let given = step.given.get(parameter.function)?;
    let fitting = callees.iter().filter_map(|callee| {
        let function = callee.parameter_of(parameter.function, step, given.is_function)?;
        let values = types.values_of_function(function).filter(|values| values.len() == parameter.count)?;
        Some((callee.distance(step, types)?, callee, values.into_iter().nth(parameter.index)?))
    });
    let fitting: Vec<(usize, &Callee, String)> = fitting.collect();
    let nearest = fitting.iter().map(|(distance, ..)| *distance).min()?;
    let nearest = fitting.iter().filter(|(distance, ..)| *distance == nearest);
    alike(nearest.map(|(_, callee, value)| callee.known(value, step, types)))?
}

/// What `this` is in the `at`th value given to the call `step`, which is of one
/// of `callees`. `None` when it is what it is around the call.
pub(crate) fn receiver(callees: &[Callee], step: &MemberStep, at: usize, types: &dyn Types) -> Option<String> {
    let types = &WithGiven { types, step };
    let fitting = callees.iter().filter_map(|callee| {
        let receiver = types.receiver_of_function(callee.parameter_of(at, step, true)?)?;
        callee.distance(step, types)?;
        Some(callee.known(&receiver, step, types))
    });
    alike(fitting)?
}

/// Whether any of `callees` can be given a function with a `this` of its own as
/// the `at`th value.
pub(crate) fn has_receiver(callees: &[Callee], step: &MemberStep, at: usize, types: &dyn Types) -> bool {
    let function = |callee: &Callee| types.receiver_of_function(callee.parameter_of(at, step, true)?);
    callees.iter().any(|callee| function(callee).is_some())
}

/// Whether any of `callees` can be given the function that `parameter` is of.
/// `Map` has two `forEach`, each declared by another type.
pub(crate) fn takes_function(callees: &[Callee], step: &MemberStep, parameter: &LambdaParameter, types: &dyn Types) -> bool {
    callees.iter().any(|callee| {
        let function = callee.parameter_of(parameter.function, step, true);
        function.and_then(|function| types.values_of_function(function)).is_some_and(|values| values.len() == parameter.count)
    })
}

/// Whether `taken` or `receiver` may tell more for `step` once the types of the values it is
/// given are known.
pub(crate) fn taken_depends_on_arguments(callees: &[Callee], step: &MemberStep) -> bool {
    let is_told = |callee: &Callee| callee.type_.parameters.is_empty() || callee.written_arguments(step).is_some();
    callees.len() > 1 || !callees.iter().all(is_told)
}

/// Whether `told` may tell another type for `step` once those of the values it
/// is given are known.
pub(crate) fn depends_on_arguments(callees: &[Callee], step: &MemberStep) -> bool {
    let is_told = |callee: &Callee| {
        let MethodType { parameters, returns, .. } = &callee.type_;
        !returns.split(|c: char| !(c.is_alphanumeric() || "_$.".contains(c))).any(|word| parameters.iter().any(|(name, _)| name == word))
    };
    let is_told = |callee: &Callee| callee.written_arguments(step).is_some() || is_told(callee);
    let are_alike = callees.windows(2).all(|pair| pair[0].type_.returns == pair[1].type_.returns);
    step.returns.is_none() && !step.given.is_empty() && !(are_alike && callees.iter().all(is_told))
}

/// The one all of `told` are, or `Some(None)` when they differ.
pub(crate) fn alike(told: impl Iterator<Item = Option<String>>) -> Option<Option<String>> {
    told.reduce(|first, other| if first == other { first } else { None })
}

/// A value given to a function.
struct Given<'a> {
    is_function: bool,
    /// Its type or, for a function, that of what it returns.
    written: Option<&'a str>,
    /// Whether that is of what an array given for a variadic parameter holds.
    is_array: bool,
    /// The type of the parameter that takes it.
    parameter: &'a str,
}

impl Callee {
    /// The type of the parameter that takes the value `at` of those `step` gives.
    fn parameter_of(&self, at: usize, step: &MemberStep, is_function: bool) -> Option<&str> {
        let (parameters, count) = (&self.type_.arguments, step.given.len());
        let name = step.given.get(at).and_then(|given| given.name.as_ref());
        let at = match self.variadic {
            _ if let Some(name) = name => self.names.iter().position(|known| known == name)?,
            Some(variadic) if at >= variadic => {
                let taken = (count + 1).saturating_sub(parameters.len());
                if at < variadic + taken { variadic } else { at + 1 - taken }
            }
            // Kotlin's lambda after the parentheses is the last, whatever is
            // left out before it.
            _ if is_function && at + 1 == count => parameters.len().checked_sub(1)?,
            _ => at,
        };
        parameters.get(at).map(String::as_str)
    }

    /// The values `step` gives, each for the parameter that takes it.
    fn given<'a>(&'a self, step: &'a MemberStep) -> impl Iterator<Item = Given<'a>> {
        let count = step.given.len();
        step.given.iter().enumerate().filter_map(move |(at, given)| {
            let parameter = self.parameter_of(at, step, given.is_function)?;
            let written = given.type_.as_ref().map(name_in_full);
            // Java takes an array for the values. Kotlin has `*array` for that,
            // and names its own, but takes one for a parameter it names.
            let is_java = |written: &&str| !written.starts_with("kotlin.");
            let is_last = self.variadic == Some(at) && count == self.type_.arguments.len();
            let is_named = given.name.is_some() && given.name.as_ref() == self.variadic.and_then(|variadic| self.names.get(variadic));
            let values = written.filter(|written| is_named || (is_last && is_java(written))).and_then(element);
            let values = values.filter(|values| !is_primitive(values));
            Some(Given { is_function: given.is_function, written: values.or(written.filter(|_| !is_named)), is_array: values.is_some(), parameter })
        })
    }

    /// How far the types of the parameters are from those of the values `step`
    /// gives, `None` when one of them cannot be given.
    fn distance(&self, step: &MemberStep, types: &dyn Types) -> Option<usize> {
        let is_other = |given: &GivenValue| given.name.as_ref().is_some_and(|name| !self.names.contains(name));
        if !self.names.is_empty() && step.given.iter().any(is_other) {
            return None;
        }
        let is_open = usize::from(self.variadic.is_some());
        self.given(step).try_fold(is_open, |sum, given| Some(sum + self.distance_of(&given, types)?))
    }

    fn distance_of(&self, given: &Given, types: &dyn Types) -> Option<usize> {
        let parameters = &self.type_.parameters;
        let parameter = without_wildcard(given.parameter).trim_end_matches('?');
        if given.is_function {
            let is_other = is_primitive(parameter) || element(parameter).is_some() || parameters.iter().any(|(name, _)| name == parameter);
            let is_function = !is_other
                && (types.result_of_function(parameter).is_some() || types.with_supertypes(parameter).is_empty());
            return is_function.then_some(0);
        }
        let Some(written) = given.written else { return Some(0) };
        let distance = distance(written, parameter, parameters, types)?;
        Some(if given.is_array { 0 } else { distance })
    }

    /// What its type parameters are where `step` is written with them.
    fn written_arguments(&self, step: &MemberStep) -> Option<TypeArguments> {
        let parameters = self.type_.parameters.iter();
        let is_written = !step.type_arguments.is_empty() && step.type_arguments.len() == parameters.len();
        is_written.then(|| parameters.zip(&step.type_arguments).map(|((name, _), argument)| (name.clone(), argument.clone())).collect())
    }

    /// What its own type parameters are in `step`, as far as the values it is
    /// given tell, a function being one: `R` of `map` in
    /// `orders.stream().map(Order::getCustomer)`.
    fn inferred(&self, step: &MemberStep, types: &dyn Types) -> TypeArguments {
        let MethodType { parameters, arguments, .. } = &self.type_;
        let written = self.written_arguments(step);
        let is_written = written.is_some();
        let mut found = written.unwrap_or_default();
        if let Some(given) = step.returns.as_ref().filter(|_| !is_written)
            && let Some((_, of_function)) = arguments.last().and_then(|function| name_and_arguments(function))
            && let Some(result) = of_function.last()
        {
            match_parameters(result, name_in_full(given), parameters, &mut found);
        }
        for Given { is_function, written, parameter, .. } in self.given(step).filter(|_| !is_written) {
            let parameter = if is_function { types.result_of_function(parameter) } else { Some(parameter.to_string()) };
            if let (Some(written), Some(parameter)) = (written, parameter) {
                find_parameters(&parameter, written, parameters, types, &mut found, 0);
            }
        }
        found
    }

    /// `written`, a type it takes, in `step`. `None` for one that is not known
    /// but to be any.
    fn known(&self, written: &str, step: &MemberStep, types: &dyn Types) -> Option<String> {
        let parameters = &self.type_.parameters;
        let written = without_wildcard(written).trim_end_matches('?');
        let known = with_parameters(written, parameters, &self.inferred(step, types));
        let bound = parameters.iter().find(|(name, _)| name == written).map(|(_, bound)| with_parameters(bound, parameters, &Vec::new()));
        let known = if known == UNKNOWN { bound? } else { known };
        (!is_any(&known) && known != UNKNOWN).then(|| boxed(&known))
    }

    /// The type this gives in `step`.
    fn returned(&self, step: &MemberStep, types: &dyn Types) -> Option<String> {
        let MethodType { parameters, returns, .. } = &self.type_;
        let found = self.inferred(step, types);
        if let Some((_, known)) = found.iter().find(|(name, _)| name == returns) {
            return Some(known.clone()).filter(|known| known != UNKNOWN);
        }
        if let Some((_, bound)) = parameters.iter().find(|(name, _)| name == returns) {
            return Some(bound.clone()).filter(|bound| !is_any(bound));
        }
        if !returns.ends_with("[]") && name_and_arguments(returns).is_none() {
            return Some(returns.clone());
        }
        Some(with_parameters(returns, parameters, &found))
    }
}

/// Of a type that takes any value, further than any other.
const FAR: usize = 1000;

/// How far `parameter` is from `written` among the types a value of that one
/// is, `None` when it is none of them.
fn distance(written: &str, parameter: &str, parameters: &TypeArguments, types: &dyn Types) -> Option<usize> {
    if is_any(parameter) {
        return Some(FAR);
    }
    if let Some((_, bound)) = parameters.iter().find(|(name, _)| name == parameter) {
        // `assertThat(Iterable)` comes before one of any `T extends Iterable`.
        return Some(distance(written, bound, parameters, types)? + FAR / 2);
    }
    match (element(written), element(parameter)) {
        (Some(written), Some(parameter)) if is_primitive(written) || is_primitive(parameter) => {
            return (written == parameter).then_some(0);
        }
        // An array of any type is still nearer than any type is.
        (Some(written), Some(parameter)) => return Some(distance(written, parameter, parameters, types)?.min(FAR - 1)),
        (None, None) => {}
        _ => return None,
    }
    if name_of(written) == name_of(parameter) {
        return Some(0);
    }
    let width = |name: &str| WIDENED.iter().position(|known| *known == name);
    if let (Some(from), Some(to)) = (width(written), width(parameter)) {
        return to.checked_sub(from);
    }
    // One in its class is further than any wider one.
    let is_boxed = is_primitive(written) || is_primitive(parameter);
    let (written, parameter) = (boxed(written), boxed(parameter));
    let supertypes = types.with_supertypes(&written);
    let at = supertypes.iter().position(|supertype| name_of(supertype) == name_of(&parameter));
    at.map(|at| at + if is_boxed { WIDENED.len() } else { 0 })
}

/// Finds in `pattern`, the type of a parameter that names some of
/// `parameters`, what each of these is for a value of the type `written`. One
/// that would be two types is not known.
fn find_parameters(
    pattern: &str,
    written: &str,
    parameters: &TypeArguments,
    types: &dyn Types,
    found: &mut TypeArguments,
    depth: usize,
) {
    const MAX_DEPTH: usize = 8;
    let (pattern, written) = (without_wildcard(pattern).trim_end_matches('?'), without_wildcard(written));
    if written == UNKNOWN || written.is_empty() || depth > MAX_DEPTH {
        return;
    }
    if parameters.iter().any(|(name, _)| name == pattern) {
        let written = boxed(written);
        match found.iter_mut().find(|(name, _)| name == pattern) {
            Some((_, known)) if *known != written => *known = UNKNOWN.to_string(),
            Some(_) => {}
            None => found.push((pattern.to_string(), written)),
        }
        return;
    }
    if let Some(pattern) = element(pattern) {
        if let Some(written) = element(written) {
            find_parameters(pattern, written, parameters, types, found, depth + 1);
        }
        return;
    }
    let Some((name, patterns)) = name_and_arguments(pattern) else { return };
    let same = if name_of(written) == name {
        Some(written.to_string())
    } else {
        types.with_supertypes(written).into_iter().find(|supertype| name_of(supertype) == name)
    };
    let Some(same) = same else { return };
    let arguments = name_and_arguments(&same).map(|(_, arguments)| arguments).unwrap_or_default();
    for (pattern, written) in patterns.into_iter().zip(arguments) {
        find_parameters(pattern, written, parameters, types, found, depth + 1);
    }
}

/// `written` with those of `parameters` in it replaced: by what was `found`,
/// else by `?`.
pub(crate) fn with_parameters(written: &str, parameters: &TypeArguments, found: &TypeArguments) -> String {
    let written = without_wildcard(written);
    if let Some(element) = written.strip_suffix("[]") {
        return with_parameters(element, parameters, found) + "[]";
    }
    if parameters.iter().any(|(name, _)| name == written) {
        return found.iter().find(|(name, _)| name == written).map_or(UNKNOWN.to_string(), |(_, known)| known.clone());
    }
    match name_and_arguments(written) {
        Some((name, inside)) => {
            let inside: Vec<String> = inside.into_iter().map(|argument| with_parameters(argument, parameters, found)).collect();
            format!("{name}<{}>", inside.join(", "))
        }
        None => written.to_string(),
    }
}

/// What an array written `Order[]`, `Array<Order>` or `kotlin.Array<Order>`
/// holds.
pub(crate) fn element(written: &str) -> Option<&str> {
    if let Some(element) = written.strip_suffix("[]") {
        return Some(element);
    }
    let (name, arguments) = name_and_arguments(written)?;
    matches!(name, "Array" | "kotlin.Array").then(|| arguments[0])
}

fn name_of(written: &str) -> &str {
    without_wildcard(written).split('<').next().unwrap_or(written).trim_end_matches('?')
}

fn is_any(written: &str) -> bool {
    matches!(written.trim_end_matches('?'), OBJECT | "kotlin.Any")
}

/// Java's numbers, each fit for a parameter of one after it.
const WIDENED: &[&str] = &["byte", "short", "int", "long", "float", "double"];

fn is_primitive(name: &str) -> bool {
    WIDENED.contains(&name) || matches!(name, "boolean" | "char")
}

/// `java.lang.Integer` for `int`.
pub(crate) fn boxed(written: &str) -> String {
    let class = match written {
        "int" => "Integer",
        "char" => "Character",
        _ if is_primitive(written) => return format!("java.lang.{}{}", written[..1].to_uppercase(), &written[1..]),
        _ => return written.to_string(),
    };
    format!("java.lang.{class}")
}

#[cfg(test)]
#[path = "call_types_test.rs"]
mod call_types_test;
