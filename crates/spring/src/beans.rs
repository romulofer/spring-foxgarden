//! The beans a file declares for Spring, and what each is given: stereotypes,
//! `@Bean` methods, Spring Data's repositories; constructors, fields and setters.
//! Read from the sources alone, so what a condition or a profile leaves out is
//! listed as well, and the beans of libraries are not.

mod java;
mod kotlin;

use std::path::Path;

use fg_extension::{Component, ComponentNeed, DeclaredType, FileComponents, NamedType};
use tree_sitter::Tree;

use crate::imports::{import_aliases, imported_paths, package_of};
use crate::type_names::{starts_with_a_capital, type_path};
use crate::{JAVA, KOTLIN};

/// An annotation, as far as it matters here.
struct Annotation {
    name: String,
    /// Its text or that of `value`/`name`.
    value: Option<String>,
    text: String,
}

/// A parameter, or a field.
struct Slot {
    name: String,
    /// The type as written.
    type_: String,
    annotations: Vec<Annotation>,
    at: usize,
}

struct Field {
    slot: Slot,
    is_static: bool,
    is_final: bool,
    has_value: bool,
}

/// A constructor or a method.
struct Callable {
    name: String,
    at: usize,
    annotations: Vec<Annotation>,
    parameters: Vec<Slot>,
    /// What a method gives, as written.
    gives: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Class,
    Interface,
    Annotation,
}

/// A type the file declares, whatever its language.
struct Declaration {
    /// With the types around it: `Outer.Inner`.
    path: String,
    at: usize,
    kind: Kind,
    is_abstract: bool,
    annotations: Vec<Annotation>,
    parents: Vec<String>,
    constructors: Vec<Callable>,
    fields: Vec<Field>,
    methods: Vec<Callable>,
}

/// The annotations that make a class a bean.
pub(crate) const STEREOTYPES: [&str; 11] = [
    "Component",
    "Service",
    "Repository",
    "Controller",
    "RestController",
    "ControllerAdvice",
    "RestControllerAdvice",
    "Configuration",
    "SpringBootApplication",
    "ConfigurationProperties",
    "FeignClient",
];
/// Those whose first text is not the bean's name.
const NAMED_OTHERWISE: [&str; 5] =
    ["ControllerAdvice", "RestControllerAdvice", "SpringBootApplication", "ConfigurationProperties", "FeignClient"];
const INJECTING: [&str; 3] = ["Autowired", "Inject", "Resource"];
/// Those that say of an annotation or a class nothing about beans.
const COMMON: [&str; 8] =
    ["Override", "Deprecated", "SuppressWarnings", "Target", "Retention", "Documented", "Inherited", "FunctionalInterface"];

pub fn components(language_id: &str, path: &Path, tree: &Tree, source: &str) -> FileComponents {
    if is_test(path) {
        return FileComponents::default();
    }
    let declarations = match language_id {
        JAVA => java::declarations(tree, source),
        KOTLIN => kotlin::declarations(tree, source),
        _ => return FileComponents::default(),
    };
    let names = Names::new(language_id, tree, source, &declarations);
    let mut found = FileComponents::default();
    for declaration in &declarations {
        found.types.push(names.declared(declaration));
        found.components.extend(names.stereotyped(declaration));
        found.components.extend(declaration.methods.iter().filter_map(|method| names.made_by(method)));
    }
    found
}

/// Whether the file is of a source set of tests, whose beans the application
/// never has.
fn is_test(path: &Path) -> bool {
    let parts: Vec<_> = path.components().map(|part| part.as_os_str().to_string_lossy()).collect();
    parts.windows(2).any(|pair| pair[0] == "src" && pair[1].to_lowercase().contains("test"))
}

/// What the file's names stand for.
struct Names<'a> {
    package: &'a str,
    imports: Vec<String>,
    aliases: Vec<(String, String)>,
    declared: Vec<&'a str>,
}

impl<'a> Names<'a> {
    fn new(language_id: &str, tree: &Tree, source: &'a str, declarations: &'a [Declaration]) -> Self {
        let root = tree.root_node();
        Self {
            package: package_of(root, source).unwrap_or_default(),
            imports: imported_paths(root, source, language_id),
            aliases: import_aliases(root, source, language_id),
            declared: declarations.iter().map(|declaration| declaration.path.as_str()).collect(),
        }
    }

    fn in_package(&self, name: &str) -> String {
        if self.package.is_empty() { name.to_string() } else { format!("{}.{name}", self.package) }
    }

    /// The type `written` in the file.
    fn type_of(&self, written: &str) -> NamedType {
        let written = written.trim().trim_end_matches(['?', '!']);
        let outer = written.split('<').next().unwrap_or(written).trim();
        let arguments = arguments_of(written).iter().map(|argument| of_a_projection(argument).to_string()).collect();
        if !starts_with_a_capital(outer) {
            return NamedType { names: vec![outer.to_string()], arguments };
        }
        let path = type_path(outer);
        let (first, rest) = path.split_once('.').map_or((path.as_str(), None), |(first, rest)| (first, Some(rest)));
        let whole = |found: String| rest.map_or(found.clone(), |rest| format!("{found}.{rest}"));
        let imported = self.imports.iter().find(|import| import.rsplit('.').next() == Some(first));
        let aliased = self.aliases.iter().find(|(_, name)| name == first).map(|(path, _)| path);
        if let Some(import) = aliased.or(imported) {
            return NamedType { names: vec![whole(import.clone())], arguments };
        }
        // One declared in another type of this file goes by that one's name too.
        let inner = self.declared.iter().find(|declared| declared.rsplit('.').next() == Some(first));
        let mut names = vec![whole(self.in_package(inner.unwrap_or(&first)))];
        let wildcards = self.imports.iter().filter_map(|import| import.strip_suffix(".*"));
        names.extend(wildcards.map(|package| whole(format!("{package}.{first}"))));
        NamedType { names, arguments }
    }

    fn is_of(&self, written: &str, package: &str) -> bool {
        self.type_of(written).names.iter().any(|name| name.starts_with(package))
    }

    fn declared(&self, declaration: &Declaration) -> DeclaredType {
        let is_marker = match declaration.kind {
            Kind::Annotation => stereotype(&declaration.annotations).is_some(),
            Kind::Interface => self.repository_parent(declaration).is_some(),
            Kind::Class => false,
        };
        // An annotation can stand for one of the project's that is a stereotype.
        let above = declaration.annotations.iter().filter(|_| declaration.kind == Kind::Annotation);
        let parents = declaration.parents.iter().chain(above.map(|annotation| &annotation.name));
        DeclaredType {
            qualified_name: self.in_package(&declaration.path),
            parents: parents.map(|parent| self.type_of(parent)).collect(),
            is_marker,
        }
    }

    /// The parent of Spring Data's that makes an interface a repository.
    fn repository_parent<'d>(&self, declaration: &'d Declaration) -> Option<&'d String> {
        declaration.parents.iter().find(|parent| self.is_of(parent, "org.springframework.data."))
    }

    /// The bean that a class or an interface is.
    fn stereotyped(&self, declaration: &Declaration) -> Option<Component> {
        let has = |name: &str| declaration.annotations.iter().any(|annotation| annotation.name == name);
        let simple = declaration.path.rsplit('.').next().unwrap_or(&declaration.path);
        let mut bean = Component {
            name: bean_name(simple),
            type_: NamedType { names: vec![self.in_package(&declaration.path)], arguments: Vec::new() },
            at: declaration.at,
            is_preferred: has("Primary"),
            ..Component::default()
        };
        if let Some(annotation) = stereotype(&declaration.annotations).filter(|_| declaration.kind != Kind::Annotation) {
            if declaration.is_abstract || (declaration.kind == Kind::Interface && annotation.name != "FeignClient") {
                return None;
            }
            bean.kind = format!("@{}", annotation.name);
            if let Some(name) = annotation.value.as_ref().filter(|_| !NAMED_OTHERWISE.contains(&annotation.name.as_str())) {
                bean.name = name.clone();
            }
            if annotation.name != "ConfigurationProperties" {
                bean.needs = self.needs(declaration);
            }
            return Some(bean);
        }
        match declaration.kind {
            Kind::Interface if has("NoRepositoryBean") => None,
            Kind::Interface => {
                if let Some(mapper) = declaration.annotations.iter().find(|annotation| annotation.name == "Mapper") {
                    // MyBatis' always is one, MapStruct's only if told so.
                    let is_bean = !self.is_of("Mapper", "org.mapstruct") || mapper.text.to_lowercase().contains("spring");
                    bean.kind = "@Mapper".to_string();
                    return is_bean.then_some(bean);
                }
                let parent = self.repository_parent(declaration);
                if parent.is_none() {
                    bean.marked_by = declaration.parents.iter().map(|parent| self.type_of(parent)).collect();
                }
                bean.kind = type_path(parent.or(declaration.parents.first())?);
                Some(bean)
            }
            // One with an annotation of the project's own, which may stand for a
            // stereotype.
            Kind::Class if !declaration.is_abstract => {
                let marks = declaration.annotations.iter().filter(|annotation| !COMMON.contains(&annotation.name.as_str()));
                let marks: Vec<&Annotation> = marks.collect();
                bean.kind = format!("@{}", marks.first()?.name);
                bean.marked_by = marks.iter().map(|annotation| self.type_of(&annotation.name)).collect();
                bean.needs = self.needs(declaration);
                Some(bean)
            }
            _ => None,
        }
    }

    /// The bean that a `@Bean` method gives.
    fn made_by(&self, method: &Callable) -> Option<Component> {
        let annotation = method.annotations.iter().find(|annotation| annotation.name == "Bean")?;
        let gives = method.gives.as_ref().filter(|gives| *gives != "void")?;
        Some(Component {
            name: annotation.value.clone().unwrap_or_else(|| method.name.clone()),
            kind: "@Bean".to_string(),
            type_: self.type_of(gives),
            at: method.at,
            is_preferred: method.annotations.iter().any(|annotation| annotation.name == "Primary"),
            needs: self.needs_of(&method.parameters),
            marked_by: Vec::new(),
        })
    }

    /// What Spring hands to a class: by its constructor, then its fields and
    /// setters.
    fn needs(&self, declaration: &Declaration) -> Vec<ComponentNeed> {
        let is_injected = |annotations: &[Annotation]| {
            annotations.iter().any(|annotation| INJECTING.contains(&annotation.name.as_str()))
        };
        let constructors = &declaration.constructors;
        let constructor = constructors.iter().find(|constructor| is_injected(&constructor.annotations));
        let only = (constructors.len() == 1).then(|| &constructors[0]);
        let mut needs = match constructor.or(only) {
            Some(constructor) => self.needs_of(&constructor.parameters),
            None if constructors.is_empty() => self.needs_of(lomboks_parameters(declaration)),
            None => Vec::new(),
        };
        let fields = declaration.fields.iter().map(|field| &field.slot).filter(|slot| is_injected(&slot.annotations));
        needs.extend(self.needs_of(fields));
        for method in declaration.methods.iter().filter(|method| is_injected(&method.annotations)) {
            needs.extend(self.needs_of(&method.parameters));
        }
        needs
    }

    fn needs_of<'s>(&self, slots: impl IntoIterator<Item = &'s Slot>) -> Vec<ComponentNeed> {
        slots.into_iter().filter_map(|slot| self.need(slot)).collect()
    }

    fn need(&self, slot: &Slot) -> Option<ComponentNeed> {
        let annotation = |name: &str| slot.annotations.iter().find(|annotation| annotation.name == name);
        if annotation("Value").is_some() || is_plain_value(&slot.type_) {
            return None;
        }
        let (written, takes_all) = inside_wrapper(&slot.type_);
        let asked = annotation("Qualifier").or_else(|| annotation("Named")).or_else(|| annotation("Resource"));
        Some(ComponentNeed {
            type_: self.type_of(written),
            asked_name: asked.and_then(|annotation| annotation.value.clone()),
            label: slot.name.clone(),
            takes_all,
            at: slot.at,
        })
    }
}

fn stereotype(annotations: &[Annotation]) -> Option<&Annotation> {
    annotations.iter().find(|annotation| STEREOTYPES.contains(&annotation.name.as_str()))
}

/// The fields that the constructor Lombok writes takes.
fn lomboks_parameters(declaration: &Declaration) -> impl Iterator<Item = &Slot> {
    let has = |names: &[&str]| declaration.annotations.iter().any(|annotation| names.contains(&annotation.name.as_str()));
    let takes_all = has(&["AllArgsConstructor"]);
    let takes_required = has(&["RequiredArgsConstructor", "Data"]);
    declaration.fields.iter().filter(move |field| {
        let is_non_null = field.slot.annotations.iter().any(|annotation| annotation.name == "NonNull");
        let is_required = (field.is_final || is_non_null) && !field.has_value;
        !field.is_static && ((takes_all && !(field.is_final && field.has_value)) || (takes_required && is_required))
    }).map(|field| &field.slot)
}

/// The name Spring gives the bean of a class: `orderService`, but `URLReader`.
pub(crate) fn bean_name(class: &str) -> String {
    let mut letters = class.chars();
    match (letters.next(), letters.next()) {
        (Some(first), Some(second)) if first.is_uppercase() && second.is_uppercase() => class.to_string(),
        (Some(first), _) => first.to_lowercase().chain(class.chars().skip(1)).collect(),
        (None, _) => String::new(),
    }
}

/// What `List<Order>` or `ObjectProvider<Order>` asks for, and whether that is
/// every one there is.
fn inside_wrapper(written: &str) -> (&str, bool) {
    let written = written.trim().trim_end_matches('?');
    if let Some(element) = written.strip_suffix("[]") {
        return (element, true);
    }
    let outer = written.split('<').next().unwrap_or(written).rsplit('.').next().unwrap_or(written).trim();
    let arguments = arguments_of(written);
    match (outer, arguments.as_slice()) {
        ("List" | "Set" | "Collection" | "Iterable" | "Array" | "MutableList" | "MutableSet" | "Stream", [of]) => {
            (of_a_projection(of), true)
        }
        ("Map" | "MutableMap", [_, of]) => (of_a_projection(of), true),
        ("Optional" | "ObjectProvider" | "ObjectFactory" | "Provider" | "Lazy", [of]) => (of_a_projection(of), false),
        _ => (written, false),
    }
}

/// The type arguments of a written type.
fn arguments_of(written: &str) -> Vec<&str> {
    let Some((_, inside)) = written.split_once('<') else { return Vec::new() };
    let inside = inside.rsplit_once('>').map_or(inside, |(inside, _)| inside);
    let mut arguments = Vec::new();
    let (mut depth, mut from) = (0, 0);
    for (at, c) in inside.char_indices() {
        match c {
            '<' | '(' => depth += 1,
            '>' | ')' => depth -= 1,
            ',' if depth == 0 => {
                arguments.push(inside[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
    }
    arguments.push(inside[from..].trim());
    arguments
}

/// `Order` of `? extends Order` and `out Order`.
fn of_a_projection(argument: &str) -> &str {
    ["? extends ", "? super ", "out ", "in "]
        .iter()
        .find_map(|word| argument.strip_prefix(word))
        .unwrap_or(argument)
        .trim()
}

/// Whether it is a value, which comes from the configuration.
fn is_plain_value(written: &str) -> bool {
    let name = written.trim().trim_end_matches('?').rsplit('.').next().unwrap_or(written);
    matches!(
        name,
        "String" | "CharSequence" | "int" | "long" | "short" | "byte" | "char" | "boolean" | "float" | "double"
            | "Integer" | "Int" | "Long" | "Short" | "Byte" | "Char" | "Character" | "Boolean" | "Float" | "Double"
    )
}

#[cfg(test)]
#[path = "beans_test.rs"]
mod beans_test;
