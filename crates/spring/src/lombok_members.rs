//! The members Lombok adds to a Java type when it is compiled: accessors,
//! `with` methods, static factories, builders and loggers. No source declares them, so
//! they are worked out here from the annotations, as Lombok 1.18 does.
//!
//! An annotation counts only when the file's imports make it Lombok's: `@Value`
//! is also one of Spring's. A `lombok.config` file is not read.

use std::ops::Range;

use tree_sitter::{Node, Tree};

use crate::JAVA;
use crate::fields::{FieldInfo, body_members, declared_type, has_modifier, type_body_java};
use crate::imports::imported_paths;
use crate::library_types::name_and_arguments;
use crate::methods::{MethodSignature, formal_parameter};
use crate::type_names::{JAVA_TYPES, declared_name, type_path};

/// A method no source declares.
pub(crate) struct Generated {
    pub method: MethodSignature,
    /// `static` and `private`, when it is.
    modifiers: Vec<&'static str>,
}

impl Generated {
    fn new(access: Access, is_static: bool, return_type: String, name: String, params: Vec<(String, String)>) -> Self {
        let modifiers = [(access == Access::Private, "private"), (is_static, "static")];
        Self {
            method: MethodSignature { name, return_type, params },
            modifiers: modifiers.into_iter().filter(|(is, _)| *is).map(|(_, modifier)| modifier).collect(),
        }
    }

    pub fn has_modifier(&self, keyword: &str) -> bool {
        self.modifiers.contains(&keyword)
    }
}

/// Who sees a member. Between `private` and the rest is all completion tells
/// apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Private,
    Wider,
}

/// What `@Value` and `@FieldDefaults` make of the fields of a class that do not
/// say it themselves.
#[derive(Default)]
pub(crate) struct FieldDefaults {
    is_private: bool,
    is_final: bool,
}

/// A field, or a parameter of what `@Builder` calls.
struct Field {
    name: String,
    java_type: String,
    is_static: bool,
    is_final: bool,
    is_initialized: bool,
}

/// How `@Accessors` changes the names of getters and setters.
#[derive(Clone, Default)]
struct Accessors {
    is_fluent: Option<bool>,
    is_chained: Option<bool>,
    prefixes: Option<Vec<String>>,
}

/// What one `@Builder` generates.
struct Builder<'a> {
    annotation: Node<'a>,
    /// The type, constructor or method it is on, whose fields or parameters it
    /// sets.
    declaration: Node<'a>,
    /// The builder's own name, without the type it is declared in.
    class_name: String,
    /// The type arguments it is written with.
    type_arguments: String,
    /// The type `build()` returns.
    built: String,
    is_static: bool,
}

/// A Java source that uses Lombok.
struct Lombok<'a> {
    source: &'a str,
    imports: Vec<String>,
}

/// The methods Lombok adds to `type_name`, which has the `declared` ones: none
/// takes the place of one of these. A builder may be a type Lombok adds itself.
pub(crate) fn generated_methods(tree: &Tree, source: &str, type_name: &str, declared: &[MethodSignature]) -> Vec<Generated> {
    let Some(lombok) = Lombok::of(tree, source) else {
        return Vec::new();
    };
    let mut methods = Vec::new();
    if let Some(type_node) = JAVA_TYPES.find(tree, source, type_name) {
        methods.extend(lombok.accessors(type_node, declared));
        let others = lombok.factories(type_node).into_iter().chain(lombok.ways_to_builders(type_node));
        methods.extend(others.filter(|other| !is_declared(declared, &[&other.method.name], Some(other.method.params.len()))));
    }
    if let Some((_, builder)) = lombok.builder_named(tree, type_name) {
        let own = lombok.methods_of_builder(&builder).into_iter();
        methods.extend(own.filter(|own| !is_declared(declared, &[&own.method.name], None)));
    }
    methods
}

/// The whole name of the builder `type_name` that Lombok adds to a type of this
/// source, `Order.OrderBuilder`.
pub(crate) fn generated_type(tree: &Tree, source: &str, type_name: &str) -> Option<String> {
    let (owner, builder) = Lombok::of(tree, source)?.builder_named(tree, type_name)?;
    Some(format!("{}.{}", JAVA_TYPES.name_of(owner, source)?, builder.class_name))
}

/// The names of the builders Lombok adds to the body of `type_node`.
pub(crate) fn generated_types(tree: &Tree, source: &str, type_node: Node) -> Vec<String> {
    let builders = Lombok::of(tree, source).map(|lombok| lombok.builders(type_node));
    builders.unwrap_or_default().into_iter().map(|builder| builder.class_name).collect()
}

/// The annotations that add a logger, each with the type of its `log` field.
const LOGGERS: &[(&str, &str)] = &[
    ("Slf4j", "org.slf4j.Logger"),
    ("Log4j2", "org.apache.logging.log4j.Logger"),
    ("Log", "java.util.logging.Logger"),
    ("CommonsLog", "org.apache.commons.logging.Log"),
    ("Log4j", "org.apache.log4j.Logger"),
    ("XSlf4j", "org.slf4j.ext.XLogger"),
    ("JBossLog", "org.jboss.logging.Logger"),
    ("Flogger", "com.google.common.flogger.FluentLogger"),
];

/// The `log` field `@Slf4j` and its like add to `type_node`.
pub(crate) fn logger(tree: &Tree, source: &str, type_node: Node) -> Option<FieldInfo> {
    let lombok = Lombok::of(tree, source)?;
    let (_, logger) = LOGGERS.iter().find(|(name, _)| lombok.annotation(type_node, name).is_some())?;
    Some(FieldInfo { name: "log".to_string(), java_type: logger.to_string(), is_final: true })
}

/// Whether every member of `type_node` is static, as `@UtilityClass` makes them.
pub(crate) fn is_utility_class(tree: &Tree, source: &str, type_node: Node) -> bool {
    Lombok::of(tree, source).is_some_and(|lombok| lombok.annotation(type_node, "UtilityClass").is_some())
}

impl FieldDefaults {
    /// Those of the type `body` is the body of.
    pub fn of(body: Node, source: &str) -> Self {
        let root = std::iter::successors(Some(body), Node::parent).last();
        let found = body.parent().zip(root).and_then(|(type_node, root)| {
            let lombok = Lombok::with_root(root, source)?;
            Some(lombok.field_defaults(type_node))
        });
        found.unwrap_or_default()
    }

    pub fn is_private(&self, field: Node, source: &str) -> bool {
        let says_otherwise = || {
            ["public", "protected", "static"].iter().any(|modifier| has_modifier(field, modifier))
                || has_annotation_written(field, source, "PackagePrivate")
        };
        has_modifier(field, "private") || (self.is_private && !says_otherwise())
    }

    pub fn is_final(&self, field: Node, source: &str) -> bool {
        let says_otherwise = || has_modifier(field, "static") || has_annotation_written(field, source, "NonFinal");
        has_modifier(field, "final") || (self.is_final && !says_otherwise())
    }
}

impl<'a> Lombok<'a> {
    /// `None` when nothing in `source` can be Lombok's.
    fn of(tree: &Tree, source: &'a str) -> Option<Self> {
        Self::with_root(tree.root_node(), source)
    }

    fn with_root(root: Node, source: &'a str) -> Option<Self> {
        source.contains("lombok").then(|| Self { source, imports: imported_paths(root, source, JAVA) })
    }

    /// Lombok's annotation `name` on `declaration`.
    fn annotation<'t>(&self, declaration: Node<'t>, name: &str) -> Option<Node<'t>> {
        annotations(declaration).into_iter().find(|annotation| {
            let written = annotation.child_by_field_name("name").map(|written| &self.source[written.byte_range()]);
            written.is_some_and(|written| self.stands_for(written, name))
        })
    }

    /// Whether `written` is Lombok's `name`. A type imported by its own name is
    /// that one, whatever a whole package imported brings.
    fn stands_for(&self, written: &str, name: &str) -> bool {
        // Most are not, and this is asked of every field's annotations.
        if written.rsplit('.').next() != name.rsplit('.').next() {
            return false;
        }
        if written.starts_with("lombok.") {
            return type_path(written) == name;
        }
        let first = written.split('.').next().unwrap_or(written);
        let by_name = self.imports.iter().find(|import| import.rsplit('.').next() == Some(first));
        if let Some(import) = by_name {
            let whole = format!("{import}{}", &written[first.len()..]);
            return whole.starts_with("lombok.") && type_path(&whole) == name;
        }
        let packages = self.imports.iter().filter_map(|import| import.strip_suffix(".*"));
        let mut lomboks = packages.filter(|package| *package == "lombok" || package.starts_with("lombok."));
        lomboks.any(|package| type_path(&format!("{package}.{written}")) == name)
    }

    /// The value `annotation` gives `key`. One written alone is `value`'s.
    fn value<'t>(&self, annotation: Node<'t>, key: &str) -> Option<Node<'t>> {
        let arguments = annotation.child_by_field_name("arguments")?;
        let mut cursor = arguments.walk();
        arguments.named_children(&mut cursor).filter(|argument| !argument.is_extra()).find_map(|argument| {
            if argument.kind() != "element_value_pair" {
                return (key == "value").then_some(argument);
            }
            let is_it = &self.source[argument.child_by_field_name("key")?.byte_range()] == key;
            argument.child_by_field_name("value").filter(|_| is_it)
        })
    }

    fn text(&self, annotation: Node, key: &str) -> Option<&'a str> {
        let value = self.value(annotation, key)?;
        Some(self.source[value.byte_range()].trim_matches('"'))
    }

    fn flag(&self, annotation: Node, key: &str) -> Option<bool> {
        self.text(annotation, key).map(|text| text == "true")
    }

    /// The `AccessLevel` `annotation` gives `key`, `None` for `NONE`.
    fn access(&self, annotation: Node, key: &str) -> Option<Access> {
        match self.text(annotation, key).and_then(|level| level.rsplit('.').next()) {
            Some("NONE") => None,
            Some("PRIVATE") => Some(Access::Private),
            _ => Some(Access::Wider),
        }
    }

    fn field_defaults(&self, type_node: Node) -> FieldDefaults {
        if let Some(defaults) = self.annotation(type_node, "FieldDefaults") {
            return FieldDefaults {
                is_private: self.access(defaults, "level") == Some(Access::Private),
                is_final: self.flag(defaults, "makeFinal") == Some(true),
            };
        }
        let is_value = self.annotation(type_node, "Value").is_some();
        FieldDefaults { is_private: is_value, is_final: is_value }
    }

    /// The fields of `type_node`, each with what declares it. A record's
    /// components are its.
    fn fields<'t>(&self, type_node: Node<'t>) -> Vec<(Node<'t>, Field)> {
        if type_node.kind() == "record_declaration" {
            return type_node.child_by_field_name("parameters").map(|list| self.parameters(list)).unwrap_or_default();
        }
        let Some(body) = type_body_java(type_node) else {
            return Vec::new();
        };
        let defaults = self.field_defaults(type_node);
        let mut fields = Vec::new();
        for declaration in body_members(body).into_iter().filter(|member| member.kind() == "field_declaration") {
            let Some(type_node) = declaration.child_by_field_name("type") else {
                continue;
            };
            let mut cursor = declaration.walk();
            for declarator in declaration.children_by_field_name("declarator", &mut cursor) {
                let Some(name) = declarator.child_by_field_name("name") else {
                    continue;
                };
                let field = Field {
                    name: self.source[name.byte_range()].to_string(),
                    java_type: declared_type(type_node, declarator, self.source),
                    is_static: has_modifier(declaration, "static"),
                    is_final: defaults.is_final(declaration, self.source),
                    is_initialized: declarator.child_by_field_name("value").is_some(),
                };
                fields.push((declaration, field));
            }
        }
        fields
    }

    fn parameters<'t>(&self, list: Node<'t>) -> Vec<(Node<'t>, Field)> {
        let mut cursor = list.walk();
        let parameters = list.named_children(&mut cursor).filter_map(|parameter| {
            let (java_type, name) = formal_parameter(parameter, self.source)?;
            let field = Field { name, java_type, is_static: false, is_final: true, is_initialized: false };
            Some((parameter, field))
        });
        parameters.collect()
    }

    /// Who sees what the annotation `name` generates for a field: as the one on
    /// the field says, else the one on its type, else everyone when the type has
    /// one of `including`. `None` when nothing is generated.
    fn access_of(&self, type_node: Node, (declaration, field): &(Node, Field), name: &str, including: &[&str]) -> Option<Access> {
        if let Some(own) = self.annotation(*declaration, name) {
            return self.access(own, "value");
        }
        if field.is_static || field.name.starts_with('$') {
            return None;
        }
        if let Some(of_type) = self.annotation(type_node, name) {
            return self.access(of_type, "value");
        }
        including.iter().any(|name| self.annotation(type_node, name).is_some()).then_some(Access::Wider)
    }

    /// `@Accessors` as `type_node` and the types around it say, the nearest
    /// first.
    fn style_of_type(&self, type_node: Node) -> Accessors {
        if !self.source.contains("Accessors") {
            return Accessors::default();
        }
        std::iter::successors(Some(type_node), Node::parent).fold(Accessors::default(), |style, node| self.style_or(node, style, false))
    }

    /// `style` with what `declaration`'s own `@Accessors` says, which comes
    /// first when it `is_nearer`.
    fn style_or(&self, declaration: Node, style: Accessors, is_nearer: bool) -> Accessors {
        let Some(annotation) = self.annotation(declaration, "Accessors") else {
            return style;
        };
        let prefixes = || {
            let value = self.value(annotation, "prefix")?;
            let written = |node: Node| self.source[node.byte_range()].trim_matches('"').to_string();
            let mut cursor = value.walk();
            Some(match value.kind() {
                "element_value_array_initializer" => value.named_children(&mut cursor).map(written).collect(),
                _ => vec![written(value)],
            })
        };
        let own = Accessors {
            is_fluent: self.flag(annotation, "fluent"),
            is_chained: self.flag(annotation, "chain"),
            prefixes: prefixes(),
        };
        let (first, then) = if is_nearer { (own, style) } else { (style, own) };
        Accessors {
            is_fluent: first.is_fluent.or(then.is_fluent),
            is_chained: first.is_chained.or(then.is_chained),
            prefixes: first.prefixes.or(then.prefixes),
        }
    }

    /// The getters, setters and `with` methods of `type_node`'s fields.
    fn accessors(&self, type_node: Node, declared: &[MethodSignature]) -> Vec<Generated> {
        let has_accessors = matches!(type_node.kind(), "class_declaration" | "enum_declaration");
        let whole_type = self.written_type(type_node);
        let around = self.style_of_type(type_node);
        let mut methods = Vec::new();
        for declared_field in self.fields(type_node) {
            let (declaration, field) = &declared_field;
            let style = self.style_or(*declaration, around.clone(), true);
            let Some(names) = Names::of(field, &style) else {
                continue;
            };
            let given = || vec![(field.java_type.clone(), field.name.clone())];
            let getter = self.access_of(type_node, &declared_field, "Getter", &["Data", "Value"]);
            if let Some(access) = getter.filter(|_| has_accessors)
                && !names.is_declared(declared, &["get", "is"], 0)
            {
                let prefix = if names.is_flag { "is" } else { "get" };
                methods.push(Generated::new(access, field.is_static, field.java_type.clone(), names.after(prefix), Vec::new()));
            }
            let setter = self.access_of(type_node, &declared_field, "Setter", &["Data"]);
            if let Some(access) = setter.filter(|_| has_accessors && !field.is_final)
                && !names.is_declared(declared, &["set"], 1)
            {
                let is_chained = style.is_chained.or(style.is_fluent) == Some(true) && !field.is_static;
                let returned = if is_chained { whole_type.clone() } else { "void".to_string() };
                methods.push(Generated::new(access, field.is_static, returned, names.after("set"), given()));
            }
            let with = self.access_of(type_node, &declared_field, "With", &[]);
            let is_set_for_good = field.is_final && field.is_initialized;
            // `@Accessors(fluent = true)` leaves these as they are.
            let names = Names { is_fluent: false, ..names };
            if let Some(access) = with.filter(|_| !field.is_static && !is_set_for_good)
                && !names.is_declared(declared, &["with"], 1)
            {
                methods.push(Generated::new(access, false, whole_type.clone(), names.after("with"), given()));
            }
        }
        methods
    }

    /// The static methods that stand for constructors: `of` for
    /// `@Data(staticConstructor = "of")`.
    fn factories(&self, type_node: Node) -> Vec<Generated> {
        const CONSTRUCTORS: [&str; 3] = ["AllArgsConstructor", "RequiredArgsConstructor", "NoArgsConstructor"];
        let fields = self.fields(type_node);
        let given = |constructor: &str| -> Vec<(String, String)> {
            let is_given = |(declaration, field): &&(Node, Field)| {
                let is_needed = field.is_final || self.is_non_null(*declaration);
                !field.is_static
                    && !field.name.starts_with('$')
                    && match constructor {
                        "AllArgsConstructor" | "Value" => !(field.is_final && field.is_initialized),
                        "RequiredArgsConstructor" | "Data" => is_needed && !field.is_initialized,
                        _ => false,
                    }
            };
            fields.iter().filter(is_given).map(|(_, field)| (field.java_type.clone(), field.name.clone())).collect()
        };
        let constructors: Vec<(&str, Node)> =
            CONSTRUCTORS.into_iter().filter_map(|name| Some((name, self.annotation(type_node, name)?))).collect();
        let of_type = ["Data", "Value"]
            .into_iter()
            .filter(|_| constructors.is_empty())
            .find_map(|name| Some((name, self.annotation(type_node, name)?)));
        constructors
            .iter()
            .copied()
            .chain(of_type)
            .filter_map(|(constructor, annotation)| {
                let name = self.text(annotation, "staticName").or_else(|| self.text(annotation, "staticConstructor"))?;
                let access = self.access(annotation, "access")?;
                let name = Some(name).filter(|name| !name.is_empty())?.to_string();
                Some(Generated::new(access, true, self.written_type(type_node), name, given(constructor)))
            })
            .collect()
    }

    /// `@NonNull` of Lombok or of another library, which Lombok heeds too.
    fn is_non_null(&self, declaration: Node) -> bool {
        ["NonNull", "Nonnull", "NotNull"].iter().any(|name| has_annotation_written(declaration, self.source, name))
    }

    /// `builder()` and `toBuilder()`.
    fn ways_to_builders(&self, type_node: Node) -> Vec<Generated> {
        let mut methods = Vec::new();
        for builder in self.builders(type_node) {
            let Some(access) = self.access(builder.annotation, "access") else {
                continue;
            };
            let returned = format!("{}{}", builder.class_name, builder.type_arguments);
            let name = self.text(builder.annotation, "builderMethodName").unwrap_or("builder");
            if !name.is_empty() {
                methods.push(Generated::new(access, builder.is_static, returned.clone(), name.to_string(), Vec::new()));
            }
            let builds_this = Some(type_path(&builder.built)) == declared_name(type_node, self.source);
            if builds_this && self.flag(builder.annotation, "toBuilder") == Some(true) {
                methods.push(Generated::new(access, false, returned, "toBuilder".to_string(), Vec::new()));
            }
        }
        methods
    }

    /// The builders of `type_node`: its own, and those of its constructors and
    /// methods.
    fn builders<'t>(&self, type_node: Node<'t>) -> Vec<Builder<'t>> {
        let mut builders = Vec::new();
        if let Some(annotation) = self.annotation(type_node, "Builder").or_else(|| self.annotation(type_node, "SuperBuilder")) {
            builders.extend(self.builder(annotation, type_node, type_node));
        }
        let members = type_body_java(type_node).map(body_members).unwrap_or_default();
        for member in members.into_iter().filter(|member| matches!(member.kind(), "constructor_declaration" | "method_declaration")) {
            if let Some(annotation) = self.annotation(member, "Builder") {
                builders.extend(self.builder(annotation, member, type_node));
            }
        }
        builders
    }

    fn builder<'t>(&self, annotation: Node<'t>, declaration: Node<'t>, type_node: Node) -> Option<Builder<'t>> {
        let method = Some(declaration).filter(|declaration| declaration.kind() == "method_declaration");
        let built = match method {
            Some(method) => self.source[method.child_by_field_name("type")?.byte_range()].to_string(),
            None => self.written_type(type_node),
        };
        let named = self.text(annotation, "builderClassName").filter(|name| !name.is_empty());
        let is_open = type_path(&self.source[annotation.child_by_field_name("name")?.byte_range()]) == "SuperBuilder";
        Some(Builder {
            annotation,
            declaration,
            class_name: named.map_or_else(|| capitalized(&type_path(&built)) + "Builder", str::to_string),
            type_arguments: if is_open { "<?, ?>".to_string() } else { self.type_arguments(method.unwrap_or(type_node)) },
            built,
            is_static: method.is_none_or(|method| has_modifier(method, "static")),
        })
    }

    /// What `builder` sets, each with what declares it.
    fn fields_of_builder<'t>(&self, builder: &Builder<'t>) -> Vec<(Node<'t>, Field)> {
        if matches!(builder.declaration.kind(), "constructor_declaration" | "method_declaration") {
            let parameters = builder.declaration.child_by_field_name("parameters");
            return parameters.map(|list| self.parameters(list)).unwrap_or_default();
        }
        let is_set = |(declaration, field): &(Node, Field)| {
            let is_set_for_good = field.is_final && field.is_initialized;
            !field.is_static
                && !field.name.starts_with('$')
                && (!is_set_for_good || self.annotation(*declaration, "Builder.Default").is_some())
        };
        self.fields(builder.declaration).into_iter().filter(is_set).collect()
    }

    /// The builder `type_name` (`Order.OrderBuilder`) and the type it is in.
    fn builder_named<'t>(&self, tree: &'t Tree, type_name: &str) -> Option<(Node<'t>, Builder<'t>)> {
        let (owner, class_name) = type_name.rsplit_once('.')?;
        let owner = JAVA_TYPES.find(tree, self.source, owner)?;
        let builder = self.builders(owner).into_iter().find(|builder| builder.class_name == class_name)?;
        Some((owner, builder))
    }

    /// A method per field, and `build()`.
    fn methods_of_builder(&self, builder: &Builder) -> Vec<Generated> {
        let returned = format!("{}{}", builder.class_name, builder.type_arguments);
        let prefix = self.text(builder.annotation, "setterPrefix").unwrap_or_default();
        let named = |name: &str| if prefix.is_empty() { name.to_string() } else { format!("{prefix}{}", capitalized(name)) };
        let method = |name: String, params: Vec<(String, String)>| Generated::new(Access::Wider, false, returned.clone(), name, params);
        let mut methods = Vec::new();
        let around = self.style_of_type(builder.declaration);
        for (declaration, field) in &self.fields_of_builder(builder) {
            let prefixes = self.style_or(*declaration, around.clone(), true).prefixes;
            let name = without_prefix(&field.name, prefixes.as_deref()).unwrap_or_else(|| field.name.clone());
            let Some(singular) = self.annotation(*declaration, "Singular") else {
                methods.push(method(named(&name), vec![(field.java_type.clone(), name)]));
                continue;
            };
            let one = self.text(singular, "value").map(str::to_string).or_else(|| singular_of(&name));
            methods.extend(one.map(|one| method(named(&one), one_of_collection(&field.java_type, &one))));
            methods.push(method(named(&name), vec![(all_of_collection(&field.java_type), name.clone())]));
            methods.push(method(format!("clear{}", capitalized(&name)), Vec::new()));
        }
        let build = self.text(builder.annotation, "buildMethodName").unwrap_or("build").to_string();
        methods.push(Generated::new(Access::Wider, false, builder.built.clone(), build, Vec::new()));
        methods
    }

    /// `type_node`'s name with its own type parameters: `Box<T>`.
    fn written_type(&self, type_node: Node) -> String {
        declared_name(type_node, self.source).unwrap_or_default() + &self.type_arguments(type_node)
    }

    fn type_arguments(&self, generic: Node) -> String {
        let mut cursor = generic.walk();
        let Some(list) = generic.children(&mut cursor).find(|child| child.kind() == "type_parameters") else {
            return String::new();
        };
        let mut cursor = list.walk();
        let names: Vec<&str> = list
            .named_children(&mut cursor)
            .filter_map(|parameter| {
                let mut cursor = parameter.walk();
                let name = parameter.named_children(&mut cursor).find(|part| matches!(part.kind(), "type_identifier" | "identifier"))?;
                Some(&self.source[name.byte_range()])
            })
            .collect();
        format!("<{}>", names.join(", "))
    }
}

/// What a field's accessors are named after.
struct Names {
    name: String,
    /// `open` for a `boolean isOpen`.
    without_is: Option<String>,
    is_flag: bool,
    is_fluent: bool,
}

impl Names {
    /// `None` when the field has none of the prefixes `@Accessors` names.
    fn of(field: &Field, style: &Accessors) -> Option<Self> {
        let name = without_prefix(&field.name, style.prefixes.as_deref())?;
        let is_flag = field.java_type == "boolean";
        let without_is = name.strip_prefix("is").filter(|rest| is_flag && rest.starts_with(|c: char| !c.is_lowercase()));
        Some(Self {
            without_is: without_is.map(str::to_string),
            is_flag,
            is_fluent: style.is_fluent == Some(true),
            name,
        })
    }

    fn after(&self, prefix: &str) -> String {
        if self.is_fluent {
            return self.name.clone();
        }
        prefix.to_string() + &capitalized(self.without_is.as_ref().unwrap_or(&self.name))
    }

    /// Whether the type declares an accessor itself, under any name Lombok
    /// could have given it.
    fn is_declared(&self, declared: &[MethodSignature], prefixes: &[&str], arguments: usize) -> bool {
        let bases = || std::iter::once(&self.name).chain(&self.without_is);
        let names: Vec<String> = if self.is_fluent {
            bases().cloned().collect()
        } else {
            let prefixes = prefixes.iter().filter(|prefix| **prefix != "is" || self.is_flag);
            prefixes.flat_map(|prefix| bases().map(move |base| prefix.to_string() + base)).collect()
        };
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        is_declared(declared, &names, Some(arguments))
    }
}

/// Whether one of `declared` has one of `names`, in any case as Lombok compares
/// them, and takes that many `arguments`.
fn is_declared(declared: &[MethodSignature], names: &[&str], arguments: Option<usize>) -> bool {
    declared.iter().any(|method| {
        let takes = |count: usize| match method.params.last() {
            Some((last, _)) if last.ends_with("...") => count + 1 >= method.params.len(),
            _ => count == method.params.len(),
        };
        names.iter().any(|name| name.eq_ignore_ascii_case(&method.name)) && arguments.is_none_or(takes)
    })
}

fn annotations(declaration: Node) -> Vec<Node> {
    let mut cursor = declaration.walk();
    let Some(modifiers) = declaration.children(&mut cursor).find(|child| child.kind() == "modifiers") else {
        return Vec::new();
    };
    let mut cursor = modifiers.walk();
    modifiers.named_children(&mut cursor).filter(|child| matches!(child.kind(), "annotation" | "marker_annotation")).collect()
}

/// Whether `declaration` has an annotation of that name, whoever's it is.
fn has_annotation_written(declaration: Node, source: &str, name: &str) -> bool {
    let written = |annotation: Node| -> Option<Range<usize>> { Some(annotation.child_by_field_name("name")?.byte_range()) };
    annotations(declaration).into_iter().filter_map(written).any(|range| type_path(&source[range]) == name)
}

/// `name` without the first of `prefixes` it has. One that ends in a letter
/// needs a capital after it: `m` is none of `mother`'s.
fn without_prefix(name: &str, prefixes: Option<&[String]>) -> Option<String> {
    let Some(prefixes) = prefixes.filter(|prefixes| !prefixes.is_empty()) else {
        return Some(name.to_string());
    };
    prefixes.iter().find_map(|prefix| {
        let rest = name.strip_prefix(prefix.as_str()).filter(|rest| !rest.is_empty())?;
        if prefix.is_empty() {
            return Some(rest.to_string());
        }
        let goes_on = prefix.ends_with(char::is_alphabetic) && rest.starts_with(char::is_lowercase);
        (!goes_on).then(|| with_first(rest, |first| first.to_lowercase().collect()))
    })
}

fn capitalized(name: &str) -> String {
    with_first(name, |first| first.to_uppercase().collect())
}

fn with_first(name: &str, change: fn(char) -> String) -> String {
    let mut rest = name.chars();
    rest.next().map(|first| change(first) + rest.as_str()).unwrap_or_default()
}

/// What a `@Singular` field of `java_type` takes for `one` of its values: a map
/// a key and a value.
fn one_of_collection(java_type: &str, one: &str) -> Vec<(String, String)> {
    let arguments = name_and_arguments(java_type).map(|(_, arguments)| arguments).unwrap_or_default();
    let part = |at: usize, name: &str| (arguments.get(at).unwrap_or(&"Object").to_string(), name.to_string());
    if is_map(java_type) { vec![part(0, "key"), part(1, "value")] } else { vec![part(0, one)] }
}

/// What it takes for several.
fn all_of_collection(java_type: &str) -> String {
    let holder = if is_map(java_type) { "Map" } else { "Collection" };
    let Some((_, arguments)) = name_and_arguments(java_type) else {
        return holder.to_string();
    };
    let arguments: Vec<String> = arguments.iter().map(|argument| format!("? extends {argument}")).collect();
    format!("{holder}<{}>", arguments.join(", "))
}

fn is_map(java_type: &str) -> bool {
    type_path(java_type).ends_with("Map")
}

/// The name `@Singular` gives one of `plural`, by Lombok's rules for English.
/// `None` where it asks for the name to be written.
fn singular_of(plural: &str) -> Option<String> {
    /// The end of a word, lowercase, and what replaces it. The first that fits
    /// counts; `None` when that end tells nothing.
    const ENDS: &[(&str, Option<&str>)] = &[
        ("quizzes", Some("quiz")),
        ("matrices", Some("matrix")),
        ("indices", Some("index")),
        ("vertices", Some("vertex")),
        ("statuses", Some("status")),
        ("aliases", Some("alias")),
        ("octopodes", Some("octopus")),
        ("species", None),
        ("series", None),
        ("movies", Some("movie")),
        ("zombies", Some("zombie")),
        ("buses", Some("bus")),
        ("shoes", Some("shoe")),
        ("bases", Some("base")),
        ("moves", Some("move")),
        ("saves", Some("save")),
        ("hives", Some("hive")),
        ("children", Some("child")),
        ("minutiae", Some("minutia")),
        ("analyses", Some("analysis")),
        ("diagnoses", Some("diagnosis")),
        ("prognoses", Some("prognosis")),
        ("synopses", Some("synopsis")),
        ("theses", Some("thesis")),
        ("quies", Some("quy")),
        ("tives", Some("tive")),
        ("ies", Some("y")),
        ("oes", Some("o")),
        ("sses", Some("ss")),
        ("ches", Some("ch")),
        ("shes", Some("sh")),
        ("axes", Some("axe")),
        ("xes", Some("x")),
        ("lves", Some("lf")),
        ("rves", Some("rf")),
        ("ves", None),
        ("ss", None),
        ("us", None),
        ("is", None),
        ("s", Some("")),
    ];
    /// Ends of other words too, so these must be whole ones.
    const WORDS: &[(&str, Option<&str>)] = &[
        ("axes", None),
        ("crises", Some("crisis")),
        ("leaves", Some("leaf")),
        ("lice", Some("louse")),
        ("men", Some("man")),
        ("mice", Some("mouse")),
        ("news", None),
        ("testes", Some("testis")),
        ("women", Some("woman")),
    ];
    let lowercase = plural.to_ascii_lowercase();
    let last_word = plural.rfind(|c: char| c.is_ascii_uppercase()).unwrap_or(0);
    let of_words = WORDS.iter().find(|(word, _)| *word == &lowercase[last_word..]);
    let (end, singular) = of_words.or_else(|| ENDS.iter().find(|(end, _)| lowercase.ends_with(end)))?;
    let start = plural.len() - end.len();
    let singular = (*singular)?;
    let starts_a_word = plural[start..].starts_with(|c: char| c.is_ascii_uppercase());
    let ending = if starts_a_word { capitalized(singular) } else { singular.to_string() };
    Some(format!("{}{ending}", &plural[..start])).filter(|one| !one.is_empty())
}

#[cfg(test)]
#[path = "lombok_members_test.rs"]
mod lombok_members_test;
