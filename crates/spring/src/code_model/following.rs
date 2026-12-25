//! Follows a chain of calls and fields, step by step, to the type it leads to.

use fg_extension::{MemberStep, MemberView, ReceiverType};
use tree_sitter::Node;

use super::{Model, only, supertypes, type_arguments_at, type_members, unqualified};
use crate::identifier_type::{Declared, child_by_kind, declared_java, declared_kotlin};
use crate::imported_functions::{type_imported_for, type_of_imported_functions};
use crate::imports::imported_paths;
use crate::library_types::{CONSTRUCTOR, is_what_is_returned, name_and_arguments};
use crate::receiver_chain::{Link, is_after_new};
use crate::type_names::{starts_with_a_capital, type_path};
use crate::type_parameters::bound_around;
use crate::types_around::TypeAround;
use crate::{JAVA, KOTLIN};

impl<'a> Model<'a> {
    /// The type and the members to follow that `links`, read at `byte`, stand
    /// for (`receiver_type`).
    pub fn follow(&self, links: &[Link], byte: usize, values_left: usize) -> Option<ReceiverType> {
        self.chains_left.set(self.chains_left.get().checked_sub(1)?);
        let then = |mut found: ReceiverType, links: &[Link]| {
            let steps: Vec<MemberStep> = links.iter().flat_map(|link| self.steps(link, values_left)).collect();
            found.follow_with(&steps);
            Some(found)
        };
        let returning = links.iter().enumerate().rev().find_map(|(at, link)| {
            let is_returned = self.language_id == KOTLIN && is_what_is_returned(link.name, at > 0);
            Some((at, self.function_given(link).filter(|_| is_returned)?))
        });
        if let Some((at, function)) = returning {
            return then(self.returned_by(function, values_left)?, &links[at + 1..]);
        }
        let is_this = |link: &Link| link.arguments.is_none() && matches!(link.name, "this" | "super");
        if let Some(at) = links.iter().rposition(is_this) {
            let outer: Vec<&str> = links[..at].iter().map(|link| link.name).filter(|name| starts_with_a_capital(name)).collect();
            let (type_name, view) = match links[at].name {
                "this" if !outer.is_empty() => (outer.join("."), MemberView::Inside),
                "this" => return then(self.this(byte, values_left)?, &links[at + 1..]),
                _ => {
                    let supertypes = supertypes(self.language_id, self.tree, self.source, &self.type_around(byte)?);
                    return then(supertypes.into_iter().next()?, &links[at + 1..]);
                }
            };
            return then(self.receiver(type_name, view), &links[at + 1..]);
        }
        let first = &links[0];
        if let Some(built) = self.function_given(first).filter(|_| self.type_arguments_after(first).is_empty())
            && self.language_id == KOTLIN
            && let Some(built) = self.built(first.name, built, false, values_left)
        {
            return then(built, &links[1..]);
        }
        if self.language_id == KOTLIN && self.source[..first.start].ends_with("this@") {
            return then(self.this_named(first.name, byte, values_left), &links[1..]);
        }
        if first.name.is_empty() {
            return then(self.group_type(first.start, values_left)?, &links[1..]);
        }

        if first.arguments.is_none() {
            let (declared, of_type) = match self.language_id {
                JAVA => (declared_java(self.tree, self.source, byte, first.name), None),
                _ => declared_kotlin(self.tree, self.source, byte, first.name).unzip(),
            };
            // What `this` is in a lambda comes before a type's own property.
            let mut nearer = of_type.flatten().map(|type_node| self.nearer_than(type_node, byte, values_left)).unwrap_or_default();
            if !nearer.is_empty() {
                let own: Vec<MemberStep> = links.iter().flat_map(|link| self.steps(link, values_left)).collect();
                nearer.iter_mut().for_each(|nearer| nearer.follow_with(&own));
            }
            let then = |found: ReceiverType, links: &[Link]| ReceiverType::first_of(nearer.into_iter().chain(then(found, links)).collect());
            match declared {
                Some(Declared::Type(written)) => {
                    let around = self.type_around(byte).unwrap_or_default();
                    let place = self.tree.root_node().descendant_for_byte_range(byte, byte);
                    let written = place.and_then(|place| bound_around(place, self.source, &written)).unwrap_or(written);
                    let declared = self.type_named(&around, &written);
                    return then(self.receiver(declared, MemberView::Outside), &links[1..]);
                }
                Some(Declared::Value(value, steps)) => {
                    let mut found = self.value_type(value, values_left)?;
                    let steps: Vec<MemberStep> = steps.into_iter().map(|step| self.with_given(step)).collect();
                    found.follow_with(&steps);
                    return then(found, &links[1..]);
                }
                Some(Declared::OfFunction(name, steps)) => {
                    let mut steps: Vec<MemberStep> = steps.into_iter().map(|step| self.with_given(step)).collect();
                    if let Some(first) = steps.first_mut().filter(|first| first.kind.is_of_function_given()) {
                        let called = Link { name: &self.source[name.byte_range()], start: name.start_byte(), arguments: Some(0), given: Vec::new() };
                        first.type_arguments = self.written_type_arguments(&called);
                    }
                    let created = self.of_creation(name, &steps);
                    let of_function = self.of_function(name, steps, values_left);
                    return then(ReceiverType::first_of(created.into_iter().chain(of_function).collect())?, &links[1..]);
                }
                Some(Declared::Collected(collector, taken)) => {
                    return then(self.taken_by_collector(collector, taken, values_left)?, &links[1..]);
                }
                Some(Declared::Unknown) => return None,
                None => {}
            }
        }
        let is_type = |link: &Link| starts_with_a_capital(link.name);
        // `com.example.` before a type.
        let package = links.iter().position(is_type).filter(|types| links[..*types].iter().all(|link| link.arguments.is_none()));
        let (package, links) = links.split_at(package.unwrap_or(0));
        let in_package = |name: &str| package.iter().map(|link| link.name).chain([name]).collect::<Vec<_>>().join(".");
        // What is created: `Foo()` of `new Outer.Foo().bar()`.
        let created = match self.language_id {
            JAVA => links.iter().position(|link| link.arguments.is_some()).filter(|_| is_after_new(self.source, first.start)),
            _ => links.iter().position(|link| !is_type(link) || link.arguments.is_some()).filter(|at| is_type(&links[*at])),
        };
        if let Some(at) = created {
            let path: Vec<&str> = links[..=at].iter().map(|link| link.name).collect();
            let mut created = in_package(&path.join("."));
            if let Some(arguments) = type_arguments_at(self.source, links[at].start + links[at].name.len()) {
                created = self.type_named(&self.type_around(byte).unwrap_or_default(), &(created + arguments));
            }
            let mut created = self.receiver(created, MemberView::Outside);
            created.steps.extend(self.creation(&links[at], &created));
            return then(created, &links[at + 1..]);
        }
        if is_type(&links[0]) && links[0].arguments.is_none() {
            return then(self.receiver(in_package(links[0].name), self.by_name()), &links[1..]);
        }
        let steps = links.iter().flat_map(|link| self.steps(link, values_left)).collect();
        Some(unqualified(self.owner_of(&links[0], byte, values_left)?, steps))
    }

    /// What `steps` lead to from what the function named `name`, called on
    /// nothing, is a member of. `None` when `name` is no function's: a type as
    /// written, `Reply<Line>`. One with what it is called on, `Dialog.Button`,
    /// is a member of that.
    pub(super) fn of_function(&self, name: Node<'a>, steps: Vec<MemberStep>, values_left: usize) -> Option<ReceiverType> {
        if name.kind() == "navigation_expression" {
            let mut found = self.value_type(name.named_child(0)?, values_left)?;
            found.follow_with(&steps);
            return Some(found);
        }
        if name.kind() != "identifier" {
            return None;
        }
        let called = Link { name: &self.source[name.byte_range()], start: name.start_byte(), arguments: Some(0), given: Vec::new() };
        Some(unqualified(self.owner_of(&called, name.start_byte(), values_left.checked_sub(1)?)?, steps))
    }

    /// What `steps`, the first to what a function is given, lead to from the
    /// constructor of the type `name`. `None` for the name of no type.
    pub(super) fn of_creation(&self, name: Node, steps: &[MemberStep]) -> Option<ReceiverType> {
        // `super(..)` calls the one that is a class of those in the header.
        let is_in_header = name.parent().filter(|parent| parent.kind() == "delegation_specifier");
        if let Some(header) = is_in_header.and_then(|specifier| specifier.parent()) {
            let mut cursor = header.walk();
            let all = header.named_children(&mut cursor).filter_map(|specifier| child_by_kind(specifier, "user_type"));
            let is_interface = |name: &Node| {
                let declaration = self.types.find(self.tree, self.source, &type_path(&self.source[name.byte_range()]));
                declaration.is_some_and(|declaration| child_by_kind(declaration, "interface").is_some())
            };
            let all = all.filter(|name| !is_interface(name));
            return ReceiverType::first_of(all.filter_map(|name| self.of_creation_of(name, steps)).collect());
        }
        self.of_creation_of(name, steps)
    }

    fn of_creation_of(&self, name: Node, steps: &[MemberStep]) -> Option<ReceiverType> {
        let written = &self.source[name.byte_range()];
        let (first, others) = steps.split_first().filter(|(first, _)| first.kind.is_of_function_given())?;
        if !type_path(written).starts_with(char::is_uppercase) {
            return None;
        }
        let written = match self.language_id {
            // `new Box<>(..)` leaves them to the values it is given.
            JAVA => written.strip_suffix('>').and_then(|open| open.trim_end().strip_suffix('<')).unwrap_or(written).to_string(),
            _ => written.to_string() + type_arguments_at(self.source, name.end_byte()).unwrap_or_default(),
        };
        let around = self.type_around(name.start_byte()).unwrap_or_default();
        let mut created = self.receiver(self.type_named(&around, &written), MemberView::Outside);
        let arguments = name_and_arguments(&created.type_name).map(|(_, arguments)| arguments).unwrap_or_default();
        let type_arguments = arguments.into_iter().map(str::to_string).collect();
        created.follow_with(&[MemberStep { name: CONSTRUCTOR.to_string(), type_arguments, ..first.clone() }]);
        created.follow_with(others);
        Some(created)
    }

    /// What the member `link`, written alone at `byte`, is a member of: what
    /// `this` is there, `order` in `order.apply { }`, else what it is around
    /// that, and last the type around. A function that nothing here declares is
    /// one the file imports, by its own name or with others.
    pub fn owner_of(&self, link: &Link, byte: usize, values_left: usize) -> Option<ReceiverType> {
        let is_declared_around = || self.types_around(byte).iter().any(|type_name| {
            let members = type_members(self.language_id, self.tree, self.source, type_name, MemberView::Inside);
            members.iter().any(|member| member.name == link.name)
        });
        let imports = imported_paths(self.tree.root_node(), self.source, self.language_id);
        if let Some(type_name) = type_imported_for(link.name, &imports)
            && !is_declared_around()
        {
            return Some(self.receiver(type_name.to_string(), MemberView::Static));
        }
        let named = |around: &TypeAround| self.types.name_of(around.type_node, self.source);
        let mut owners = self.around(byte, values_left, |around| {
            named(around).map(|name| self.receiver(name, MemberView::Inside)).into_iter().collect()
        });
        let is_in_a_type = self.type_around(byte).is_some();
        let functions = type_of_imported_functions(&imports, self.language_id);
        if let Some(functions) = functions.filter(|_| link.arguments.is_some() || (!is_in_a_type && self.language_id == KOTLIN)) {
            // With the last of the types, whose members come first.
            match owners.last_mut().filter(|last| is_in_a_type && last.in_this_file && last.library_names.is_empty()) {
                Some(last) => last.library_names.push(functions),
                None => owners.push(only(functions)),
            }
        }
        ReceiverType::first_of(owners)
    }
}
