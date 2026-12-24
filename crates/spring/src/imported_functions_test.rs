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

    assert_eq!(type_imported_for("sample", &imports), Some("shop.Orders"));
    assert_eq!(type_imported_for("Order", &imports), None);
}
