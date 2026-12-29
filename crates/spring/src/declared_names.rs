//! The names a new Java variable, parameter or field may get, told by the type
//! written before it: `orderService` and `service` for an `OrderService`.

use tree_sitter::{Node, Tree};

use crate::library_types::name_and_arguments;
use crate::name_site::{JAVA_DECLARING, JAVA_KEYWORDS, KOTLIN_DECLARING, is_code, is_kotlin_parameter, last_word};
use crate::snippets::keywords;
use crate::{JAVA, KOTLIN};

/// The types that hold several values, named after what they hold.
const HOLDS_SEVERAL: &[&str] = &[
    "ArrayDeque", "ArrayList", "Collection", "Deque", "Flux", "HashSet", "Iterable", "Iterator", "LinkedHashSet", "LinkedList",
    "List", "Page", "Queue", "Sequence", "Set", "Slice", "SortedSet", "Stream", "TreeSet", "Vector",
];

const PRIMITIVES: &[&str] = &["boolean", "byte", "char", "double", "float", "int", "long", "short", "var", "void"];

/// What follows these names nothing new.
const NOT_NEW: &[&str] = &["package", "import"];

/// The names for what the word at `byte` declares, the likeliest first. Empty
/// where nothing tells of one, `None` where the word declares nothing.
pub fn declared_names(language_id: &str, tree: &Tree, source: &str, byte: usize) -> Option<Vec<String>> {
    if !matches!(language_id, JAVA | KOTLIN) || !is_code(tree, byte) {
        return None;
    }
    let before = source[..byte].trim_end();
    let word = last_word(before);
    if language_id == KOTLIN {
        // Its type comes after it.
        let declares = KOTLIN_DECLARING.contains(&word) && !NOT_NEW.contains(&word);
        return (declares || is_kotlin_parameter(tree, before, byte)).then(Vec::new);
    }
    if JAVA_DECLARING.contains(&word) {
        return (!NOT_NEW.contains(&word)).then(Vec::new);
    }
    // A type on the line above is an annotation or was left unfinished.
    let gap = &source[before.len()..byte];
    if gap.is_empty() || gap.contains('\n') {
        return None;
    }
    let type_text = &before[type_start(before)?..];
    let ahead = before[..before.len() - type_text.len()].trim_end();
    let is_type_of_its_own = JAVA_DECLARING.contains(&last_word(ahead)) || matches!(last_word(ahead), "new" | "extends" | "implements");
    if is_type_of_its_own || ahead.ends_with('@') {
        return None;
    }
    let taken = names_taken(tree, source, byte);
    let names = names_for(type_text)?.into_iter().map(|name| if taken.contains(&name.as_str()) { next_free(&name, &taken) } else { name });
    Some(names.collect())
}

/// `order2` for `order`, or the first after it that is not `taken`.
fn next_free(name: &str, taken: &[&str]) -> String {
    (2..).map(|number| format!("{name}{number}")).find(|name| !taken.contains(&name.as_str())).unwrap_or_default()
}

/// The names that a variable declared at `byte` of the Java `source` cannot have:
/// a method's parameters and variables, but those of blocks that are over, or a
/// type's fields for another field.
fn names_taken<'a>(tree: &Tree, source: &'a str, byte: usize) -> Vec<&'a str> {
    let mut taken = Vec::new();
    let mut around = tree.root_node().descendant_for_byte_range(byte, byte);
    while let Some(node) = around {
        let is_type = matches!(node.kind(), "class_body" | "interface_body" | "enum_body" | "enum_body_declarations");
        // `for (Order order : orders)` and `order -> { }`
        let own = match node.kind() {
            "enhanced_for_statement" => node.child_by_field_name("name"),
            "lambda_expression" => node.child_by_field_name("parameters").filter(|parameters| parameters.kind() == "identifier"),
            _ => None,
        };
        taken.extend(own.filter(|name| name.start_byte() < byte).map(|name| &source[name.byte_range()]));
        let mut cursor = node.walk();
        for child in node.children(&mut cursor).filter(|child| is_type || child.start_byte() < byte) {
            taken.extend(names_in(child, source, byte, is_type));
        }
        if is_type || node.kind() == "method_declaration" {
            break;
        }
        around = node.parent();
    }
    taken
}

/// The names `node` declares for what is next to it, but for the one at `byte`.
fn names_in<'a>(node: Node, source: &'a str, byte: usize, is_type: bool) -> Vec<&'a str> {
    let lists: &[&str] = if is_type {
        &["field_declaration"]
    } else {
        &["local_variable_declaration", "formal_parameters", "formal_parameter", "spread_parameter", "variable_declarator", "resource_specification", "resource", "catch_formal_parameter", "inferred_parameters"]
    };
    let mut names = Vec::new();
    if let Some(name) = node.child_by_field_name("name").filter(|_| lists.contains(&node.kind()) || node.kind() == "variable_declarator") {
        names.extend((name.start_byte() != byte).then(|| &source[name.byte_range()]));
    }
    if lists.contains(&node.kind()) {
        let mut cursor = node.walk();
        let children: Vec<Node> = node.named_children(&mut cursor).collect();
        names.extend(children.into_iter().flat_map(|child| names_in(child, source, byte, is_type)));
        if node.kind() == "inferred_parameters" {
            let mut cursor = node.walk();
            names.extend(node.named_children(&mut cursor).map(|name| &source[name.byte_range()]));
        }
    }
    names
}

/// Where the type `before` ends with starts, `None` when it ends with none.
fn type_start(before: &str) -> Option<usize> {
    let mut rest = before.strip_suffix("...").unwrap_or(before).trim_end();
    while let Some(array) = rest.strip_suffix(']') {
        rest = array.trim_end().strip_suffix('[')?.trim_end();
    }
    if rest.ends_with('>') {
        rest = &rest[..opening_bracket(rest)?];
    }
    let is_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
    let start = rest.trim_end_matches(is_name).len();
    (start < rest.len()).then_some(start)
}

/// Where the `<` of the type arguments `text` ends with is. What a comparison
/// may hold besides them ends the search.
fn opening_bracket(text: &str) -> Option<usize> {
    let mut depth = 0;
    for (at, letter) in text.char_indices().rev() {
        match letter {
            '>' => depth += 1,
            '<' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ if letter.is_alphanumeric() || letter.is_whitespace() || "_$.,?&@[]".contains(letter) => {}
            _ => return None,
        }
    }
    None
}

/// The names for a value of the type `type_text`, the likeliest first. `None` when
/// that is no type's name.
pub(crate) fn names_for(type_text: &str) -> Option<Vec<String>> {
    let element = type_text.trim_end_matches(['.', '[', ']', ' ']);
    let is_array = element.len() < type_text.len();
    let (path, arguments) = name_and_arguments(element).unwrap_or((element, Vec::new()));
    let name = path.rsplit('.').next().unwrap_or(path);
    if PRIMITIVES.contains(&name) {
        return Some(Vec::new());
    }
    // `foo in` is on its way to `foo instanceof`.
    if !name.starts_with(char::is_uppercase) || JAVA_KEYWORDS.contains(&name) {
        return None;
    }
    let own = names_of(name);
    let of_argument = match arguments.as_slice() {
        [argument] => names_of(simple_name(argument)),
        _ => Vec::new(),
    };
    let mut names: Vec<String> = if is_array {
        own.iter().map(|name| plural_of(name)).collect()
    } else if HOLDS_SEVERAL.contains(&name) {
        of_argument.iter().map(|name| plural_of(name)).chain(own).collect()
    } else {
        own.into_iter().chain(of_argument).collect()
    };
    let reserved = keywords(JAVA);
    names.retain(|name| !reserved.contains(name));
    if name == "Class" && !is_array {
        names.insert(0, "clazz".to_string());
    }
    Some(names)
}

/// How Kotlin writes a parameter of the type `type_name`: `order: Order`.
pub(crate) fn kotlin_parameters_of(type_name: &str) -> Vec<String> {
    let reserved = keywords(KOTLIN);
    let names = names_of(type_name).into_iter().filter(|name| !reserved.contains(name));
    names.map(|name| format!("{name}: {type_name}")).collect()
}

/// The name of the type argument `written`, without its package, its own
/// arguments and its bound.
fn simple_name(written: &str) -> &str {
    let written = written.trim();
    let bound = written.strip_prefix('?').map(str::trim_start).and_then(|rest| rest.strip_prefix("extends ").or_else(|| rest.strip_prefix("super ")));
    let path = bound.unwrap_or(written).trim_start();
    let path = &path[..path.find(['<', '[', ' ']).unwrap_or(path.len())];
    path.rsplit('.').next().unwrap_or(path)
}

/// `OrderItemService` gives `orderItemService`, `itemService` and `service`.
fn names_of(type_name: &str) -> Vec<String> {
    let mut start = type_name.find(char::is_uppercase).unwrap_or(0);
    words_of(type_name)
        .into_iter()
        .map(|word| {
            start += word.len();
            format!("{}{}", word.to_lowercase(), &type_name[start..])
        })
        .collect()
}

/// The words `type_name` is made of, from its first capital on: `Order`, `Item`
/// and `Service`.
pub(crate) fn words_of(type_name: &str) -> Vec<&str> {
    let letters: Vec<(usize, char)> = type_name.char_indices().collect();
    let is_upper = |at: usize| letters.get(at).is_some_and(|(_, letter)| letter.is_uppercase());
    // The `P` of `URLParser` starts a word, as the one of `HtmlParser` does.
    let is_start = |at: usize| is_upper(at) && (at == 0 || !is_upper(at - 1) || letters.get(at + 1).is_some_and(|(_, next)| next.is_lowercase()));
    let starts: Vec<usize> = (0..letters.len()).filter(|at| is_start(*at)).map(|at| letters[at].0).collect();
    let ends = starts.iter().skip(1).copied().chain([type_name.len()]);
    starts.iter().zip(ends).map(|(start, end)| &type_name[*start..end]).collect()
}

pub(crate) fn plural_of(name: &str) -> String {
    let ends_in = |ends: &[&str]| ends.iter().any(|end| name.ends_with(end));
    match name.strip_suffix('y') {
        Some(stem) if !stem.ends_with(['a', 'e', 'i', 'o', 'u']) => format!("{stem}ies"),
        _ if ends_in(&["s", "x", "z", "ch", "sh"]) => format!("{name}es"),
        _ => format!("{name}s"),
    }
}

#[cfg(test)]
#[path = "declared_names_test.rs"]
mod declared_names_test;
