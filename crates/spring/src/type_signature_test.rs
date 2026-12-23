use super::*;

fn known(pairs: &[(&str, &str)]) -> TypeArguments {
    pairs.iter().map(|(name, written)| (name.to_string(), written.to_string())).collect()
}

#[test]
fn a_field_is_told_as_java_writes_it() {
    let known = known(&[("E", "Order"), ("W", "? extends Order")]);
    for (signature, expected) in [
        ("I", "int"),
        ("[[Z", "boolean[][]"),
        ("Ljava/lang/String;", "java.lang.String"),
        ("TE;", "Order"),
        ("TT;", "T"),
        ("Ljava/util/List<TE;>;", "java.util.List<Order>"),
        ("Ljava/util/Map$Entry<Ljava/lang/Long;[TE;>;", "java.util.Map.Entry<java.lang.Long, Order[]>"),
        ("Ljava/util/List<+TE;>;", "java.util.List<? extends Order>"),
        ("Ljava/util/List<-TW;>;", "java.util.List<? extends Order>"),
        ("Ljava/lang/Class<*>;", "java.lang.Class<?>"),
        ("Lshop/Outer<TE;>.Inner<TE;>;", "shop.Outer.Inner<Order>"),
        ("Lshop/Outer<TE;>.Inner;", "shop.Outer.Inner"),
    ] {
        assert_eq!(field_type(signature, &known).as_deref(), Some(expected), "{signature}");
    }
    for broken in ["", "Q", "Ljava/lang/String", "TE", "Ljava/util/List<TE;", "["] {
        assert_eq!(field_type(broken, &known), None, "{broken}");
    }
}

#[test]
fn a_class_tells_its_parameters_and_supertypes() {
    let signature = "<K:Ljava/lang/Object;V::Ljava/lang/Comparable<TV;>;:Ljava/io/Serializable;>Lshop/Base;Lshop/Has<TK;>;";
    let found = class_signature(signature, &known(&[("K", "Long")])).unwrap();
    assert_eq!(found.parameters, known(&[("K", "java.lang.Object"), ("V", "java.lang.Comparable<V>")]));
    assert_eq!(found.supertypes, ["shop.Base", "shop.Has<Long>"]);
}

#[test]
fn a_methods_own_parameter_hides_the_classs() {
    let found = method_type("<T:Lshop/Base;>(TT;TE;I)TT;^Ljava/io/IOException;", &known(&[("T", "Long"), ("E", "Order")])).unwrap();
    assert_eq!(found.parameters, known(&[("T", "shop.Base")]));
    assert_eq!(found.arguments, ["T", "Order", "int"]);
    assert_eq!(found.returns, "T");
}

#[test]
fn a_list_shows_types_without_their_packages() {
    for (written, expected) in [
        ("int", "int"),
        ("java.util.Map.Entry<java.lang.Long, shop.Order[]>", "Map.Entry<Long, Order[]>"),
        ("java.util.function.Function<? super Order, ? extends R>", "Function<? super Order, ? extends R>"),
    ] {
        assert_eq!(without_packages(written), expected);
    }
}

#[test]
fn a_parameter_is_what_stands_in_its_place() {
    let parameters = known(&[("R", OBJECT)]);
    let found = |pattern: &str, written: &str| {
        let mut found = Vec::new();
        match_parameters(pattern, written, &parameters, &mut found);
        found.into_iter().next().map(|(_, written)| written)
    };
    assert_eq!(found("? extends R", "Order").as_deref(), Some("Order"));
    assert_eq!(found("? extends java.util.stream.Stream<? extends R>", "Stream<Order>").as_deref(), Some("Order"));
    assert_eq!(found("java.util.Optional<R>", "Order"), None);
    assert_eq!(found("R", "?"), None);
}
