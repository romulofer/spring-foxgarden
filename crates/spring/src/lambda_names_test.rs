use fg_extension::TakenLambda;

use super::lambda_of;

/// `lambda` as it goes in: `{ }`, `() { at, order -> }`, empty for none.
pub(crate) fn as_written(lambda: &Option<TakenLambda>) -> String {
    let Some(lambda) = lambda else { return String::new() };
    if !lambda.told_by.is_empty() {
        return format!("told by {}", lambda.told_by);
    }
    let header = if lambda.names.is_empty() { String::new() } else { format!("{} -> ", lambda.names.join(", ")) };
    format!("{}{{ {header}}}", if lambda.after_others { "() " } else { "" })
}

#[test]
fn a_functions_parameters_are_named() {
    for (written, expected) in [
        ("(Int, Order) -> Unit", "i, order"),
        ("(index: Int, Order) -> Unit", "index, order"),
        ("(acc: R, T) -> R", "acc, t"),
        ("Page.(String, List<Order>?) -> Unit", "s, orders"),
        ("suspend (Order, Order) -> Unit", "order1, order2"),
        ("(order: Order, Order) -> Unit", "order, order2"),
        ("(shop.Order, Map.Entry<Int, Line>) -> Unit", "order, entry"),
        ("(Object, When) -> Unit", "value1, value2"),
        ("((Order) -> Line, Order) -> Unit", "value, order"),
        ("BiConsumer<in Int, out Order>", "i, order"),
        ("Comparator<Order>", "order1, order2"),
        // `it`, or nothing.
        ("(Order) -> Unit", ""),
        ("(order: Order) -> Unit", ""),
        ("Order.() -> Unit", ""),
        ("Runnable", ""),
    ] {
        let lambda = lambda_of(written, true).expect(written);
        assert_eq!(lambda.names.join(", "), expected, "{written}");
        assert!(lambda.after_others);
    }
    assert_eq!(lambda_of("List<Order>", false), None);
}
