use super::{receiver_of_function, result_of_function, values_of_function};

#[test]
fn a_functions_type_tells_what_it_takes_and_gives() {
    for (written, takes, gives) in [
        ("(Order) -> Line", Some(&["Order"][..]), Some("Line")),
        ("() -> Line", Some(&[]), Some("Line")),
        ("((Order) -> Line)?", Some(&["Order"]), Some("Line")),
        ("suspend (Order, Map<Int, Line>) -> Unit", Some(&["Order", "Map<Int, Line>"]), Some("Unit")),
        ("(order: Order, at: Int) -> Line?", Some(&["Order", "Int"]), Some("Line?")),
        ("Shop.(Order) -> Line", Some(&["Order"]), Some("Line")),
        ("Shop.() -> Unit", Some(&[]), Some("Unit")),
        ("((Order) -> Line, Int) -> Line", Some(&["(Order) -> Line", "Int"]), Some("Line")),
        ("(Order) -> (Line) -> Int", Some(&["Order"]), Some("(Line) -> Int")),
        ("java.util.function.Function<? super Order, ? extends Line>", Some(&["? super Order"]), Some("? extends Line")),
        ("BiFunction<Order, Int, Line>", Some(&["Order", "Int"]), Some("Line")),
        ("Supplier<Order>", Some(&[]), Some("Order")),
        ("Consumer<Order>", Some(&["Order"]), None),
        ("Comparator<Order>", Some(&["Order", "Order"]), None),
        ("kotlin.Function2<Order, Int, Line>", Some(&["Order", "Int"]), None),
        ("Customizer<Order>", None, None),
        ("Runnable", Some(&[]), None),
        ("List<(Order) -> Line>", None, None),
        ("(Order", None, None),
    ] {
        let taken = values_of_function(written);
        assert_eq!(taken, takes.map(|takes| takes.iter().map(|name| name.to_string()).collect()), "{written}");
        assert_eq!(result_of_function(written), gives, "{written}");
    }
}

#[test]
fn a_function_may_have_a_this_of_its_own() {
    for (written, expected) in [
        ("Order.() -> Unit", Some("Order")),
        ("suspend Order.(Line, Int) -> Unit", Some("Order")),
        ("(Order<Line>.((Int) -> Int) -> Unit)?", Some("Order<Line>")),
        ("(Order?).() -> Unit", Some("Order?")),
        ("shop.Order.() -> Unit", Some("shop.Order")),
        ("(Order) -> Unit", None),
        ("() -> Order.() -> Unit", None),
        ("Function<Order, Line>", None),
    ] {
        assert_eq!(receiver_of_function(written), expected, "{written}");
    }
}
