//! The library's types that hold others: `List<Order>`, `Map<Long, Order>`,
//! `Optional<Order>`, a Spring Data repository. Their sources are not the
//! project's, so what leads from one to the type it holds is told here, by
//! the names of its members. Only those are known: a member that gives
//! anything else is not answered.

use fg_extension::MemberStep;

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
/// `imports`.
pub(crate) fn is_holder(name: &str, imports: &[String]) -> bool {
    let first = name.split('.').next();
    let import = imports.iter().find(|path| path.rsplit('.').next() == first);
    holds(name).is_some_and(|(_, needs_import)| match import {
        Some(path) => LIBRARY_PACKAGES.iter().any(|package| path.starts_with(package)),
        None => !needs_import,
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

/// `Order` of `? extends Order` and `out Order`.
pub(crate) fn without_wildcard(written: &str) -> &str {
    let written = written.trim();
    let wildcards = ["? extends ", "? super ", "out ", "in "];
    wildcards.iter().find_map(|wildcard| written.strip_prefix(wildcard)).unwrap_or(written).trim()
}

/// The type of the member `step` of the library type `holder`, written with
/// its arguments: `Order` for `get(0)` of `List<Order>`.
pub(crate) fn member_of_holder(holder: &str, step: &MemberStep) -> Option<String> {
    let (name, arguments) = name_and_arguments(holder)?;
    let member = property_name(step);
    let first = *arguments.first()?;
    match holds(name)?.0 {
        Holds::Values => member_of_values(name, &member, step.arguments).map(|found| match found {
            Held::Value => first.to_string(),
            Held::In(name) => format!("{name}<{first}>"),
        }),
        Holds::Map => {
            let value = *arguments.get(1)?;
            let entries = format!("Set<Map.Entry<{first}, {value}>>");
            match member.as_str() {
                "compute" | "computeIfAbsent" | "computeIfPresent" | "get" | "getOrDefault" | "getOrElse"
                | "getOrPut" | "getValue" | "merge" | "put" | "putIfAbsent" | "remove" => Some(value.to_string()),
                "values" => Some(format!("Collection<{value}>")),
                "keys" | "keySet" => Some(format!("Set<{first}>")),
                "entries" | "entrySet" => Some(entries),
                "filter" | "filterKeys" | "filterNot" | "filterValues" | "toMap" | "toMutableMap" => {
                    Some(holder.to_string())
                }
                _ => member_of_holder(&entries, step),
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
        "await" | "block" | "blockFirst" | "blockLast" | "body" | "element" | "elementAt" | "elementAtOrNull"
        | "find" | "findLast" | "first" | "firstOrNull" | "get" | "getOrNull" | "join" | "last" | "lastOrNull"
        | "max" | "maxBy" | "maxByOrNull" | "min" | "minBy" | "minByOrNull" | "next" | "orElse" | "orElseGet"
        | "orElseThrow" | "peek" | "peekFirst" | "peekLast" | "poll" | "pollFirst" | "pollLast" | "pop"
        | "previous" | "random" | "randomOrNull" | "reduce" | "removeAt" | "removeFirst" | "removeLast" | "single"
        | "singleOrNull" | "value" => Held::Value,
        // `val (first, second) = orders`
        _ if member.strip_prefix("component").is_some_and(|at| at.parse::<u8>().is_ok()) => Held::Value,
        "distinct" | "distinctBy" | "drop" | "dropLast" | "dropWhile" | "filter" | "filterNot" | "filterNotNull" | "limit" | "minus"
        | "onEach" | "or" | "plus" | "reversed" | "shuffled" | "skip" | "sorted" | "sortedBy"
        | "sortedByDescending" | "sortedDescending" | "sortedWith" | "take" | "takeLast" | "takeWhile" => {
            Held::In(name)
        }
        "content" | "subList" | "toList" | "toMutableList" => Held::In("List"),
        "toMutableSet" | "toSet" => Held::In("Set"),
        "parallelStream" | "stream" => Held::In("Stream"),
        "asSequence" => Held::In("Sequence"),
        "iterator" | "listIterator" => Held::In("Iterator"),
        _ => return None,
    })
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

fn call(name: &str) -> MemberStep {
    MemberStep {
        name: name.to_string(),
        arguments: Some(0),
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
