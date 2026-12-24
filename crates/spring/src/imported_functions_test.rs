use super::*;
use crate::JAVA;

#[test]
fn the_types_whose_members_are_imported_are_one_type() {
    let imports = ["java.util.*", "org.mockito.Mockito.*", "shop.Orders.sample", "shop.Order", "org.assertj.core.api.Assertions.*"];
    let imports = imports.map(str::to_string);

    let name = type_of_imported_functions(&imports, JAVA).unwrap();
    assert_eq!(imported_from(&name).unwrap().collect::<Vec<_>>(), ["org.mockito.Mockito", "org.assertj.core.api.Assertions"]);
    assert_eq!(type_of_imported_functions(&imports[..1], JAVA), None);
    // Kotlin has some of its own.
    let name = type_of_imported_functions(&[], KOTLIN).unwrap();
    assert_eq!(imported_from(&name).unwrap().count(), 0);
    assert!(imported_from("shop.Order").is_none());

    let name = type_of_imported_functions(&imports, KOTLIN).unwrap();
    assert_eq!(imported_from(&name).unwrap().collect::<Vec<_>>(), ["org.mockito.Mockito", "org.assertj.core.api.Assertions"]);

    assert_eq!(type_imported_for("sample", &imports), Some("shop.Orders"));
    assert_eq!(type_imported_for("Order", &imports), None);
    let renamed = ["shop.Orders.sample as first".to_string()];
    assert_eq!(type_imported_for("first", &renamed), Some("shop.Orders"));
    assert_eq!(type_imported_for("sample", &renamed), None);
}

#[test]
fn a_kotlin_file_can_call_the_functions_it_imports() {
    let imports = ["kotlinx.coroutines.*", "org.boot.runApplication", "shop.open as start", "shop.Order", "shop.Orders.sample"];
    let name = type_of_imported_functions(&imports.map(str::to_string), KOTLIN).unwrap();
    for (package, function, is_imported) in [
        ("kotlinx.coroutines", "launch", true),
        ("kotlinx.coroutines.flow", "flowOf", false),
        ("org.boot", "runApplication", true),
        ("org.boot", "run", false),
        ("org.boot.other", "runApplication", false),
        ("shop", "open", true),
        ("shop", "Order", false),
    ] {
        assert_eq!(imports_function(&name, package, function), is_imported, "{package}.{function}");
    }
    assert!(!imports_function("shop.Order", "shop", "Order"));
    assert_eq!(imported_from(&name).unwrap().count(), 0);
}
