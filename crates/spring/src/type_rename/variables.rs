//! The variables named after a type, and which of them may be renamed with it.
//! One whose name other code goes by, or something outside of the project (JSON,
//! a table, a request's parameter), keeps it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use fg_extension::{KeptVariable, ProjectSource, RenamedVariables, SaveEdit, Walk, walk_tree};
use tree_sitter::Node;

use super::names::{is_of_several_words, plain_names, renamed};
use super::references::is_argument_name;
use super::scopes::{Kind, Meaning, Scopes, Variable};
use super::source::{Source, annotation_name, annotations, around, called_name, declared_name, enclosing_type, whole_words};
use super::{is_name, replaced, with_paths};
use crate::beans::STEREOTYPES;
use crate::{JAVA, KOTLIN};

/// By the indices of the files.
type EditsByFile = BTreeMap<usize, Vec<SaveEdit>>;

/// A file with the places where it names the type.
pub(super) struct Referring<'s, 'a> {
    pub source: &'s Source<'a>,
    pub types: Vec<Range<usize>>,
}

/// The annotations that go by the type of what they are on, not by its name.
const BY_TYPE: &[&str] = &[
    "Autowired", "Inject", "Qualifier", "Lazy", "Mock", "MockBean", "MockitoBean", "Spy", "SpyBean", "MockitoSpyBean", "InjectMocks", "Captor",
    "NotNull", "NonNull", "Nullable", "Valid", "Validated", "RequestBody", "AuthenticationPrincipal", "SuppressWarnings", "Deprecated",
    "PersistenceContext", "PersistenceUnit", "MockK", "MockkBean", "SpykBean", "RelaxedMockK", "InjectMockKs", "Suppress",
];
/// Those of what a container gives a value.
const GIVEN: &[&str] = &[
    "Autowired", "Inject", "Mock", "MockBean", "MockitoBean", "Spy", "SpyBean", "MockitoSpyBean", "InjectMocks", "Captor", "MockK", "MockkBean",
    "SpykBean", "RelaxedMockK", "InjectMockKs",
];
/// Those of a type whose fields have names that count.
const SHAPING: &[&str] = &[
    "Entity", "Embeddable", "MappedSuperclass", "Document", "Table", "RedisHash", "Node", "Data", "Getter", "Setter", "Value", "Builder",
    "SuperBuilder", "With", "Accessors", "ConfigurationProperties", "Serializable", "JsonClass", "JsonAutoDetect", "XmlRootElement", "XmlType",
    "XmlAccessorType",
];
/// The calls that name a field of another class in a string.
const REFLECTING: &[&str] = &["setField", "getField", "getDeclaredField", "invokeGetterMethod", "invokeSetterMethod"];

/// What the project's files say of the variables' names, by name.
#[derive(Default)]
struct Outside<'a> {
    /// The names of the arguments given to Kotlin's functions, each with what is
    /// called; `None` where that is not known.
    arguments: HashSet<(Option<&'a str>, &'a str)>,
    /// What a string names as a field.
    reflected: HashSet<&'a str>,
    /// The files that use a variable of the name which they do not declare.
    used: HashMap<&'a str, HashSet<usize>>,
    /// The methods called in Java.
    called: HashSet<&'a str>,
}

/// A variable that may be named after the type.
struct Named {
    index: usize,
    /// Whether it is said to be of the type, or only called so.
    is_sure: bool,
    new_name: String,
}

/// The variables that may be renamed, by their names, and those that may not.
pub(super) fn named_after(files: &[ProjectSource], referring: &[Referring], old: &str, new: &str) -> (Vec<RenamedVariables>, Vec<KeptVariable>) {
    let scopes: Vec<Scopes> = referring.iter().map(|file| Scopes::new(file.source)).collect();
    let used = |scopes: &Scopes| -> Vec<Use> {
        let uses = scopes.uses(|name| renamed(name, old, new).is_some());
        uses.into_iter().map(|node| Use { name: node.byte_range(), meaning: scopes.meaning(node) }).collect()
    };
    let uses: Vec<Vec<Use>> = scopes.iter().map(used).collect();
    let mut outside = Outside::default();
    for (scopes, uses) in scopes.iter().zip(&uses) {
        outside.read(scopes.source, uses);
    }
    let mut found: BTreeMap<(String, String), (usize, EditsByFile)> = BTreeMap::new();
    let mut kept: Vec<KeptVariable> = Vec::new();
    for ((file, scopes), uses) in referring.iter().zip(&scopes).zip(&uses) {
        // Another type of the name.
        if file.types.is_empty() && file.source.uses_type_named(old) {
            continue;
        }
        for Named { index, is_sure, new_name } in named_in(file, scopes, old, new) {
            let variable = &scopes.variables[index];
            let name = scopes.name_of(variable);
            let is_unclear = variable.kind == Kind::Field
                && uses.iter().any(|used| used.meaning == Meaning::MaybeField && file.source.text[used.name.clone()] == *name);
            let is_free = is_name(&new_name) && !is_unclear && !is_taken(&new_name, variable, scopes) && may_be_renamed(variable, name, file.source, &outside);
            if !is_free {
                kept.extend(is_sure.then(|| KeptVariable { path: files[file.source.index].path.clone(), name: name.to_string() }));
                continue;
            }
            let own = uses.iter().filter(|used| used.meaning == Meaning::Variable(index)).map(|used| used.name.clone());
            let places = std::iter::once(variable.name.clone()).chain(own).chain(in_doc_comment(variable, name, file.source));
            let edits: Vec<SaveEdit> = places.map(|place| replaced(place, &new_name)).collect();
            let (count, changed) = found.entry((name.to_string(), new_name)).or_default();
            *count += 1;
            changed.entry(file.source.index).or_default().extend(edits);
        }
    }
    let variables = found.into_iter().map(|((old_name, new_name), (count, edits))| RenamedVariables { old_name, new_name, count, edits: with_paths(files, edits) });
    kept.sort_by(|a, b| (&a.path, &a.name).cmp(&(&b.path, &b.name)));
    kept.dedup();
    (variables.collect(), kept)
}

/// The names in `source` that mean the variable `name` of a file it imports it
/// from.
pub(super) fn imported_uses(source: &Source, name: &str) -> Vec<Range<usize>> {
    let scopes = Scopes::new(source);
    let uses = scopes.uses(|used| used == name).into_iter();
    uses.filter(|node| !source.is_member(*node) && scopes.meaning(*node) == Meaning::Unknown).map(|node| node.byte_range()).collect()
}

/// Where a variable is read or written.
struct Use {
    name: Range<usize>,
    meaning: Meaning,
}

fn named_in(file: &Referring, scopes: &Scopes, old: &str, new: &str) -> Vec<Named> {
    let named = scopes.variables.iter().enumerate().filter_map(|(index, variable)| {
        let name = scopes.name_of(variable);
        let new_name = renamed(name, old, new)?;
        let is_sure = is_of_type(variable, file)?;
        // Where the type is not known only the name tells: a `sortOrder` is none.
        let is_plain = || !file.types.is_empty() && plain_names(old).iter().any(|plain| plain == name);
        (is_sure || is_of_several_words(old) || is_plain()).then_some(Named { index, is_sure, new_name })
    });
    named.collect()
}

/// Whether the variable is said to be of the renamed type, or of one made with
/// it, a `List<Order>`. `None` where it is of another.
fn is_of_type(variable: &Variable, file: &Referring) -> Option<bool> {
    let is_named_in = |place: Range<usize>| file.types.iter().any(|named| place.start <= named.start && named.end <= place.end);
    if let Some(written) = variable.written {
        return is_named_in(written.byte_range()).then_some(true);
    }
    let Some(value) = variable.value else { return Some(false) };
    let text = file.source.text_of(value);
    let made = text.find('(').unwrap_or(text.len());
    if is_named_in(value.start_byte()..value.start_byte() + made) {
        return Some(true);
    }
    let made = text[..made].trim();
    let is_other = made.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit() || c == '"') || made.starts_with("new ");
    (!is_other).then_some(false)
}

/// Whether the new name means something else already where the variable is seen.
fn is_taken(new_name: &str, variable: &Variable, scopes: &Scopes) -> bool {
    let is_declared = scopes.variables.iter().any(|other| variable.scope.contains(&other.name.start) && scopes.name_of(other) == new_name);
    let is_alone = |node: &Node| !scopes.source.is_member(*node) || scopes.source.before(*node).ends_with("this.");
    is_declared || scopes.uses(|name| name == new_name).iter().any(|node| variable.scope.contains(&node.start_byte()) && is_alone(node))
}

fn may_be_renamed(variable: &Variable, name: &str, source: &Source, outside: &Outside) -> bool {
    match variable.kind {
        Kind::Local => true,
        Kind::Exposed => false,
        Kind::Parameter => may_rename_parameter(variable, name, source, outside),
        Kind::Field => may_rename_field(variable, name, source, outside),
    }
}

fn may_rename_parameter(variable: &Variable, name: &str, source: &Source, outside: &Outside) -> bool {
    let Some(owner) = variable.owner else { return true };
    let own = annotations(variable.declaration);
    let says_its_name = |text: &str| {
        let arguments: String = text.split_once('(').map_or("", |(_, arguments)| arguments).split_whitespace().collect();
        ["\"", "name=\"", "value=\""].iter().any(|start| arguments.starts_with(start)) || arguments.contains(",name=\"") || arguments.contains(",value=\"")
    };
    if !own.iter().map(|annotation| source.text_of(*annotation)).all(|text| BY_TYPE.contains(&annotation_name(text)) || says_its_name(text)) {
        return false;
    }
    let goes_by_name = |annotation: Node| {
        let text = source.text_of(annotation);
        let called = annotation_name(text);
        let is_request = (called.ends_with("Mapping") && called != "Mapping") || called.ends_with("Exchange");
        matches!(called, "Builder" | "JsonCreator" | "ConstructorBinding") || (is_request && own.is_empty()) || whole_words(text, name).next().is_some()
    };
    if annotations(owner).into_iter().any(goes_by_name) {
        return false;
    }
    let is_constructor = matches!(owner.kind(), "constructor_declaration" | "secondary_constructor" | "class_declaration");
    let class = if owner.kind() == "class_declaration" { Some(owner) } else { enclosing_type(owner) };
    let called = if is_constructor { class } else { Some(owner) }.and_then(declared_name).map(|called| source.text_of(called));
    let is_exposed = is_constructor && class.is_some_and(|class| is_shape(class, name, source));
    !is_exposed && !outside.names_argument(called, name)
}

fn may_rename_field(variable: &Variable, name: &str, source: &Source, outside: &Outside) -> bool {
    let Some(owner) = variable.owner else { return false };
    let own: Vec<&str> = annotations(variable.declaration).into_iter().map(|annotation| annotation_name(source.text_of(annotation))).collect();
    let is_by_type = own.iter().all(|annotation| BY_TYPE.contains(annotation));
    let called = declared_name(owner).map(|name| source.text_of(name));
    let is_argument = source.language == KOTLIN && variable.declaration.kind() == "class_parameter" && outside.names_argument(called, name);
    if !is_by_type || is_argument || is_shape(owner, name, source) || outside.reflected.contains(name) {
        return false;
    }
    let modifiers = modifiers(variable.declaration, source);
    let has = |modifier: &str| modifiers.contains(&modifier);
    if has("private") {
        return true;
    }
    let is_given = own.iter().any(|annotation| GIVEN.contains(annotation));
    let is_near = source.language == JAVA && !has("public") && !has("protected") && owner.kind() != "interface_declaration";
    let is_overriding = ["override", "abstract", "open", "const"].iter().any(|modifier| has(modifier));
    !is_overriding && (is_given || is_near || is_component(owner, source)) && !outside.is_used(name, source.index)
}

fn is_component(class: Node, source: &Source) -> bool {
    annotations(class).into_iter().any(|annotation| STEREOTYPES.contains(&annotation_name(source.text_of(annotation))))
}

/// Whether the names of the class's fields are those of something else: a
/// table's columns, the keys of a JSON object, what Lombok writes.
fn is_shape(class: Node, name: &str, source: &Source) -> bool {
    let is_shaped = annotations(class).into_iter().any(|annotation| SHAPING.contains(&annotation_name(source.text_of(annotation))));
    if is_shaped || modifiers(class, source).contains(&"data") {
        return true;
    }
    if is_component(class, source) {
        return false;
    }
    // A property is known by its getter.
    let mut is_read = false;
    let accessors = accessors(name);
    walk_tree(class, |node, _| {
        let is_function = matches!(node.kind(), "method_declaration" | "function_declaration") && enclosing_type(node) == Some(class);
        is_read |= is_function && declared_name(node).is_some_and(|called| accessors.iter().any(|accessor| accessor == source.text_of(called)));
        if is_read { Walk::Stop } else { Walk::Descend }
    });
    is_read
}

fn accessors(name: &str) -> Vec<String> {
    let mut letters = name.chars();
    let capitalized: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
    ["get", "is", "set", "with"].iter().map(|start| format!("{start}{capitalized}")).chain([name.to_string()]).collect()
}

/// `private`, `static` and the like.
fn modifiers<'a>(declaration: Node, source: &Source<'a>) -> Vec<&'a str> {
    let children = |node: Node<'_>| (0..node.child_count()).filter_map(|at| node.child(at as u32).map(|child| child.byte_range())).collect::<Vec<_>>();
    let holder = (0..declaration.child_count()).filter_map(|at| declaration.child(at as u32)).find(|child| child.kind() == "modifiers");
    holder.map(children).unwrap_or_default().into_iter().map(|range| &source.text[range]).collect()
}

/// The `order` of each `@param order` in the comment of what has the parameter.
fn in_doc_comment(variable: &Variable, name: &str, source: &Source) -> Vec<Range<usize>> {
    let comment = variable.owner.and_then(|owner| owner.prev_named_sibling()).filter(|before| before.kind() == "block_comment");
    let Some(comment) = comment.filter(|_| variable.kind != Kind::Local) else { return Vec::new() };
    let text = source.text_of(comment);
    let is_told = |range: &Range<usize>| matches!(text[..range.start].split_whitespace().next_back(), Some("@param" | "@property"));
    let from = comment.start_byte();
    whole_words(text, name).filter(is_told).map(|range| from + range.start..from + range.end).collect()
}

impl<'a> Outside<'a> {
    fn read(&mut self, source: &Source<'a>, uses: &[Use]) {
        for used in uses.iter().filter(|used| !matches!(used.meaning, Meaning::Variable(_))) {
            self.used.entry(&source.text[used.name.clone()]).or_default().insert(source.index);
        }
        walk_tree(source.tree.root_node(), |node, _| {
            match node.kind() {
                "value_argument" => {
                    if let Some(name) = node.named_child(0).filter(|name| is_argument_name(source.text, *name)) {
                        let call = around(node).nth(1);
                        self.arguments.insert((call.and_then(|call| called_name(call, source.text)), source.text_of(name)));
                    }
                }
                "method_invocation" => self.called.extend(called_name(node, source.text)),
                "string_fragment" | "string_content" => {
                    let call = around(node).find(|node| matches!(node.kind(), "method_invocation" | "call_expression"));
                    if call.and_then(|call| called_name(call, source.text)).is_some_and(|called| REFLECTING.contains(&called)) {
                        self.reflected.insert(source.text_of(node));
                    }
                }
                _ => {}
            }
            Walk::Descend
        });
    }

    fn names_argument(&self, called: Option<&str>, name: &str) -> bool {
        self.arguments.contains(&(None, name)) || called.is_some_and(|called| self.arguments.contains(&(Some(called), name)))
    }

    /// Whether another file than the one with `index` uses a field called so.
    fn is_used(&self, name: &str, index: usize) -> bool {
        let is_read = self.used.get(name).is_some_and(|files| files.iter().any(|file| *file != index));
        is_read || accessors(name).iter().any(|accessor| accessor != name && self.called.contains(accessor.as_str()))
    }
}
