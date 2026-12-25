//! Which type a name stands for where it is written.

use fg_extension::{MemberStep, MemberView, ReceiverType};

use super::{MAX_ARGUMENTS, Model, is_by_name, rename_steps};
use crate::imports::{import_aliases, imported_paths, package_of};
use crate::kotlin_names::known_everywhere;
use crate::kotlin_view::with_arguments;
use crate::library_types::{UNKNOWN, call, is_holder, name_and_arguments, names_in_library, without_wildcard};
use crate::lombok_members::generated_type;
use crate::type_names::type_path;
use crate::type_parameters::type_parameters;
use crate::type_signature::TypeArguments;
use crate::{JAVA, KOTLIN, library_types};

impl<'a> Model<'a> {
    /// `written` in the body of `type_name`, given `arguments`. A parameter that
    /// nothing is given for is its bound.
    pub(super) fn standing_for(&self, type_name: &str, arguments: &TypeArguments, written: &str) -> String {
        if arguments.iter().any(|(name, _)| name == written.trim_end_matches('?')) {
            return with_arguments(written, arguments);
        }
        let declaration = self.types.find(self.tree, self.source, type_name);
        let parameters = declaration.map(|declaration| type_parameters(declaration, self.source)).unwrap_or_default();
        let bound = parameters.into_iter().find(|(name, _)| name == written.trim_end_matches('?')).and_then(|(_, bound)| bound);
        bound.unwrap_or_else(|| with_arguments(written, arguments))
    }

    /// The type arguments `written` (`<Order, List<Long>>`), by names that any
    /// other file of the project understands. Empty when none is known, or they
    /// are too long: a type may be given to itself again and again.
    fn arguments_in_full(&self, written: &str, imports: &[String]) -> String {
        let Some((_, arguments)) = name_and_arguments(written).filter(|_| written.len() <= MAX_ARGUMENTS) else {
            return String::new();
        };
        let arguments: Vec<String> = arguments.into_iter().map(|argument| self.in_full(argument, imports)).collect();
        if arguments.iter().all(|argument| argument == UNKNOWN) {
            return String::new();
        }
        format!("<{}>", arguments.join(", "))
    }

    pub(super) fn in_full(&self, written: &str, imports: &[String]) -> String {
        let written = without_wildcard(written).trim_end_matches('?');
        if written.is_empty() || written == "*" || written.contains("->") {
            return UNKNOWN.to_string();
        }
        let Some((name, arguments)) = name_and_arguments(written) else {
            return self.name_in_full(written, imports);
        };
        if self.language_id == JAVA && name == "Array" {
            return self.in_full(arguments[0], imports) + "[]";
        }
        self.name_in_full(name, imports) + &self.arguments_in_full(written, imports)
    }

    fn name_in_full(&self, name: &str, imports: &[String]) -> String {
        if type_path(name) != name {
            return name.to_string();
        }
        if let Some(path) = self.declared(name) {
            let package = package_of(self.tree.root_node(), self.source).unwrap_or_default();
            return if package.is_empty() { path } else { format!("{package}.{path}") };
        }
        let first = name.split('.').next();
        if imports.iter().any(|path| path.rsplit(['.', ' ']).next() == first) {
            return names_in_library(name, imports, self.language_id).swap_remove(0);
        }
        // Not told by the file: a type of its package, or one of `java.util.*`.
        let is_kotlin = self.language_id == KOTLIN;
        let of_jdk = library_types::package_of(name).filter(|_| !is_kotlin && is_holder(name, imports));
        known_everywhere(name, is_kotlin)
            .or_else(|| Some(format!("{}.{name}", of_jdk?)))
            .unwrap_or_else(|| name.to_string())
    }

    /// The type `written` in the body of `type_name` stands for. One written
    /// with arguments keeps them, `List<Shop.Order>`, an array being one too:
    /// `Array<Order>`. A package before it stays.
    pub fn type_named(&self, type_name: &str, written: &str) -> String {
        let written = without_wildcard(written);
        if written == UNKNOWN {
            return written.to_string();
        }
        if let Some(element) = written.strip_suffix("[]") {
            return format!("Array<{}>", self.type_named(type_name, element));
        }
        if let Some((name, arguments)) = name_and_arguments(written) {
            let nearest = self.nearest_type(type_name, name);
            let arguments: Vec<String> = arguments.iter().map(|written| self.type_named(type_name, written)).collect();
            return format!("{nearest}<{}>", arguments.join(", "));
        }
        self.nearest_type(type_name, written.replace(['(', ')'], "").trim_end_matches('?'))
    }

    /// `written` in the body of `type_name`: a type declared there or in one
    /// around it, else just what it says.
    fn nearest_type(&self, type_name: &str, written: &str) -> String {
        let types = type_path(written);
        // One with its package is none of those.
        let mut outer = (types == written).then_some(type_name);
        while let Some(path) = outer {
            let nested = format!("{path}.{types}");
            if self.declared(&nested).is_some() {
                return nested;
            }
            outer = path.rsplit_once('.').map(|(outer, _)| outer);
        }
        written.to_string()
    }

    /// The whole name of `type_name` when this source has it, be it a builder
    /// that Lombok adds.
    pub(super) fn declared(&self, type_name: &str) -> Option<String> {
        if let Some(node) = self.types.find(self.tree, self.source, type_name) {
            return self.types.name_of(node, self.source);
        }
        (self.language_id == JAVA).then(|| generated_type(self.tree, self.source, type_name))?
    }

    /// The type `written`, as `type_named` names it. The answer has its type
    /// arguments in `type_name`, by their names in full: `Box<com.example.Order>`.
    pub fn receiver(&self, written: String, view: MemberView) -> ReceiverType {
        self.receiver_among(written, view, false)
    }

    /// `receiver`, where `written` may be known to be one of the library's
    /// types that hold others.
    pub(super) fn receiver_among(&self, written: String, view: MemberView, is_known_holder: bool) -> ReceiverType {
        let imports = || imported_paths(self.tree.root_node(), self.source, self.language_id);
        let (name, arguments) = written.split_at(written.find('<').unwrap_or(written.len()));
        let path = type_path(name);
        let declared = self.declared(&path);
        if declared.is_none() && name_and_arguments(&written).is_some() && (is_known_holder || is_holder(name, &imports())) {
            // Its arguments are names of this file.
            let library_names = self.library_names(name, arguments, &imports());
            return ReceiverType {
                type_name: written,
                source_name: path,
                view,
                in_this_file: true,
                library_names,
                steps: Vec::new(),
                is_the_receivers: false,
                otherwise: None,
                excluded: Vec::new(),
            };
        }
        let in_this_file = declared.is_some();
        let mut library_names = if in_this_file { Vec::new() } else { self.library_names(name, arguments, &imports()) };
        let mut type_name = declared.unwrap_or_else(|| if path == name { self.imported(&path) } else { path });
        let mut steps = Vec::new();
        // A constant can be imported by its own name as well as a type.
        if is_by_name(view)
            && !in_this_file
            && let Some((first, rest)) = type_name.split_once('.')
        {
            steps.extend(rest.split('.').map(|name| MemberStep { arguments: None, ..call(name) }));
            for name in &mut library_names {
                name.truncate(name.len() - name.strip_suffix(rest).map_or(0, |_| rest.len() + 1));
            }
            type_name = first.to_string();
        }
        let source_name = type_name.split('.').next().unwrap_or_default().to_string();
        if !arguments.is_empty() {
            type_name += &self.arguments_in_full(arguments, &imports());
        }
        ReceiverType {
            source_name,
            type_name,
            view,
            in_this_file,
            library_names,
            steps,
            is_the_receivers: false,
            otherwise: None,
            excluded: Vec::new(),
        }
    }

    /// What the library may know the type `name<arguments>` by.
    pub(super) fn library_names(&self, name: &str, arguments: &str, imports: &[String]) -> Vec<String> {
        let names = names_in_library(name, imports, self.language_id).into_iter();
        names.map(|name| name + arguments).collect()
    }

    /// `type_name` with the types its first one is imported through:
    /// `Foo.Builder` for `Builder` after `import com.example.Foo.Builder`.
    pub(super) fn imported(&self, type_name: &str) -> String {
        let (first, rest) = type_name.split_at(type_name.find('.').unwrap_or(type_name.len()));
        let paths = imported_paths(self.tree.root_node(), self.source, self.language_id);
        let import = paths.iter().map(|path| path.split_once(" as ").unwrap_or((path, path))).find(|(_, called)| {
            called.trim().rsplit('.').next() == Some(first)
        });
        import.map_or_else(|| type_name.to_string(), |(path, _)| type_path(path.trim()) + rest)
    }

    /// `found` with the members to follow by the names they are declared with,
    /// where the file imports them under others.
    pub fn by_own_names(&self, mut found: ReceiverType) -> ReceiverType {
        let aliases = import_aliases(self.tree.root_node(), self.source, self.language_id);
        if !aliases.is_empty() {
            rename_steps(&mut found, &aliases);
        }
        found
    }
}
