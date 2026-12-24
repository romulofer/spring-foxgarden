//! The names a new Java variable, parameter or field may get, told by the type
//! written before it: `orderService` and `service` for an `OrderService`.

use tree_sitter::Tree;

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
    names_for(type_text)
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
    let letters: Vec<(usize, char)> = type_name.char_indices().collect();
    let is_upper = |at: usize| letters.get(at).is_some_and(|(_, letter)| letter.is_uppercase());
    // The `P` of `URLParser` starts a word, as the one of `HtmlParser` does.
    let is_start = |at: usize| is_upper(at) && (at == 0 || !is_upper(at - 1) || letters.get(at + 1).is_some_and(|(_, next)| next.is_lowercase()));
    let starts: Vec<usize> = (0..letters.len()).filter(|at| is_start(*at)).map(|at| letters[at].0).collect();
    let ends = starts.iter().skip(1).copied().chain([type_name.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(start, end)| format!("{}{}", type_name[*start..end].to_lowercase(), &type_name[end..]))
        .collect()
}

fn plural_of(name: &str) -> String {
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
