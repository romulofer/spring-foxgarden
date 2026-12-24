use fg_extension::{GivenValue, MemberView, ReceiverType};

use super::*;
use crate::library_types::call;
use crate::type_signature::method_type;

/// A `Dog` is an `Animal`, and lists are what they are in Java.
struct Zoo;

impl Types for Zoo {
    fn with_supertypes(&self, written: &str) -> Vec<String> {
        let (name, arguments) = written.split_at(written.find('<').unwrap_or(written.len()));
        let supertypes: &[&str] = match name {
            "zoo.Dog" => &["zoo.Animal"],
            "java.util.ArrayList" => &["java.util.List", "java.util.Collection"],
            "java.lang.Integer" => &["java.lang.Number"],
            "zoo.Animal" | "java.util.List" | "java.lang.String" | "java.util.function.Supplier" => &[],
            _ => return Vec::new(),
        };
        let supertypes = supertypes.iter().map(|supertype| supertype.to_string() + arguments);
        [written.to_string()].into_iter().chain(supertypes).chain([OBJECT.to_string()]).collect()
    }

    fn result_of_function(&self, written: &str) -> Option<String> {
        let (name, arguments) = name_and_arguments(written)?;
        (name == "java.util.function.Supplier").then(|| arguments[0].to_string())
    }
}

/// What a call of one of `signatures` gives for values of the types `given`: a
/// function's after `->`, `_` for one that is not known. A signature starts
/// with `...` when its last parameter takes any number of values.
fn told_for(signatures: &[&str], given: &[&str]) -> Option<String> {
    let callees = signatures.iter().map(|signature| {
        let is_variadic = signature.starts_with("...");
        let mut type_ = method_type(signature.trim_start_matches("..."), &Vec::new()).unwrap();
        if let Some(last) = type_.arguments.last_mut().filter(|_| is_variadic) {
            *last = last.strip_suffix("[]").unwrap().to_string();
        }
        Callee { variadic: is_variadic.then(|| type_.arguments.len() - 1), type_ }
    });
    let given = given.iter().map(|written| {
        let type_name = written.trim_start_matches("->").to_string();
        let type_ = ReceiverType {
            source_name: String::new(),
            type_name,
            view: MemberView::Outside,
            in_this_file: false,
            library_names: Vec::new(),
            steps: Vec::new(),
            is_the_receivers: false,
        };
        GivenValue { range: 0..0, is_function: written.starts_with("->"), type_: (*written != "_").then_some(type_) }
    });
    let given: Vec<GivenValue> = given.collect();
    let callees: Vec<Callee> = callees.collect();
    let step = MemberStep { arguments: Some(given.len()), given, ..call("f") };
    assert!(depends_on_arguments(&callees, &step), "{signatures:?}");
    told(callees, &step, &Zoo).unwrap()
}

const ANY_OF: &str = "...<T:Ljava/lang/Object;>([TT;)Ljava/util/List<TT;>;";

#[test]
fn a_type_parameter_is_what_a_value_is() {
    const ITSELF: &str = "<T:Ljava/lang/Object;>(TT;)TT;";
    const FIRST: &str = "<T:Ljava/lang/Object;>(Ljava/util/Collection<+TT;>;)TT;";
    const PAIR: &str = "<K:Ljava/lang/Object;V:Ljava/lang/Object;>(TK;TV;)Ljava/util/Map<TK;TV;>;";
    const SUPPLIED: &str = "<T:Ljava/lang/Object;>(Ljava/util/function/Supplier<+TT;>;)Ljava/util/Optional<TT;>;";
    for (signature, given, expected) in [
        (ITSELF, &["Order"][..], Some("Order")),
        (ITSELF, &["int"], Some("java.lang.Integer")),
        (ITSELF, &["_"], None),
        // Of a type it extends.
        (FIRST, &["java.util.ArrayList<Order>"], Some("Order")),
        (FIRST, &["zoo.Dog"], None),
        (PAIR, &["java.lang.String", "Order"], Some("java.util.Map<java.lang.String, Order>")),
        (PAIR, &["_", "Order"], Some("java.util.Map<?, Order>")),
        (SUPPLIED, &["->Order"], Some("java.util.Optional<Order>")),
        ("<T:Ljava/lang/Object;>([TT;)[TT;", &["Array<Order>"], Some("Order[]")),
        ("<T:Lzoo/Animal;>()TT;", &["_"], Some("zoo.Animal")),
    ] {
        assert_eq!(told_for(&[signature], given).as_deref(), expected, "{signature} {given:?}");
    }
}

#[test]
fn any_number_of_values_have_one_type_or_none_that_is_known() {
    for (given, expected) in [
        (&["Order"][..], "java.util.List<Order>"),
        (&["Order", "Order", "Order"], "java.util.List<Order>"),
        (&["Order", "_"], "java.util.List<Order>"),
        (&["Order", "Customer", "Order"], "java.util.List<?>"),
        // An array is taken for the values it holds, one of numbers is not.
        (&["Array<Order>"], "java.util.List<Order>"),
        (&["Array<Order>", "Array<Order>"], "java.util.List<Array<Order>>"),
        (&["Array<int>"], "java.util.List<Array<int>>"),
    ] {
        assert_eq!(told_for(&[ANY_OF], given).as_deref(), Some(expected), "{given:?}");
    }
}

#[test]
fn of_overloads_the_one_nearest_to_the_values_is_called() {
    let assertions = [
        "(I)Lzoo/OfInt;",
        "(J)Lzoo/OfLong;",
        "(Ljava/lang/Integer;)Lzoo/OfInteger;",
        "(Ljava/lang/String;)Lzoo/OfString;",
        "(Lzoo/Animal;)Lzoo/OfAnimal;",
        "<E:Ljava/lang/Object;>(Ljava/util/List<+TE;>;)Lzoo/OfList<TE;>;",
        "<T:Ljava/lang/Object;>(TT;)Lzoo/OfAny<TT;>;",
        "([I)Lzoo/OfInts;",
        "<T:Ljava/lang/Object;>([TT;)Lzoo/OfArray<TT;>;",
        "<T:Ljava/lang/Object;>(Ljava/util/function/Supplier<TT;>;)Lzoo/OfSupplier<TT;>;",
    ];
    for (given, expected) in [
        ("int", Some("zoo.OfInt")),
        ("short", Some("zoo.OfInt")),
        ("long", Some("zoo.OfLong")),
        ("java.lang.Integer", Some("zoo.OfInteger")),
        ("java.lang.String", Some("zoo.OfString")),
        ("zoo.Dog", Some("zoo.OfAnimal")),
        ("java.util.ArrayList<zoo.Dog>", Some("zoo.OfList<zoo.Dog>")),
        ("Order", Some("zoo.OfAny<Order>")),
        ("Array<int>", Some("zoo.OfInts")),
        ("Array<zoo.Dog>", Some("zoo.OfArray<zoo.Dog>")),
        ("->Order", Some("zoo.OfSupplier<Order>")),
        ("_", None),
    ] {
        assert_eq!(told_for(&assertions, &[given]).as_deref(), expected, "{given}");
    }
}

#[test]
fn a_type_that_says_it_all_needs_no_values() {
    let callee = |signature: &str| Callee { type_: method_type(signature, &Vec::new()).unwrap(), variadic: None };
    let given = vec![GivenValue { range: 0..1, is_function: false, type_: None }];
    let step = MemberStep { arguments: Some(1), given, ..call("f") };
    let depends = |signatures: &[&str], step: &MemberStep| {
        depends_on_arguments(&signatures.iter().map(|signature| callee(signature)).collect::<Vec<_>>(), step)
    };

    assert!(!depends(&["(I)Lzoo/Dog;", "(J)Lzoo/Dog;"], &step));
    assert!(depends(&["(I)Lzoo/Dog;", "(J)Lzoo/Animal;"], &step));
    assert!(depends(&["<T:Ljava/lang/Object;>(TT;)Ljava/util/List<TT;>;"], &step));
    assert!(!depends(&["<T:Ljava/lang/Object;>(TT;)Lzoo/Dog;"], &step));
    assert!(!depends(&["<T:Ljava/lang/Object;>(TT;)TT;"], &MemberStep { given: Vec::new(), ..step.clone() }));
}
