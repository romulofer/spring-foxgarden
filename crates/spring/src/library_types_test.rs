use fg_extension::{MemberView, ReceiverType};

use super::*;

fn member(holder: &str, name: &str, arguments: Option<usize>) -> Option<String> {
    let step = MemberStep { arguments, ..call(name) };
    member_of_holder(holder, &step)
}

#[test]
fn a_types_arguments_are_told_apart_at_the_commas_between_them() {
    for (written, expected) in [
        ("List<Order>", Some(("List", vec!["Order"]))),
        ("List<Order>?", Some(("List", vec!["Order"]))),
        ("Map<Long, List<Order>>", Some(("Map", vec!["Long", "List<Order>"]))),
        ("Map<String, (Int, Int) -> Order>", Some(("Map", vec!["String", "(Int, Int) -> Order"]))),
        ("? extends List<Order>", Some(("List", vec!["Order"]))),
        ("Order", None),
        ("List<Order", None),
        ("List<A>B>", None),
    ] {
        assert_eq!(name_and_arguments(written), expected, "{written}");
    }
}

#[test]
fn a_holder_gives_the_types_it_is_written_with() {
    for (holder, name, arguments, expected) in [
        ("List<Order>", "get", Some(1), Some("Order")),
        ("List<Order>", "getFirst", Some(0), Some("Order")),
        ("List<Order>", "size", Some(0), None),
        ("List<Order>", "stream", Some(0), Some("Stream<Order>")),
        ("Set<Order>", "iterator", Some(0), Some("Iterator<Order>")),
        ("Stream<Order>", "filter", Some(1), Some("Stream<Order>")),
        ("Stream<Order>", "findFirst", Some(0), Some("Optional<Order>")),
        ("Stream<Order>", "map", Some(1), Some("Stream<?>")),
        ("Stream<Order>", "map", None, None),
        ("Deque<Order>", "peek", Some(0), Some("Order")),
        ("Stream<Order>", "peek", Some(1), Some("Stream<Order>")),
        ("Flux<Order>", "next", Some(0), Some("Mono<Order>")),
        ("Flux<Order>", "blockFirst", Some(0), Some("Order")),
        ("Iterator<Order>", "next", Some(0), Some("Order")),
        ("Page<Order>", "getContent", Some(0), Some("List<Order>")),
        ("Page<Order>", "content", None, Some("List<Order>")),
        ("Map<Long, Order>", "get", Some(1), Some("Order")),
        ("Map<Long, Order>", "keySet", Some(0), Some("Set<Long>")),
        ("Map<Long, Order>", "iterator", Some(0), Some("Iterator<Map.Entry<Long, Order>>")),
        ("Map<Long, Order>", "maxByOrNull", Some(1), Some("Map.Entry<Long, Order>")),
        ("Map<Long, Order>", "plus", Some(1), Some("Map<Long, Order>")),
        ("MutableMap<Long, Order>", "toMap", Some(0), Some("Map<Long, Order>")),
        ("Map<Long, Order>", "toMutableMap", Some(0), Some("MutableMap<Long, Order>")),
        ("MutableMap<Long, Order>", "onEach", Some(1), Some("MutableMap<Long, Order>")),
        ("MutableList<Order>", "filter", Some(1), Some("List<Order>")),
        ("MutableSet<Order>", "plus", Some(1), Some("Set<Order>")),
        ("Set<Order>", "sortedBy", Some(1), Some("List<Order>")),
        ("Set<Order>", "toMutableSet", Some(0), Some("MutableSet<Order>")),
        ("Map.Entry<Long, Order>", "getValue", Some(0), Some("Order")),
        ("Pair<Long, Order>", "first", None, Some("Long")),
        ("JpaRepository<Order, Long>", "findById", Some(1), Some("Optional<Order>")),
        ("JpaRepository<Order, Long>", "findAll", Some(0), Some("List<Order>")),
        ("JpaRepository<Order, Long>", "findAll", Some(1), Some("Page<Order>")),
        ("JpaRepository<Order, Long>", "save", Some(1), Some("Order")),
        ("JpaRepository<Order, Long>", "count", Some(0), None),
        ("Box<Order>", "get", Some(0), None),
    ] {
        assert_eq!(member(holder, name, arguments).as_deref(), expected, "{holder}.{name}");
    }
}

#[test]
fn what_a_function_returns_is_what_a_member_makes() {
    for (holder, name, arguments, returned, expected) in [
        ("Stream<Order>", "map", 1, "Customer", "Stream<Customer>"),
        ("Optional<Order>", "map", 1, "Customer", "Optional<Customer>"),
        ("Set<Order>", "mapNotNull", 1, "Customer", "List<Customer>"),
        ("StateFlow<Order>", "map", 1, "Customer", "Flow<Customer>"),
        ("Map<Long, Order>", "map", 1, "Customer", "List<Customer>"),
        ("Map<Long, Order>", "mapValues", 1, "Customer", "Map<Long, Customer>"),
        ("Map<Long, Order>", "mapKeys", 1, "Customer", "Map<Customer, Order>"),
        ("Stream<Order>", "flatMap", 1, "Stream<Line>", "Stream<Line>"),
        ("Mono<Order>", "flatMapMany", 1, "Flux<Line>", "Flux<Line>"),
        ("List<Order>", "flatMap", 1, "Set<Line>", "List<Line>"),
        ("List<Order>", "flatMap", 1, "Line", "List<?>"),
        ("List<Order>", "groupBy", 1, "Customer", "Map<Customer, List<Order>>"),
        ("List<Order>", "groupBy", 2, "Customer", "Map<?, List<Customer>>"),
        ("List<Order>", "associateBy", 1, "Customer", "Map<Customer, Order>"),
        ("List<Order>", "associateBy", 2, "Customer", "Map<?, Customer>"),
        ("List<Order>", "associateWith", 1, "Customer", "Map<Order, Customer>"),
        ("List<Order>", "firstNotNullOfOrNull", 1, "Customer", "Customer"),
    ] {
        let returns = ReceiverType {
            type_name: returned.to_string(),
            source_name: returned.to_string(),
            view: MemberView::Outside,
            in_this_file: false,
            library_names: Vec::new(),
            steps: Vec::new(),
            is_the_receivers: false, otherwise: None, excluded: Vec::new(),
        };
        let step = MemberStep { arguments: Some(arguments), returns: Some(Box::new(returns)), ..call(name) };
        assert_eq!(member_of_holder(holder, &step).as_deref(), Some(expected), "{holder}.{name}");
        assert!(is_made_of_what_is_returned(name), "{name}");
    }
    assert!(!is_made_of_what_is_returned("filter"));
}

/// A project may have a `Page` of its own, or import another's `List`.
#[test]
fn a_name_a_project_may_have_too_must_be_imported_from_the_library() {
    let imports = |path: &str| vec![path.to_string()];
    assert!(is_holder("List", &[]));
    assert!(is_holder("List", &imports("java.util.List")));
    assert!(!is_holder("List", &imports("com.example.List")));
    assert!(!is_holder("Page", &[]));
    assert!(is_holder("Page", &imports("org.springframework.data.domain.Page")));
    assert!(!is_holder("Page", &imports("com.example.Page")));
    assert!(!is_holder("Box", &imports("java.util.Box")));
}

#[test]
fn a_lambdas_parameter_is_what_its_place_says() {
    let steps = |method, index, count| {
        let steps = steps_to_lambda_parameter(method, index, count)?;
        Some(steps.into_iter().map(|step| step.name).collect::<Vec<_>>().join("."))
    };
    assert_eq!(steps("let", 0, 1).as_deref(), Some(""));
    assert_eq!(steps("map", 0, 1).as_deref(), Some("iterator.next"));
    assert_eq!(steps("reduce", 0, 2).as_deref(), Some("iterator.next"));
    assert_eq!(steps("forEach", 1, 2).as_deref(), Some("iterator.next.component2"));
    assert_eq!(steps("fold", 1, 2).as_deref(), Some("iterator.next"));
    assert_eq!(steps("fold", 0, 2), None);
    assert_eq!(steps("forEachIndexed", 1, 2).as_deref(), Some("iterator.next"));
    assert_eq!(steps("forEachIndexed", 0, 2), None);
    assert_eq!(steps("getOrElse", 0, 1), None);
}
