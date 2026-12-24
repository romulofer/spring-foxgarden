//! The library's types that hold others: `List<Order>`, `Map<Long, Order>`,
//! `Optional<Order>`, a Spring Data repository. Their sources are not the
//! project's, so what leads from one to the type it holds is told here, by
//! the names of its members. Only those are known: a member that gives
//! anything else is not answered.

use fg_extension::{MemberStep, ReceiverType, StepKind};

use crate::KOTLIN;
use crate::kotlin_names::{in_java_words, in_kotlin};
use crate::type_names::type_path;

/// How a library type holds the ones it is written with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// One or more of the same type: a collection, a stream, an `Optional`.
    Values,
    Map,
    /// Two types: a map's entry, a `Pair`.
    Pair,
    Repository,
}

/// Each with whether it is only known when imported by its name: a project
/// may have a `Page` of its own.
const LIBRARY: &[(Holds, bool, &[&str])] = &[
    (
        Holds::Values,
        false,
        &[
            "Array", "ArrayDeque", "ArrayList", "Collection", "Deque", "HashSet", "Iterable", "Iterator", "Lazy",
            "LinkedHashSet", "LinkedList", "List", "ListIterator", "MutableCollection", "MutableIterable",
            "MutableIterator", "MutableList", "MutableSet", "Optional", "PriorityQueue", "Queue", "Sequence", "Set",
            "SortedSet", "TreeSet",
        ],
    ),
    (
        Holds::Values,
        true,
        &[
            "CompletableFuture", "CopyOnWriteArrayList", "Flow", "Flux", "Mono", "MutableStateFlow", "Page",
            "ResponseEntity", "Slice", "StateFlow", "Stream",
        ],
    ),
    (
        Holds::Map,
        false,
        &["HashMap", "LinkedHashMap", "Map", "MutableMap", "SortedMap", "TreeMap"],
    ),
    (Holds::Map, true, &["ConcurrentHashMap", "ConcurrentMap"]),
    (Holds::Pair, false, &["Map.Entry", "Pair"]),
    (Holds::Pair, true, &["Entry"]),
    (
        Holds::Repository,
        true,
        &["CrudRepository", "JpaRepository", "ListCrudRepository", "MongoRepository", "PagingAndSortingRepository"],
    ),
];

const LIBRARY_PACKAGES: &[&str] = &["java.", "kotlin.", "kotlinx.", "org.springframework.", "reactor."];

fn holds(name: &str) -> Option<(Holds, bool)> {
    let (holds, needs_import, _) = LIBRARY.iter().find(|(.., names)| names.contains(&name))?;
    Some((*holds, *needs_import))
}

/// Whether `name` is a library type that holds others, in a file with
/// `imports`. A name with its package says so by itself.
pub(crate) fn is_holder(name: &str, imports: &[String]) -> bool {
    let types = type_path(name);
    if types != name {
        return holds(&types).is_some() && LIBRARY_PACKAGES.iter().any(|package| name.starts_with(package));
    }
    let first = name.split('.').next();
    let import = imports.iter().find(|path| path.rsplit('.').next() == first);
    holds(name).is_some_and(|(_, needs_import)| match import {
        Some(path) => LIBRARY_PACKAGES.iter().any(|package| path.starts_with(package)),
        None => !needs_import,
    })
}

/// Whether `written` is, by its name alone, a library type that holds others.
pub(crate) fn holds_others(written: &str) -> bool {
    name_and_arguments(written).is_some_and(|(name, _)| holds(&type_path(name)).is_some())
}

/// The names in full that `name`, as written in a file with `imports`, may
/// stand for among the library's types, the likeliest first. An import decides
/// it when there is one.
pub(crate) fn names_in_library(name: &str, imports: &[String], language_id: &str) -> Vec<String> {
    let first = name.split('.').next().unwrap_or(name);
    if !first.starts_with(char::is_uppercase) {
        if !name.contains('.') {
            return Vec::new();
        }
        // Kotlin's own are the JDK's where its library is not known.
        let of_jdk = in_java_words(name);
        let others = (of_jdk != name).then_some(of_jdk);
        return [name.to_string()].into_iter().chain(others).collect();
    }
    let imported = imports.iter().find_map(|path| {
        let (path, called) = path.split_once(" as ").unwrap_or((path, path.rsplit('.').next()?));
        (called.trim() == first).then(|| path.trim_end())
    });
    if let Some(path) = imported {
        return vec![path.to_string() + &name[first.len()..]];
    }
    let is_kotlin = language_id == KOTLIN;
    let packages = imports.iter().filter_map(|path| path.strip_suffix(".*"));
    let of_kotlin = if is_kotlin { KOTLIN_PACKAGES } else { &[] };
    let mut names: Vec<String> = packages.chain(of_kotlin.iter().copied()).map(|package| format!("{package}.{name}")).collect();
    // `import java.util.*` does not bring `List`.
    names.retain(|name| !is_kotlin || !is_kotlins_own(name));
    // Kotlin's own are the JDK's where its library is not known.
    let name = if is_kotlin { jvm_name(name) } else { name };
    for package in ["java.lang"].into_iter().chain(package_of(name)) {
        let name = format!("{package}.{name}");
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Those with types that every Kotlin file has without an import.
const KOTLIN_PACKAGES: &[&str] =
    &["kotlin", "kotlin.collections", "kotlin.io", "kotlin.ranges", "kotlin.sequences", "kotlin.text"];

/// What Java has for one of Kotlin's own types.
fn jvm_name(name: &str) -> &str {
    match name {
        "Any" => "Object",
        "MutableMap.MutableEntry" => "Map.Entry",
        _ => name.strip_prefix("Mutable").filter(|rest| package_of(rest).is_some()).unwrap_or(name),
    }
}

/// Whether `name` is a type of the JDK that is another one to Kotlin. A Kotlin
/// file can go through it to its members' types, but has other members.
pub(crate) fn is_kotlins_own(name: &str) -> bool {
    in_kotlin(name) != name
}

/// The package of a type that a chain can lead to without its name being
/// written: `Stream` of `orders.stream()`.
pub(crate) fn package_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "ArrayDeque" | "ArrayList" | "Collection" | "Comparator" | "Deque" | "HashMap" | "HashSet" | "Iterator" | "LinkedHashMap"
        | "LinkedHashSet" | "LinkedList" | "List" | "ListIterator" | "Map" | "Map.Entry" | "Optional"
        | "PriorityQueue" | "Queue" | "Set" | "SortedMap" | "SortedSet" | "TreeMap" | "TreeSet" => "java.util",
        "Stream" => "java.util.stream",
        "CompletableFuture" => "java.util.concurrent",
        "Page" | "Slice" => "org.springframework.data.domain",
        "Flux" | "Mono" => "reactor.core.publisher",
        _ => return None,
    })
}

/// `List` and `Order` of `List<Order>`, a wildcard before it and Kotlin's `?`
/// after it aside. `None` for a type written without arguments.
pub(crate) fn name_and_arguments(written: &str) -> Option<(&str, Vec<&str>)> {
    let (name, rest) = without_wildcard(written).split_once('<')?;
    let inside = rest.trim_end_matches('?').trim_end().strip_suffix('>')?;
    let (mut arguments, mut depth, mut start, mut previous) = (Vec::new(), 0usize, 0, ' ');
    for (at, c) in inside.char_indices() {
        match c {
            '<' | '(' => depth += 1,
            // Not the arrow of a function type.
            '>' if previous == '-' => {}
            '>' | ')' => depth = depth.checked_sub(1)?,
            ',' if depth == 0 => {
                arguments.push(inside[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
        previous = c;
    }
    arguments.push(inside[start..].trim());
    Some((name.trim_end(), arguments))
}

/// What comes before the type that is `this` in one of Kotlin's functions, the
/// first argument of its class: `kotlin.Function1<this T, kotlin.Unit>` for
/// `T.() -> Unit`.
pub(crate) const THIS: &str = "this ";

/// `Order` of `? extends Order` and `out Order`.
pub(crate) fn without_wildcard(written: &str) -> &str {
    let written = written.trim();
    let wildcards = ["? extends ", "? super ", "out ", "in ", THIS];
    wildcards.iter().find_map(|wildcard| written.strip_prefix(wildcard)).unwrap_or(written).trim()
}

/// The type of the member `step` of the library type `holder`, written with
/// its arguments: `Order` for `get(0)` of `List<Order>`.
pub(crate) fn member_of_holder(holder: &str, step: &MemberStep) -> Option<String> {
    let is_member = step.kind == StepKind::Member;
    told_by_holder(holder, step).filter(|told| is_member && told != UNKNOWN)
}

fn told_by_holder(holder: &str, step: &MemberStep) -> Option<String> {
    let (name, arguments) = name_and_arguments(holder)?;
    let name = type_path(name);
    let name = name.as_str();
    let member = property_name(step);
    let first = *arguments.first()?;
    match holds(name)?.0 {
        Holds::Values => match member_of_values(name, &member, step.arguments) {
            Some(Held::Value) => Some(first.to_string()),
            Some(Held::In(name)) => Some(format!("{name}<{first}>")),
            None => made_of_values(name, first, step),
        },
        Holds::Map => {
            let value = *arguments.get(1)?;
            let entries = format!("Set<Map.Entry<{first}, {value}>>");
            match member.as_str() {
                "mapKeys" => Some(format!("Map<{}, {value}>", returned(step))),
                "mapValues" => Some(format!("Map<{first}, {}>", returned(step))),
                "compute" | "computeIfAbsent" | "computeIfPresent" | "get" | "getOrDefault" | "getOrElse"
                | "getOrPut" | "getValue" | "merge" | "put" | "putIfAbsent" | "remove" => Some(value.to_string()),
                "values" => Some(format!("Collection<{value}>")),
                "keys" | "keySet" => Some(format!("Set<{first}>")),
                "entries" | "entrySet" => Some(entries),
                "onEach" => Some(holder.to_string()),
                // Another one, which cannot be changed.
                "filter" | "filterKeys" | "filterNot" | "filterValues" | "minus" | "plus" | "toMap" => {
                    Some(format!("Map<{first}, {value}>"))
                }
                "toMutableMap" => Some(format!("MutableMap<{first}, {value}>")),
                _ => told_by_holder(&entries, step),
            }
        }
        Holds::Pair => match member.as_str() {
            "component1" | "first" | "key" => Some(first.to_string()),
            "component2" | "second" | "value" => arguments.get(1).map(|second| second.to_string()),
            _ => None,
        },
        Holds::Repository => match member.as_str() {
            "findById" => Some(format!("Optional<{first}>")),
            "findByIdOrNull" | "getById" | "getOne" | "getReferenceById" | "save" | "saveAndFlush" => {
                Some(first.to_string())
            }
            "findAll" if step.arguments == Some(1) => Some(format!("Page<{first}>")),
            "findAll" | "findAllById" | "saveAll" | "saveAllAndFlush" => Some(format!("List<{first}>")),
            _ => None,
        },
    }
}

/// What a member of a type that holds values gives.
enum Held<'a> {
    Value,
    /// The values again, in the type of this name.
    In(&'a str),
}

fn member_of_values<'a>(name: &'a str, member: &str, arguments: Option<usize>) -> Option<Held<'a>> {
    let is_stream = name == "Stream";
    Some(match member {
        "findAny" | "findFirst" | "max" | "min" if is_stream => Held::In("Optional"),
        "reduce" if is_stream && arguments == Some(1) => Held::In("Optional"),
        "peek" if is_stream => Held::In(name),
        "elementAt" | "last" | "next" | "reduce" | "single" | "singleOrEmpty" if name == "Flux" => Held::In("Mono"),
        "clone" | "copyOf" if name == "Array" => Held::In(name),
        "await" | "block" | "blockFirst" | "blockLast" | "body" | "element" | "elementAt" | "elementAtOrNull"
        | "find" | "findLast" | "first" | "firstOrNull" | "get" | "getOrNull" | "join" | "last" | "lastOrNull"
        | "max" | "maxBy" | "maxByOrNull" | "min" | "minBy" | "minByOrNull" | "next" | "orElse" | "orElseGet"
        | "orElseThrow" | "peek" | "peekFirst" | "peekLast" | "poll" | "pollFirst" | "pollLast" | "pop"
        | "previous" | "random" | "randomOrNull" | "reduce" | "removeAt" | "removeFirst" | "removeLast" | "single"
        | "singleOrNull" | "value" => Held::Value,
        // `val (first, second) = orders`
        _ if member.strip_prefix("component").is_some_and(|at| at.parse::<u8>().is_ok()) => Held::Value,
        "onEach" => Held::In(name),
        "minus" | "plus" if name.ends_with("Set") => Held::In("Set"),
        "plus" if name == "Array" => Held::In(name),
        "distinct" | "distinctBy" | "drop" | "dropLast" | "dropWhile" | "filter" | "filterNot" | "filterNotNull" | "limit" | "minus"
        | "or" | "plus" | "reversed" | "shuffled" | "skip" | "sorted" | "sortedBy" | "sortedByDescending"
        | "sortedDescending" | "sortedWith" | "take" | "takeLast" | "takeWhile" => Held::In(made_from(name)),
        "content" | "subList" | "toList" => Held::In("List"),
        "toMutableList" => Held::In("MutableList"),
        "toMutableSet" => Held::In("MutableSet"),
        "toSet" => Held::In("Set"),
        "parallelStream" | "stream" => Held::In("Stream"),
        "asSequence" => Held::In("Sequence"),
        "iterator" | "listIterator" => Held::In("Iterator"),
        _ => return None,
    })
}

/// The type of what the function given to `step` returns, `?` when that is not
/// known.
fn returned(step: &MemberStep) -> &str {
    step.returns.as_ref().map_or(UNKNOWN, |returns| name_in_full(returns))
}

/// `type_` by the name a library knows it by, once that is settled: its package
/// may not be imported where the name is read next.
pub(crate) fn name_in_full(type_: &ReceiverType) -> &str {
    match &type_.library_names[..] {
        [name] => name,
        _ => &type_.type_name,
    }
}

pub(crate) const UNKNOWN: &str = "?";

/// The name of the step to what a type's constructor gives the function it is
/// given: `it` in `Rule { it.total > 1 }`.
pub(crate) const CONSTRUCTOR: &str = "<init>";

/// What a function that picks or changes the values of a `name` gives them in.
fn made_from(name: &str) -> &str {
    match name {
        "CompletableFuture" | "Flux" | "Mono" | "Optional" | "Page" | "Sequence" | "Slice" | "Stream" => name,
        "Flow" | "MutableStateFlow" | "StateFlow" => "Flow",
        // Kotlin's collections give a `List` whatever they are.
        _ => "List",
    }
}

/// The type a member of `name<value>` makes out of what the function it is
/// given returns.
fn made_of_values(name: &str, value: &str, step: &MemberStep) -> Option<String> {
    let returned = returned(step);
    let same = made_from(name);
    // Of a `List<Order>` that is returned, the orders are kept.
    let held = || name_and_arguments(returned).map_or(UNKNOWN, |(_, arguments)| arguments[0]);
    Some(match (step.name.as_str(), step.arguments?) {
        ("map" | "mapIndexed" | "mapIndexedNotNull" | "mapLatest" | "mapNotNull" | "thenApply" | "thenApplyAsync", _) => {
            format!("{same}<{returned}>")
        }
        (
            "concatMap" | "flatMap" | "flatMapConcat" | "flatMapLatest" | "flatMapMerge" | "flatMapSequential"
            | "switchMap" | "thenCompose",
            _,
        ) => format!("{same}<{}>", held()),
        ("flatMapIterable" | "flatMapMany", _) => format!("Flux<{}>", held()),
        ("associateBy", 1) => format!("Map<{returned}, {value}>"),
        ("associateBy", _) => format!("Map<{UNKNOWN}, {returned}>"),
        ("associateWith", _) => format!("Map<{value}, {returned}>"),
        ("groupBy", 1) => format!("Map<{returned}, List<{value}>>"),
        ("groupBy", _) => format!("Map<{UNKNOWN}, List<{returned}>>"),
        ("firstNotNullOf" | "firstNotNullOfOrNull" | "fold" | "maxOf" | "maxOfOrNull" | "minOf" | "minOfOrNull", _) => {
            returned.to_string()
        }
        _ => return None,
    })
}

/// Whether the type of a call of `method` comes from what the function it is
/// given returns.
pub(crate) fn is_made_of_what_is_returned(method: &str) -> bool {
    let step = MemberStep { arguments: Some(1), ..call(method) };
    matches!(method, "mapKeys" | "mapValues") || made_of_values("", "", &step).is_some()
}

/// Whether a call of Kotlin's `function` is what the lambda it is given
/// returns, whatever it is called on. `is_called_on` tells whether it is on
/// something.
pub(crate) fn is_what_is_returned(function: &str, is_called_on: bool) -> bool {
    match function {
        "run" => true,
        "let" | "use" => is_called_on,
        "coroutineScope" | "runBlocking" | "supervisorScope" | "synchronized" | "with" | "withContext" => !is_called_on,
        _ => false,
    }
}

/// Whether a call of Kotlin's `function`, given a lambda, is what it is called
/// on.
pub(crate) fn is_its_receiver(function: &str) -> bool {
    matches!(function, "also" | "apply" | "takeIf" | "takeUnless")
}

/// The name of `step` as a property: `content` for `getContent()`.
fn property_name(step: &MemberStep) -> String {
    let property = step.name.strip_prefix("get").filter(|_| step.arguments == Some(0));
    match property.and_then(|property| property.chars().next().filter(|first| first.is_uppercase())) {
        Some(first) => first.to_lowercase().chain(step.name[3 + first.len_utf8()..].chars()).collect(),
        None => step.name.clone(),
    }
}

/// The members to follow from a type to what a loop over it goes through.
pub(crate) fn steps_to_element() -> Vec<MemberStep> {
    ["iterator", "next"].map(call).to_vec()
}

/// The member the `index`th name of `val (a, b) = value` is given.
pub(crate) fn component(index: usize) -> MemberStep {
    call(&format!("component{}", index + 1))
}

pub(crate) fn call(name: &str) -> MemberStep {
    MemberStep {
        name: name.to_string(),
        arguments: Some(0),
        returns: None,
        given: Vec::new(),
        is_unqualified: false,
        type_arguments: Vec::new(),
        kind: StepKind::Member,
    }
}

/// The members to follow from the value `method` is called on to the
/// `index`th of the `count` parameters of the lambda it is given: what
/// `order` is in `orders.forEach(order -> ...)`. `None` when it is something
/// else, as an index is.
pub(crate) fn steps_to_lambda_parameter(method: &str, index: usize, count: usize) -> Option<Vec<MemberStep>> {
    let part = |at| [steps_to_element(), vec![component(at)]].concat();
    let is_last = index + 1 == count;
    match method {
        "also" | "let" | "takeIf" | "takeUnless" | "use" => Some(Vec::new()),
        "chunked" | "computeIfAbsent" | "elementAtOrElse" | "getOrElse" | "windowed" => None,
        "filterKeys" => Some(part(0)),
        "filterValues" => Some(part(1)),
        // A map's.
        "compute" | "computeIfPresent" | "forEach" | "replaceAll" if count == 2 => Some(part(index)),
        "fold" | "runningFold" | "scan" => is_last.then(steps_to_element),
        _ if method.ends_with("Indexed") => (is_last && count > 1).then(steps_to_element),
        _ => Some(steps_to_element()),
    }
}

/// Whether the lambda given to Kotlin's `function` has no `it`, so one written
/// in it is that of a lambda around.
pub(crate) fn has_no_it(function: &str) -> bool {
    const WITHOUT: &[&str] = &[
        "apply", "async", "buildList", "buildMap", "buildSet", "buildString", "coroutineScope", "getOrPut", "ifBlank",
        "ifEmpty", "launch", "lazy", "orElseGet", "run", "runBlocking", "runCatching", "synchronized", "with",
        "withContext",
    ];
    WITHOUT.contains(&function)
}

/// The type Kotlin's `function<arguments>()` creates: `List` for `listOf`.
pub(crate) fn created_by(function: &str) -> Option<&'static str> {
    Some(match function {
        "arrayListOf" | "mutableListOf" => "MutableList",
        "arrayOf" | "arrayOfNulls" | "emptyArray" => "Array",
        "emptyList" | "listOf" | "listOfNotNull" => "List",
        "emptyMap" | "mapOf" => "Map",
        "emptySequence" | "sequenceOf" => "Sequence",
        "emptySet" | "setOf" => "Set",
        "hashMapOf" | "linkedMapOf" | "mutableMapOf" => "MutableMap",
        "hashSetOf" | "linkedSetOf" | "mutableSetOf" => "MutableSet",
        _ => return None,
    })
}

#[cfg(test)]
#[path = "library_types_test.rs"]
mod library_types_test;
