//! The functions a library declares to extend a type.

use fg_extension::{FreeMember, MemberStep, MemberView, Visibility};

use super::{
    KOTLIN_ANY, KotlinView, Owner, callee, extended, is_called, is_component, seen_outside, with_arguments,
    without_arguments,
};
use crate::call_types::Callee;
use crate::imported_functions::imports_function;
use crate::jvm_library::Found;
use crate::kotlin_library::Declaration;
use crate::kotlin_metadata::{ANY, Callable};
use crate::kotlin_names::in_kotlin;
use crate::library_types::{UNKNOWN, name_and_arguments, without_wildcard};
use crate::type_signature::TypeArguments;

impl<'a> KotlinView<'a> {
    /// `TypeLibrary::extending`
    pub fn extending(&self, type_name: &str, name: Option<&str>) -> Vec<FreeMember> {
        let owners = self.owners(&in_kotlin(type_name));
        let is_wanted = |extension: &Declaration| {
            !extension.is_deprecated && name.map_or(!is_component(&extension.callable.name), |name| extension.callable.name == name)
        };
        let found = self.extensions(&owners, |receiver| self.kotlin.imported_extensions(receiver), is_wanted).into_iter();
        let free = |(extension, arguments, is_common): (&Declaration, TypeArguments, bool)| FreeMember {
            member: self.member_of(&extension.callable, &arguments, is_common),
            extends: vec![extended(extension).to_string()],
            receiver: String::new(),
            type_parameters: Vec::new(),
            qualified_name: extension.qualified_name(),
            visibility: Visibility::Everywhere,
            holder: None,
        };
        found.map(free).collect()
    }

    /// `TypeLibrary::member_extensions`
    pub fn member_extensions(&self, declaring: &str, type_name: &str, name: Option<&str>) -> Vec<FreeMember> {
        let extended = self.owners(&in_kotlin(type_name));
        let declaring = self.owners(&in_kotlin(declaring));
        let mut found: Vec<FreeMember> = Vec::new();
        for owner in declaring.iter() {
            let is_wanted = |callable: &&Callable| name.is_none_or(|name| callable.name == name);
            for callable in owner.extensions().filter(is_wanted) {
                let Some(arguments) = self.extends_one_of(callable, owner, &extended) else { continue };
                found.push(FreeMember {
                    member: self.member_of(callable, &arguments, false),
                    extends: vec![without_arguments(callable.receiver.as_deref().unwrap_or_default()).to_string()],
                    receiver: String::new(),
                    type_parameters: Vec::new(),
                    qualified_name: format!("{}.{}", owner.written, callable.name),
                    visibility: Visibility::Everywhere,
                    holder: None,
                });
            }
        }
        found
    }

    /// What the type parameters in `callable`, of `owner`, stand for where it
    /// extends one of the types `extended`, `None` where it does not.
    pub(super) fn extends_one_of(&self, callable: &Callable, owner: &Owner, extended: &[Owner]) -> Option<TypeArguments> {
        let of_owner = owner.class_arguments();
        let receiver = with_arguments(callable.receiver.as_deref()?, of_owner);
        extended.iter().find_map(|type_| {
            let mut arguments = Vec::new();
            let fits = self.fits(&type_.written, &receiver, &callable.parameters, &mut arguments, 0);
            fits.then(|| arguments.into_iter().chain(of_owner.iter().cloned()).collect())
        })
    }

    /// The functions `name` that a file calls on nothing, `imports` being the
    /// name of what it imports: those it names itself come first.
    pub fn functions(&self, imports: &str, name: &str) -> Vec<&'a Callable> {
        let is_imported = |function: &&Declaration| imports_function(imports, &function.package, name);
        let imported = self.kotlin.imported_functions(name).iter().filter(is_imported);
        imported.chain(self.kotlin.functions(name)).map(|function| &function.callable).collect()
    }

    /// The type of `step`, a call on nothing, in a file with `imports`:
    /// `listOf(order)`.
    pub fn function_type(&self, imports: &str, step: &MemberStep) -> Option<(String, MemberView)> {
        seen_outside(self.function(imports, step)?.told(step, self)?)
    }

    pub fn function_depends_on_arguments(&self, imports: &str, step: &MemberStep) -> bool {
        self.function(imports, step).is_some_and(|found| found.depends_on_arguments(step))
    }

    /// The functions `step` may be, among those that are called on nothing.
    /// One that extends any type takes that value first: `a to b` is `to(a, b)`,
    /// whatever `a` is.
    pub(super) fn function(&self, imports: &str, step: &MemberStep) -> Option<Found> {
        let functions = self.functions(imports, &step.name).into_iter().filter(|function| is_called(function, step));
        let mut callees: Vec<Callee> = functions.map(|function| callee(function, &Vec::new())).collect();
        if callees.is_empty() {
            let of_any = self.kotlin.extensions("").iter().map(|extension| &extension.callable);
            callees.extend(of_any.filter(|callable| callable.name == step.name && callable.is_function).filter_map(|callable| {
                let mut callee = callee(callable, &Vec::new());
                callee.type_.arguments.insert(0, callable.receiver.clone()?);
                callee.names.insert(0, String::new());
                (step.arguments == Some(callee.type_.arguments.len())).then_some(callee)
            }));
        }
        (!callees.is_empty()).then_some(Found::Functions(callees))
    }

    /// Those `extending` one of `owners`, asked for by its name, with what their
    /// type parameters stand for as far as `owners` tell, and whether every type
    /// has them. The nearest type's come first.
    pub(super) fn extensions(
        &self,
        owners: &[Owner],
        extending: impl Fn(&str) -> &'a [Declaration],
        is_wanted: impl Fn(&Declaration) -> bool,
    ) -> Vec<(&'a Declaration, TypeArguments, bool)> {
        let mut found = Vec::new();
        let of_any = owners.first().map(|first| (first, "")).into_iter();
        for (owner, receiver) in owners.iter().map(|owner| (owner, owner.name.as_str())).chain(of_any) {
            for extension in extending(receiver).iter().filter(|extension| is_wanted(extension)) {
                let callable = &extension.callable;
                let mut arguments = Vec::new();
                let receiver = callable.receiver.as_deref().unwrap_or_default();
                if self.fits(&owner.written, receiver, &callable.parameters, &mut arguments, 0) {
                    let is_common = match callable.parameters.iter().find(|(name, _)| name == receiver.trim_end_matches('?')) {
                        Some((_, bound)) => bound == ANY,
                        None => owner.name == KOTLIN_ANY,
                    };
                    found.push((extension, arguments, is_common));
                }
            }
        }
        found
    }

    /// Whether a value of the type `written` can be one of `pattern`, which
    /// names some of `parameters`. `found` gets what these stand for.
    fn fits(&self, written: &str, pattern: &str, parameters: &TypeArguments, found: &mut TypeArguments, depth: usize) -> bool {
        const MAX_DEPTH: usize = 8;
        let (written, pattern) = (without_wildcard(written), without_wildcard(pattern));
        if pattern == UNKNOWN || depth > MAX_DEPTH {
            return pattern == UNKNOWN;
        }
        let (type_, not_null) = (pattern.trim_end_matches('?'), written.trim_end_matches('?'));
        let is_nullable = pattern.ends_with('?');
        if let Some((name, bound)) = parameters.iter().find(|(name, _)| name == type_) {
            if written == UNKNOWN {
                return true;
            }
            let value = if is_nullable { not_null } else { written };
            if let Some((_, known)) = found.iter().find(|(known, _)| known == name) {
                return known == value;
            }
            found.push((name.clone(), value.to_string()));
            return self.is_within(not_null, bound, parameters, found, depth);
        }
        if written == UNKNOWN || (written.ends_with('?') && !is_nullable) {
            return false;
        }
        let Some((name, patterns)) = name_and_arguments(type_) else {
            return type_ == not_null || self.owners(not_null).iter().any(|owner| owner.name == type_);
        };
        let all_fit = |written: &str, found: &mut TypeArguments| {
            let arguments = name_and_arguments(written).map(|(_, arguments)| arguments).unwrap_or_default();
            let mut argument = arguments.into_iter();
            patterns.iter().all(|pattern| self.fits(argument.next().unwrap_or(UNKNOWN), pattern, parameters, found, depth + 1))
        };
        if name_and_arguments(not_null).map_or(not_null, |(name, _)| name) == name {
            return all_fit(not_null, found);
        }
        self.owners(not_null).iter().find(|owner| owner.name == name).is_some_and(|owner| all_fit(&owner.written, found))
    }

    /// Whether `written` can stand for a type parameter with this `bound`, which
    /// may tell more of them: `T` in `C : Iterable<T>`. Of a type that is not
    /// known here, as the project's are not, that is assumed.
    fn is_within(&self, written: &str, bound: &str, parameters: &TypeArguments, found: &mut TypeArguments, depth: usize) -> bool {
        let name = name_and_arguments(bound).map_or(bound, |(name, _)| name).trim_end_matches('?');
        let owners = self.owners(written);
        if bound == ANY || owners.is_empty() || !name.contains('.') {
            return true;
        }
        let Some(owner) = owners.iter().find(|owner| owner.name == name) else { return false };
        // `LocalDate` is a `Comparable` of a type it extends: that is no
        // reason to turn it down.
        let mut told = found.clone();
        if self.fits(&owner.written, bound, parameters, &mut told, depth + 1) {
            *found = told;
        }
        true
    }
}
