use super::*;

#[test]
fn a_type_of_the_jdk_is_the_one_kotlin_has() {
    for (java, kotlin) in [
        ("java.lang.String", "kotlin.String"),
        ("int", "kotlin.Int"),
        ("int[]", "kotlin.IntArray"),
        ("java.lang.Integer[][]", "kotlin.Array<kotlin.Array<kotlin.Int>>"),
        ("java.util.Map<? extends java.lang.Long, java.util.List<Order>>", "kotlin.collections.MutableMap<out kotlin.Long, kotlin.collections.MutableList<Order>>"),
        ("java.util.Map.Entry<?, Order?>", "kotlin.collections.MutableMap.MutableEntry<?, Order?>"),
        ("java.util.ArrayList<java.lang.Object>", "java.util.ArrayList<kotlin.Any>"),
    ] {
        assert_eq!(in_kotlin(java), kotlin);
        assert_eq!(in_kotlin(kotlin), kotlin);
    }
}

#[test]
fn a_type_of_kotlins_is_one_of_the_jdks_to_java() {
    for (kotlin, java) in [
        ("kotlin.String", "java.lang.String"),
        ("kotlin.collections.List<kotlin.String>", "java.util.List<kotlin.String>"),
        ("kotlin.collections.MutableList<Order>", "java.util.List<Order>"),
        ("kotlin.collections.Map.Entry<Long, Order>", "java.util.Map.Entry<Long, Order>"),
        ("kotlin.text.Regex", "kotlin.text.Regex"),
        // A primitive has no members.
        ("kotlin.Int", "kotlin.Int"),
    ] {
        assert_eq!(in_java(kotlin), java);
    }
}

#[test]
fn a_list_shows_a_type_as_kotlin_writes_it() {
    for (written, shown) in [
        ("kotlin.Function2<kotlin.Int, in Order, out kotlin.collections.List<R>>", "(Int, Order) -> List<R>"),
        ("kotlin.Function1<T, kotlin.Unit>?", "((T) -> Unit)?"),
        ("kotlin.Function0<kotlin.Function1<T, R>>", "() -> (T) -> R"),
        ("kotlin.coroutines.SuspendFunction1<this shop.Page, kotlin.Unit>", "suspend Page.() -> Unit"),
        ("kotlin.coroutines.SuspendFunction1<T, R>?", "(suspend (T) -> R)?"),
        ("java.util.List<? extends java.lang.Integer>", "List<out Int>"),
        ("java.lang.Class<?>", "Class<*>"),
        ("java.lang.Iterable<? extends ?>", "Iterable<*>"),
        ("kotlin.Unit", ""),
        ("void", ""),
        ("Object", "Any"),
        ("java.util.function.Function<Order, java.lang.Long>", "Function<Order, Long>"),
    ] {
        assert_eq!(shown_in_kotlin(written), shown, "{written}");
    }
}
