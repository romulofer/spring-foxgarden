//! What a call of a library's function gives, told by what it is given:
//! `List<Order>` for `List.of(order)`, `Order` for `getBean(Order.class)`, and
//! which of several functions of the same name it is.

use fg_extension::MemberStep;

use crate::library_types::{UNKNOWN, name_and_arguments, name_in_full, without_wildcard};
use crate::type_signature::{MethodType, OBJECT, TypeArguments, match_parameters};

/// A function that a call may be of.
pub(crate) struct Callee {
    pub type_: MethodType,
    /// The parameter that takes any number of values, whose type is that of
    /// one of them.
    pub variadic: Option<usize>,
}

/// What a language tells of the types a library names.
pub(crate) trait Types {
    /// `written`, then every type it extends or implements with its arguments,
    /// the nearest first. Empty for a type that is not known.
    fn with_supertypes(&self, written: &str) -> Vec<String>;

    /// What a function returns that `written`, the type of a parameter, stands
    /// for: `R` of `Function<T, R>`. `None` for a type of another kind.
    fn result_of_function(&self, written: &str) -> Option<String>;
}

/// The type of the call `step`, which may be of any of `callees`: `None` when
/// there are none, `Some(None)` when it is not told.
pub(crate) fn told(callees: Vec<Callee>, step: &MemberStep, types: &dyn Types) -> Option<Option<String>> {
    let distances: Vec<Option<usize>> = callees.iter().map(|callee| callee.distance(step, types)).collect();
    let nearest = distances.iter().flatten().min().copied();
    let is_nearest = |distance: &Option<usize>| *distance == nearest;
    alike(callees.iter().zip(&distances).filter(|(_, distance)| is_nearest(distance)).map(|(callee, _)| callee.returned(step, types)))
}

/// Whether `told` may tell another type for `step` once those of the values it
/// is given are known.
pub(crate) fn depends_on_arguments(callees: &[Callee], step: &MemberStep) -> bool {
    let is_told = |callee: &Callee| {
        let MethodType { parameters, returns, .. } = &callee.type_;
        !returns.split(|c: char| !(c.is_alphanumeric() || "_$.".contains(c))).any(|word| parameters.iter().any(|(name, _)| name == word))
    };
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
    /// The type of the parameter that takes the value `at` of `count`.
    fn parameter_of(&self, at: usize, count: usize, is_function: bool) -> Option<&str> {
        let parameters = &self.type_.arguments;
        let at = match self.variadic {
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
            let parameter = self.parameter_of(at, count, given.is_function)?;
            let written = given.type_.as_ref().map(name_in_full);
            // Java takes an array for the values. Kotlin has `*array` for that,
            // and names its own.
            let is_last = self.variadic == Some(at) && count == self.type_.arguments.len();
            let values = written.filter(|written| is_last && !written.starts_with("kotlin.")).and_then(element);
            let values = values.filter(|values| !is_primitive(values));
            Some(Given { is_function: given.is_function, written: values.or(written), is_array: values.is_some(), parameter })
        })
    }

    /// How far the types of the parameters are from those of the values `step`
    /// gives, `None` when one of them cannot be given.
    fn distance(&self, step: &MemberStep, types: &dyn Types) -> Option<usize> {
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

    /// The type this gives in `step`. Its own type parameters are known by the
    /// values it is given, a function being one: `R` of `map` in
    /// `orders.stream().map(Order::getCustomer)`.
    fn returned(&self, step: &MemberStep, types: &dyn Types) -> Option<String> {
        let MethodType { parameters, arguments, returns } = &self.type_;
        let mut found = Vec::new();
        if let Some(given) = &step.returns
            && let Some((_, of_function)) = arguments.last().and_then(|function| name_and_arguments(function))
            && let Some(result) = of_function.last()
        {
            match_parameters(result, name_in_full(given), parameters, &mut found);
        }
        for Given { is_function, written, parameter, .. } in self.given(step) {
            let parameter = if is_function { types.result_of_function(parameter) } else { Some(parameter.to_string()) };
            if let (Some(written), Some(parameter)) = (written, parameter) {
                find_parameters(&parameter, written, parameters, types, &mut found, 0);
            }
        }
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
fn element(written: &str) -> Option<&str> {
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
