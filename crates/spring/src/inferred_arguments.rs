//! What a call of a generic method or constructor of the project's gives, told
//! by the values it is given: `Reply<Order>` for `Reply.ok(order)`,
//! `new Reply<>(order)` and Kotlin's `Reply(order)`.
//!
//! `call_types` does the same for a library, which knows what every type
//! extends. A source only has the names it writes, so of overloads that may
//! both be meant neither is taken unless they give the same.

use fg_extension::{GivenValue, LambdaParameter, MemberStep};

use crate::call_types::{boxed, element};
use crate::function_types::{receiver_of_function, result_of_function, values_of_function};
use crate::kotlin_view::with_arguments;
use crate::library_types::{UNKNOWN, holds_others, name_and_arguments, name_in_full, without_wildcard};
use crate::type_signature::TypeArguments;

/// A method or a constructor that a call may be of.
pub(crate) struct Signature {
    /// Its own type parameters, each with its bound, or those of the type it
    /// creates.
    pub parameters: Vec<(String, Option<String>)>,
    /// The type and the name of each value it takes. That of the last may end
    /// in `...`.
    pub takes: Vec<(String, String)>,
    pub returns: String,
}

/// Whether `returned` may tell more for `step` once the types of the values it
/// is given are known.
pub(crate) fn depends_on_arguments(signatures: &[Signature], step: &MemberStep) -> bool {
    let fitting = fitting(signatures, step);
    let is_told = |signature: &&Signature| {
        let count = signature.parameters.len();
        (count > 0 && step.type_arguments.len() == count) || !names_any(&signature.returns, &signature.parameters)
    };
    let are_alike = fitting.windows(2).all(|pair| pair[0].returns == pair[1].returns);
    step.returns.is_none() && !step.given.is_empty() && !(are_alike && fitting.iter().all(is_told))
}

/// The type of the call `step`, which is of one of `signatures`. `None` when it
/// is not told, or may be one of several.
pub(crate) fn returned(signatures: &[Signature], step: &MemberStep) -> Option<String> {
    let fits: Vec<(&Signature, Vec<Fit>)> =
        fitting(signatures, step).into_iter().filter_map(|signature| Some((signature, signature.fits(step)?))).collect();
    let is_exact = |fits: &[Fit]| fits.iter().all(|fit| *fit == Fit::Exact);
    let has_unsure = fits.iter().any(|(_, fits)| fits.contains(&Fit::Unsure));
    let of_any = |fits: &[Fit]| fits.iter().filter(|fit| **fit == Fit::Any).count();
    // The best way that any of them goes with the values.
    let rank = |fits: &[Fit]| match () {
        _ if is_exact(fits) => 0,
        _ if has_unsure => 1,
        _ => 1 + of_any(fits),
    };
    let nearest = fits.iter().map(|(_, fits)| rank(fits)).min()?;
    let nearest = fits.iter().filter(|(_, fits)| rank(fits) == nearest).map(|(signature, _)| *signature);
    let told = nearest.map(|signature| signature.returned(step));
    told.reduce(|first, other| if first == other { first } else { None })?
}

/// What each of `parameters` that `pattern`, a type written with them, names is
/// for a value of the type `written`. Those that it does not tell are left out.
pub(crate) fn found_in(parameters: &[String], pattern: &str, written: &str) -> TypeArguments {
    let parameters = parameters.iter().map(|name| (name.clone(), None)).collect();
    let signature = Signature { parameters, takes: Vec::new(), returns: String::new() };
    let mut found = Vec::new();
    signature.find_parameters(pattern, written, &mut found, 0);
    found.retain(|(_, argument)| argument != UNKNOWN);
    found
}

/// What the declaration of a call tells of a parameter of a function it is
/// given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Taken {
    /// Its type.
    Value(String),
    /// The type that stands for the function, whose own declaration tells.
    By(String),
}

/// What `parameter`, of a function given to the call `step`, is, the call being
/// of one of `signatures`. `None` when it is not told, or may be one of several.
pub(crate) fn taken(signatures: &[Signature], step: &MemberStep, parameter: &LambdaParameter) -> Option<Taken> {
    let told = with_function(signatures, step, parameter.function).filter_map(|(signature, function)| {
        if matches!(simple_name(function), "Object" | "Any") {
            return None;
        }
        match values_of_function(function) {
            Some(values) if values.len() != parameter.count => None,
            Some(values) => Some(signature.known(values.get(parameter.index)?, step).map(Taken::Value)),
            None => Some(signature.known(function, step).map(Taken::By)),
        }
    });
    told.reduce(|first, other| if first == other { first } else { None })?
}

/// What `this` is in the `function`th value given to the call `step`, which is
/// of one of `signatures`. `None` when it is what it is around the call.
pub(crate) fn receiver(signatures: &[Signature], step: &MemberStep, function: usize) -> Option<Taken> {
    let told = with_function(signatures, step, function).filter_map(|(signature, function)| match receiver_of_function(function) {
        Some(receiver) => Some(signature.known(receiver, step).map(Taken::Value)),
        None if values_of_function(function).is_some() || matches!(simple_name(function), "Object" | "Any") => None,
        None => Some(signature.known(function, step).map(Taken::By)),
    });
    told.reduce(|first, other| if first == other { first } else { None })?
}

/// Those of `signatures` that the call `step` may be of, each with the type of
/// the parameter that takes the `function`th value.
fn with_function<'a>(
    signatures: &'a [Signature],
    step: &'a MemberStep,
    function: usize,
) -> impl Iterator<Item = (&'a Signature, &'a str)> {
    let fitting = fitting(signatures, step).into_iter().filter(|signature| signature.fits(step).is_some());
    fitting.filter_map(move |signature| {
        Some((signature, signature.parameter_of(step.given.get(function)?, function, step.given.len())?))
    })
}

/// Whether `taken` or `receiver` may tell more for `step` once the types of the values it is
/// given are known.
pub(crate) fn taken_depends_on_arguments(signatures: &[Signature], step: &MemberStep) -> bool {
    let fitting = fitting(signatures, step);
    let is_told = |signature: &&Signature| signature.parameters.is_empty() || signature.parameters.len() == step.type_arguments.len();
    fitting.len() > 1 || !fitting.iter().all(is_told)
}

/// Those that take as many values as `step` gives: else a `vararg`, else those
/// that take more, which Kotlin may have a default for.
fn fitting<'a>(signatures: &'a [Signature], step: &MemberStep) -> Vec<&'a Signature> {
    let count = step.arguments.unwrap_or_default();
    let those = |is_wanted: &dyn Fn(&Signature) -> bool| signatures.iter().filter(|signature| is_wanted(signature)).collect::<Vec<_>>();
    let ways: [&dyn Fn(&Signature) -> bool; 3] = [
        &|signature| signature.takes.len() == count,
        &|signature| signature.is_variadic() && count + 1 >= signature.takes.len(),
        &|signature| signature.takes.len() > count,
    ];
    ways.into_iter().map(those).find(|found| !found.is_empty()).unwrap_or_default()
}

/// How a value goes with the parameter that takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    Exact,
    /// The parameter takes any value.
    Any,
    /// Only the declarations of the two types tell.
    Unsure,
}

impl Signature {
    fn is_variadic(&self) -> bool {
        self.takes.last().is_some_and(|(type_, _)| type_.ends_with("..."))
    }

    /// The type of the parameter that takes `given`, the value `at` of `count`.
    fn parameter_of(&self, given: &GivenValue, at: usize, count: usize) -> Option<&str> {
        let last = self.takes.len().checked_sub(1)?;
        let at = match &given.name {
            Some(name) => self.takes.iter().position(|(_, known)| known == name)?,
            None if at >= last && self.is_variadic() => last,
            // Kotlin's lambda after the parentheses is the last, whatever is
            // left out before it.
            None if given.is_function && at + 1 == count => last,
            None => at,
        };
        self.takes.get(at).map(|(type_, _)| type_.trim_end_matches("..."))
    }

    /// The values `step` gives, each with its type and that of its parameter.
    fn given<'a>(&'a self, step: &'a MemberStep) -> impl Iterator<Item = (&'a GivenValue, Option<&'a str>, &'a str)> {
        let count = step.given.len();
        step.given.iter().enumerate().filter_map(move |(at, given)| {
            let parameter = self.parameter_of(given, at, count)?;
            // The core may have followed the function already.
            let returned = step.returns.as_deref().filter(|_| given.is_function && at + 1 == count);
            Some((given, given.type_.as_ref().or(returned).map(name_in_full), parameter))
        })
    }

    /// How each value `step` gives goes with this, `None` when one cannot be
    /// given.
    fn fits(&self, step: &MemberStep) -> Option<Vec<Fit>> {
        let fit = |(given, written, parameter): (&GivenValue, Option<&str>, &str)| {
            let parameter = without_wildcard(parameter).trim_end_matches('?');
            if given.is_function {
                let takes_none = is_final(parameter) || element(parameter).is_some() || is_one_of(&self.parameters, parameter);
                return (!takes_none).then_some(Fit::Exact);
            }
            let is_one = given.supertypes.iter().any(|supertype| simple_name(supertype) == simple_name(parameter));
            match written.map_or(Some(Fit::Unsure), |written| self.fit(written, parameter)) {
                Some(Fit::Unsure) if is_one => Some(Fit::Exact),
                fit => fit,
            }
        };
        self.given(step).map(fit).collect()
    }

    fn fit(&self, written: &str, parameter: &str) -> Option<Fit> {
        if let Some((_, bound)) = self.parameters.iter().find(|(name, _)| name == parameter) {
            return Some(if bound.is_some() { Fit::Unsure } else { Fit::Any });
        }
        if matches!(simple_name(parameter), "Object" | "Any") {
            return Some(Fit::Any);
        }
        match (element(written), element(parameter)) {
            (Some(written), Some(parameter)) => return self.fit(written, parameter),
            (None, None) => {}
            _ => return None,
        }
        let (written, parameter) = (simple_name(written), simple_name(parameter));
        let is_text = |name: &str| name == "String";
        let is_unsure = match (is_final(written), is_final(parameter)) {
            _ if same_final(written, parameter) => return Some(Fit::Exact),
            (false, false) => true,
            (true, true) => !is_text(written) && !is_text(parameter),
            // What a number or a text extends.
            (true, false) => matches!(parameter, "CharSequence" | "Comparable" | "Number" | "Serializable"),
            (false, true) => false,
        };
        is_unsure.then_some(Fit::Unsure)
    }

    /// What each type parameter is for the values of `step`. One that they do
    /// not tell is any type.
    fn inferred(&self, step: &MemberStep) -> TypeArguments {
        let mut found: TypeArguments = Vec::new();
        if step.type_arguments.len() == self.parameters.len() {
            let written = self.parameters.iter().zip(&step.type_arguments);
            found.extend(written.map(|((name, _), argument)| (name.clone(), argument.clone())));
        } else {
            for (given, written, parameter) in self.given(step) {
                let parameter = if given.is_function { result_of_function(parameter) } else { Some(parameter) };
                if let (Some(written), Some(parameter)) = (written, parameter) {
                    let as_parameter = given.supertypes.iter().find(|supertype| simple_name(supertype) == simple_name(parameter));
                    let is_itself = simple_name(written) == simple_name(parameter);
                    let written = as_parameter.filter(|_| !is_itself).map_or(written, String::as_str);
                    self.find_parameters(parameter, written, &mut found, 0);
                }
            }
        }
        for (name, _) in &self.parameters {
            if !found.iter().any(|(known, _)| known == name) {
                found.push((name.clone(), UNKNOWN.to_string()));
            }
        }
        found
    }

    /// `written`, a type this takes, for the values of `step`. `None` for a type
    /// parameter that they do not tell and that has no bound.
    fn known(&self, written: &str, step: &MemberStep) -> Option<String> {
        let written = without_wildcard(written);
        let found = self.inferred(step);
        let itself = written.trim_end_matches('?');
        if found.iter().any(|(name, argument)| name == itself && argument == UNKNOWN) {
            return self.parameters.iter().find(|(name, _)| name == itself)?.1.as_ref().map(|bound| with_arguments(bound, &found));
        }
        Some(with_arguments(written, &found)).filter(|written| written != UNKNOWN)
    }

    /// What this gives for the values of `step`.
    fn returned(&self, step: &MemberStep) -> Option<String> {
        let found = self.inferred(step);
        let itself = self.returns.trim_end_matches('?');
        let is_unknown = found.iter().any(|(name, argument)| name == itself && argument == UNKNOWN);
        let returns = if is_unknown {
            self.parameters.iter().find(|(name, _)| name == itself)?.1.as_ref()?
        } else {
            &self.returns
        };
        Some(with_arguments(returns, &found))
    }

    /// Finds in `pattern`, the type of a parameter, what each type parameter in
    /// it is for a value of the type `written`. One that would be two types is
    /// not known.
    fn find_parameters(&self, pattern: &str, written: &str, found: &mut TypeArguments, depth: usize) {
        const MAX_DEPTH: usize = 8;
        let (pattern, written) = (without_wildcard(pattern).trim_end_matches('?'), without_wildcard(written).trim_end_matches('?'));
        if written == UNKNOWN || written.is_empty() || depth > MAX_DEPTH {
            return;
        }
        if is_one_of(&self.parameters, pattern) {
            let written = boxed(written);
            match found.iter_mut().find(|(name, _)| name == pattern) {
                Some((_, known)) if *known != written => *known = UNKNOWN.to_string(),
                Some(_) => {}
                None => found.push((pattern.to_string(), written)),
            }
            return;
        }
        if let (Some(pattern), Some(written)) = (element(pattern), element(written)) {
            return self.find_parameters(pattern, written, found, depth + 1);
        }
        let (Some((name, patterns)), Some((of_given, arguments))) = (name_and_arguments(pattern), name_and_arguments(written)) else {
            return;
        };
        // A `List<Order>` given for a `Collection<T>` holds the same.
        let holds_the_same = patterns.len() == arguments.len() && holds_others(pattern) && holds_others(written);
        if simple_name(name) == simple_name(of_given) || holds_the_same {
            for (pattern, written) in patterns.into_iter().zip(arguments) {
                self.find_parameters(pattern, written, found, depth + 1);
            }
        }
    }
}

fn is_one_of(parameters: &[(String, Option<String>)], name: &str) -> bool {
    parameters.iter().any(|(parameter, _)| parameter == name)
}

/// Whether `written` names any of `parameters`.
fn names_any(written: &str, parameters: &[(String, Option<String>)]) -> bool {
    written.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.'))).any(|word| is_one_of(parameters, word))
}

/// `Order` of `com.example.Order<Line>`.
fn simple_name(written: &str) -> &str {
    let name = written.split('<').next().unwrap_or(written).trim_end().trim_end_matches('?');
    name.rsplit('.').next().unwrap_or(name)
}

/// The types that no other extends, by the names of both languages, a line for
/// those that are one.
const FINAL: &[&[&str]] = &[
    &["String"],
    &["boolean", "Boolean"],
    &["char", "Char", "Character"],
    &["byte", "Byte"],
    &["short", "Short"],
    &["int", "Int", "Integer"],
    &["long", "Long"],
    &["float", "Float"],
    &["double", "Double"],
];

fn is_final(name: &str) -> bool {
    FINAL.iter().any(|names| names.contains(&simple_name(name)))
}

fn same_final(one: &str, other: &str) -> bool {
    one == other || FINAL.iter().any(|names| names.contains(&one) && names.contains(&other))
}

#[cfg(test)]
#[path = "inferred_arguments_test.rs"]
mod inferred_arguments_test;
