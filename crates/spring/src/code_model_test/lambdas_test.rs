//! Lambdas: their parameters, what they return, what `this` is in them.

use super::{follow_all, followed_in, kotlin};
use crate::code_model::*;

#[test]
fn java_loop_and_lambda_variables_are_what_the_collection_holds() {
    let shop = "import java.util.stream.Stream;\nclass Shop {\n    List<Shop> shops;\n    Map<String, ? extends Color> colors;\n    Shop[] all;\n    Color color;\n    Optional<Shop> next() { return null; }\n    Stream<Shop> stream() { return null; }\n    enum Color { RED }\n    void run(Object any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("for (var x : shops) { x.y; }", Some("Shop")),
        ("for (var x : all) { x.y; }", Some("Shop")),
        ("for (var x : colors.values()) { x.y; }", Some("Shop.Color")),
        ("for (var x : colors.entrySet()) { x.getValue().y; }", Some("Shop.Color")),
        ("for (Color x : any) { x.y; }", Some("Shop.Color")),
        ("shops.forEach(x -> x.y);", Some("Shop")),
        ("shops.forEach((Color x) -> x.y);", Some("Shop.Color")),
        ("shops.forEach((var x) -> x.y);", Some("Shop")),
        ("shops.stream().filter(x -> true).map(x -> x.color.y);", Some("Shop.Color")),
        ("shops.sort((a, b) -> b.y);", Some("Shop")),
        ("colors.forEach((name, x) -> { x.y; });", Some("Shop.Color")),
        ("next().ifPresent(x -> x.y);", Some("Shop")),
        ("next().map(a -> { a.shops.forEach(x -> x.color.y); });", Some("Shop.Color")),
        ("stream().findFirst().get().y;", Some("Shop")),
        ("run(x -> x.y);", None),
        ("Callback x = color -> color.y;", None),
        ("shops.get(0).y;", Some("Shop")),
        ("all[0].y;", Some("Shop")),
        ("var x = all[0]; x.color.y;", Some("Shop.Color")),
        ("var x = new ArrayList<Shop>(); x.get(0).y;", Some("Shop")),
        ("((List<Shop>) any).get(0).y;", Some("Shop")),
    ] {
        assert_eq!(followed_in(JAVA, shop, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn kotlin_loop_and_lambda_variables_are_what_the_collection_holds() {
    let shop = "class Shop(val shops: List<Shop>?, val colors: Map<String, Color>, val color: Color) {\n    enum class Color { RED }\n    val later by lazy {\n        val other = shops\n        other\n    }\n    val given get() = color\n    val block: Shop\n        get() { return this }\n    val made by lazy { mutableListOf<Shop>() }\n    fun run(any: Any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("for (x in shops) { x.y }", Some("Shop")),
        ("for (x: Color in any) { x.y }", Some("Shop.Color")),
        ("for ((a, x) in colors) { x.y }", Some("Shop.Color")),
        ("for (shops in shops.first().shops) { shops.y }", Some("Shop")),
        ("shops?.forEach { it.y }", Some("Shop")),
        ("shops.forEach { x -> x.y }", Some("Shop")),
        ("shops.map({ x -> x.y })", Some("Shop")),
        ("shops.map { x: Color -> x.y }", Some("Shop.Color")),
        ("shops.filter { true }.sortedBy { it.color.y }", Some("Shop.Color")),
        ("shops.fold(1) { a, x -> x.y }", Some("Shop")),
        ("shops.fold(1) { a, x -> a.y }", None),
        ("shops.forEachIndexed { i, x -> x.y }", Some("Shop")),
        ("colors.forEach { (a, x) -> x.y }", Some("Shop.Color")),
        ("colors.forEach { it.value.y }", Some("Shop.Color")),
        ("color.let { it.y }", Some("Shop.Color")),
        ("shops.forEach { run { it.y } }", Some("Shop")),
        ("shops.forEach { other { it.y } }", None),
        ("shops.forEach { val x = it.color\n x.y }", Some("Shop.Color")),
        ("shops.forEach { colors.values.forEach { it.y } }", Some("Shop.Color")),
        ("shops[0].y", Some("Shop")),
        ("colors[\"a]\"]!!.y", Some("Shop.Color")),
        ("later.first().y", Some("Shop")),
        ("given.y", Some("Shop.Color")),
        ("made.first().y", Some("Shop")),
        ("val x = ArrayList<Shop>(1)\n        x.first().y", Some("Shop")),
        ("val x = mutableListOf<Shop>()\n        x.first().y", Some("Shop")),
        ("val (a, x) = Shop(null, any, any)\n        x.values.first().y", Some("Shop.Color")),
    ] {
        assert_eq!(followed_in(KOTLIN, shop, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn a_java_chain_goes_on_with_what_a_lambda_returns() {
    let shop = "import java.util.stream.Stream;\nclass Shop {\n    List<Shop> shops;\n    Map<String, Color> colors;\n    Color color;\n    Optional<Shop> next() { return null; }\n    Color toColor(Shop shop) { return null; }\n    static Color of(Shop shop) { return null; }\n    enum Color { RED;\n        Shop owner;\n    }\n    record Painted(Shop shop) { }\n    void run(Object any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("shops.stream().map(a->a.color).findFirst().get().y;", Some("Shop.Color")),
        ("shops.stream().map(a->{return\ta.color;}).toList().get(0).y;", Some("Shop.Color")),
        ("shops.stream().map(Shop::next).y;", Some("Stream<Optional<Shop>>")),
        ("shops.stream().map(Shop::next).flatMap(Optional::stream).y;", Some("Stream<?>")),
        ("shops.stream().map(this::toColor).findFirst().get().y;", Some("Shop.Color")),
        ("shops.stream().map(Shop::of).findFirst().get().y;", Some("Shop.Color")),
        ("shops.stream().map(Painted::new).findFirst().get().shop().y;", Some("Shop")),
        ("shops.stream().map(a->new\tPainted(a)).findFirst().get().y;", Some("Shop.Painted")),
        ("shops.stream().flatMap(a->a.shops.stream()).findFirst().get().y;", Some("Shop")),
        ("shops.stream().map(a->a.color).filter(x -> x.y);", Some("Shop.Color")),
        ("shops.stream().map(a->a.color).map(b->b.owner).findAny().get().y;", Some("Shop")),
        ("next().map(a->a.color).get().y;", Some("Shop.Color")),
        ("next().map(a->\"a\").get().y;", Some("String")),
        ("next().map(a->1).y;", Some("Optional<java.lang.Integer>")),
        ("shops.stream().map(any).findFirst().get().y;", None),
        ("shops.stream().map(a->a.color).collect(Collectors.toList()).get(0).y;", Some("Shop.Color")),
        ("shops.stream().collect(Collectors.toSet()).y;", Some("Set<Shop>")),
        ("shops.stream().collect(Collectors.groupingBy(a->a.color)).y;", Some("Map<Shop.Color, List<Shop>>")),
        ("shops.stream().collect(Collectors.groupingBy(x -> x.color.y));", Some("Shop.Color")),
        ("shops.stream().collect(Collectors.toMap(a->a.color,Function.identity())).y;", Some("Map<Shop.Color, Shop>")),
        ("shops.stream().collect(Collectors.toMap(a->1,a->a.color)).y;", Some("Map<java.lang.Integer, Shop.Color>")),
        ("shops.stream().collect(Collectors.joining()).y;", Some("String")),
        ("shops.stream().collect(Collectors.groupingBy(a->a.color, Collectors.toSet())).y;", Some("Map<Shop.Color, Set<Shop>>")),
        ("shops.stream().collect(Collectors.groupingBy(a->1, Collectors.mapping(a->a.color, Collectors.toList()))).y;", Some("Map<java.lang.Integer, List<Shop.Color>>")),
        ("shops.stream().collect(Collectors.groupingBy(a->a.color, Collectors.counting())).y;", Some("Map<Shop.Color, java.lang.Long>")),
        ("shops.stream().collect(Collectors.filtering(a->true, Collectors.toSet())).y;", Some("Set<Shop>")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.toList(), Collections::unmodifiableList)).y;", Some("List<Shop>")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.toList(), List::copyOf)).y;", Some("List<Shop>")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.toList(), x -> x.y));", Some("List<Shop>")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.toList(), a -> a.get(0))).y;", Some("Shop")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.toList(), Painted::new)).y;", Some("Shop.Painted")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.maxBy(any), Optional::get)).y;", Some("Shop")),
        ("shops.stream().collect(Collectors.groupingBy(a->a.color, Collectors.collectingAndThen(Collectors.toSet(), x -> x.y)));", Some("Set<Shop>")),
        ("shops.stream().collect(Collectors.mapping(a->a.color, Collectors.collectingAndThen(Collectors.toList(), x -> x.y)));", Some("List<Shop.Color>")),
        ("shops.stream().collect(Collectors.mapping(a->a.color, Collectors.groupingBy(x -> x.y)));", Some("Shop.Color")),
        ("shops.stream().collect(Collectors.teeing(Collectors.counting(), Collectors.toList(), (n, x) -> x.y));", Some("List<Shop>")),
        ("shops.stream().collect(Collectors.teeing(Collectors.counting(), Collectors.toList(), (n, a) -> a.get(0))).y;", Some("Shop")),
        ("shops.stream().collect(Collectors.teeing(a, b, c)).y;", None),
        ("shops.stream().map(a -> { if (x) { return null; } return a.color; }).findFirst().get().y;", Some("Shop.Color")),
        ("var x = switch (a) { case 1 -> next(); default -> throw new Error(); }; x.y;", Some("Optional<Shop>")),
        ("Shop[] all = null; all.clone()[0].y;", Some("Shop")),
        ("var x = shops.stream().map(a -> a.color).toList(); x.get(0).y;", Some("Shop.Color")),
    ] {
        assert_eq!(followed_in(JAVA, shop, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn a_kotlin_chain_goes_on_with_what_a_lambda_returns() {
    let shop = "class Shop(val shops: List<Shop>?, val color: Color) {\n    enum class Color { RED }\n    class Painted(val shop: Shop)\n    val palette = shops.map { it.color }\n    fun toColor(shop: Shop): Color = shop.color\n    fun go(any: Any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("shops.map{it.color}.first().y", Some("Shop.Color")),
        ("shops.map{a->a.color}.first().y", Some("Shop.Color")),
        ("shops.map{1;it.color}.first().y", Some("Shop.Color")),
        ("shops.map{Painted(it)}.first().shop.y", Some("Shop")),
        ("shops.map(Shop::color).first().y", Some("Shop.Color")),
        ("shops.map(::toColor).first().y", Some("Shop.Color")),
        ("shops.map(this::toColor).first().y", Some("Shop.Color")),
        ("shops.map(::Painted).first().shop.y", Some("Shop")),
        ("shops.map{it.color}.forEach { it.y }", Some("Shop.Color")),
        ("shops.map{it.color}[0].y", Some("Shop.Color")),
        ("shops.flatMap{it.shops}.first().y", Some("Shop")),
        ("shops.groupBy{it.color}.y", Some("Map<Shop.Color, List<Shop>>")),
        ("shops.associateWith{it.color}.values.first().y", Some("Shop.Color")),
        ("shops.map{}.first().y", None),
        ("palette.first().y", Some("Shop.Color")),
        // Whatever they are called on.
        ("any.let{color}.y", Some("Shop.Color")),
        ("\"a\".let{color}.y", Some("Shop.Color")),
        ("color.also{print(it)}.y", Some("Shop.Color")),
        ("color.takeIf{true}?.y", Some("Shop.Color")),
        ("shops.first().run{color}.y", Some("Shop.Color")),
        ("run{color}.y", Some("Shop.Color")),
        ("with(any){color}.y", Some("Shop.Color")),
        ("runBlocking{shops.first()}.color.y", Some("Shop.Color")),
        ("val x = shops.first().let { it.color }\n        x.y", Some("Shop.Color")),
    ] {
        assert_eq!(followed_in(KOTLIN, shop, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn this_in_a_kotlin_lambda_is_what_its_function_makes_it() {
    let shop = "class Shop(val color: Color, val next: Shop) {\n    class Color(val shade: Shade, val color: Shop)\n    class Shade\n    fun find(): Shop = next\n    fun go(any: Any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("color.apply { this.y }", Some("Shop.Color")),
        ("color.apply { this.shade.y }", Some("Shop.Shade")),
        ("color.apply { shade.y }", Some("Shop.Shade")),
        ("color.run { shade.y }", Some("Shop.Shade")),
        ("with(color) { shade.y }", Some("Shop.Shade")),
        ("with(next.color) { shade.y }", Some("Shop.Shade")),
        ("Color(any, any).apply { this.y }", Some("Shop.Color")),
        ("color.apply { any.forEach { shade.y } }", Some("Shop.Shade")),
        ("color.apply { shade.apply { this.y } }", Some("Shop.Shade")),
        ("color.apply { find().y }", Some("Shop")),
        ("color.apply { this@Shop.y }", Some("Shop")),
        ("color.also { this.y }", Some("Shop")),
        ("run { this.y }", Some("Shop")),
        ("any.map { it }.apply { find().y }", Some("Shop")),
        ("color.run{shade}.y", Some("Shop.Shade")),
        ("with(color){shade}.y", Some("Shop.Shade")),
        ("val x = object : Any() {\n fun a() { this.y }\n }", Some("object_literal")),
    ] {
        let found = followed_in(KOTLIN, shop, body);
        assert_eq!(found.as_deref().map(|found| found.split('@').next().unwrap()), expected, "{body}");
    }
}

/// What the function that a lambda is given to makes of `this`, and what a name
/// written alone is a member of there.
#[test]
fn this_in_a_kotlin_lambda_is_what_the_projects_function_gives_it() {
    let shop = "class Shop(val color: Color, val box: Box<Color>) {\n    class Color(val shade: Shade)\n    class Shade {\n        val dark = Shop()\n        fun tone(by: Color.() -> Unit) { }\n    }\n    class Box<T> {\n        fun open(by: T.(Int) -> Unit) { }\n        fun <R> make(first: R, by: (R.() -> Unit)?) { }\n        suspend fun wait(by: suspend T.() -> Unit) { }\n    }\n    fun paint(by: Shade.() -> Unit) { }\n    fun plain(by: (Shade) -> Unit) { }\n    fun paint(name: String, by: Color.() -> Unit) { }\n    fun find(): Shop = this\n    fun go() {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("paint { this.y }", Some("Shop.Shade")),
        ("paint { this.dark.y }", Some("Shop")),
        ("paint { dark.y }", Some("Shop")),
        ("paint(\"a\") { this.y }", Some("Shop.Color")),
        ("paint(\"a\") { shade.y }", Some("Shop.Shade")),
        ("paint({ this.y })", Some("Shop.Shade")),
        ("paint { find().y }", Some("Shop")),
        ("plain { this.y }", Some("Shop")),
        ("plain { find().y }", Some("Shop")),
        ("unknown { this.y }", Some("Shop")),
        ("unknown { color.y }", Some("Shop.Color")),
        ("box.open { this.y }", Some("Shop.Color")),
        ("box.open { n -> shade.y }", Some("Shop.Shade")),
        ("box.wait { this.y }", Some("Shop.Color")),
        ("box.make<Shade>(any) { this.y }", Some("Shop.Shade")),
        // One in another.
        ("paint { tone { this.y } }", Some("Shop.Color")),
        ("paint { tone { shade.y } }", Some("Shop.Shade")),
        ("paint { tone { dark.y } }", Some("Shop")),
        ("paint { plain { this.y } }", Some("Shop.Shade")),
        ("paint { listOf(1).forEach { dark.y } }", Some("Shop")),
        ("paint { color.apply { this.y } }", Some("Shop.Color")),
        ("paint { this@Shop.y }", Some("Shop")),
        // From an object made in place, and what is around it.
        ("val x = object : Any() {\n fun a() { paint { find().y } }\n }", Some("Shop")),
        ("paint {\n val x = object : Any() {\n fun a() { dark.y }\n }\n }", Some("Shop")),
        ("paint {\n val x = object : Any() {\n fun a() { this.dark.y }\n }\n }", None),
    ] {
        let found = followed_in(KOTLIN, shop, body);
        assert_eq!(found.as_deref(), expected, "{body}");
    }
}

/// `http { }` calls the `invoke` of a value, unless a function has its name.
#[test]
fn a_value_called_with_a_lambda_is_invoked() {
    let shop = "class Shop(val http: Http) {\n    class Http {\n        operator fun invoke(by: Dsl.() -> Unit) { }\n    }\n    class Dsl(val color: Color) {\n        fun both(by: Dsl.() -> Unit) { }\n    }\n    class Color(val shade: Shade)\n    class Shade\n    fun both(by: Color.() -> Unit) { }\n    fun go(own: Http, both: Http, any: Any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("http { this.y }", Some("Shop.Dsl")),
        ("own { color.y }", Some("Shop.Color")),
        ("own { color.shade.y }", Some("Shop.Shade")),
        ("val it = own\n it { this.y }", Some("Shop.Dsl")),
        ("both { this.y }", Some("Shop.Color")),
        ("own { both { this.y } }", Some("Shop.Dsl")),
        ("any { this.y }", Some("Shop")),
    ] {
        assert_eq!(followed_in(KOTLIN, shop, body).as_deref(), expected, "{body}");
    }
}

/// `this@label` is what it is in the lambda given to that function.
#[test]
fn this_with_a_label_is_what_it_is_there() {
    let shop = "class Shop(val color: Color) {\n    class Color(val shade: Shade)\n    class Shade\n    fun paint(by: Color.() -> Unit) { }\n    fun dark(by: Shade.() -> Unit) { }\n    fun Shade.mix() { BODY }\n}\n";
    for (body, expected) in [
        ("paint { dark { this@paint.y } }", Some("Shop.Color")),
        ("paint { dark { this@paint.shade.y } }", Some("Shop.Shade")),
        ("paint { dark { this@dark.y } }", Some("Shop.Shade")),
        ("paint { color.apply { this@mix.y } }", Some("Shop.Shade")),
        ("color.apply { dark { this@apply.y } }", Some("Shop.Color")),
        ("paint outer@{ dark { this@outer.y } }", Some("Shop.Color")),
        ("paint { this@Shop.color.y }", Some("Shop.Color")),
    ] {
        assert_eq!(followed_in(KOTLIN, shop, body).as_deref(), expected, "{body}");
    }
}

/// `size` in `with(box) { size }` is the box's, though the type around has one.
#[test]
fn a_property_of_a_lambdas_this_comes_before_one_of_the_type_around() {
    let shop = "class Shop(val color: Color, val box: Box) {\n    val size = Color()\n    class Box(val size: Shade) { fun edit(by: Shade.() -> Unit) { } }\n    class Color\n    class Shade\n    fun enter(by: Box.() -> Unit) { }\n    fun plain(by: () -> Unit) { }\n    fun Box.shown() { SHOWN }\n    fun go(own: Color) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("size.y", "Shop.Color"),
        ("with(box) { size.y }", "Shop.Shade"),
        ("enter { size.y }", "Shop.Shade"),
        ("enter { color.y }", "Shop.Color"),
        ("enter { edit { size.y } }", "Shop.Shade"),
        ("plain { size.y }", "Shop.Color"),
        ("val size = own\n enter { size.y }", "Shop.Color"),
    ] {
        assert_eq!(followed_in(KOTLIN, shop, body).as_deref(), Some(expected), "{body}");
    }
    assert_eq!(followed_in(KOTLIN, &shop.replace("BODY", "").replace("SHOWN", "BODY"), "size.y").as_deref(), Some("Shop.Shade"));
}

/// Each function is one of what the lambda around it makes `this`.
#[test]
fn a_lambda_deep_in_others_is_told() {
    let shop = "class Shop {\n    class A { fun b(by: B.() -> Unit) { } }\n    class B { fun a(by: A.() -> Unit) { } }\n    fun a(by: A.() -> Unit) { }\n    fun go() { BODY }\n}\n";
    let body = format!("{}this.y{}", "a { b { ".repeat(10), " } }".repeat(10));
    assert_eq!(followed_in(KOTLIN, shop, &body).as_deref(), Some("Shop.B"));
}

/// Each may be given to a function of any of those around it.
#[test]
fn many_lambdas_in_each_other_are_given_up() {
    for (open, name) in [("a { ", "color"), ("a.b { ", "color"), ("a(1) { ", "this")] {
        let source = format!("class Shop(val color: Color) {{\n    fun run() {{ {}{name}.y{} }}\n}}\nclass Color\n", open.repeat(40), " }".repeat(40));
        let started = std::time::Instant::now();
        let tree = kotlin(&source);
        let found = receiver_type(KOTLIN, &tree, &source, source.rfind(".y").unwrap(), name).expect("the type around is one of them");
        let count = found.clone().each().len();
        assert!(count <= 64, "{open} {count}");
        assert!(started.elapsed().as_secs() < 5, "{open} {:?}", started.elapsed());
        let expected = if name == "this" { "Shop" } else { "Color" };
        assert_eq!(follow_all(KOTLIN, &tree, &source, found).map(|found| found.type_name).as_deref(), Some(expected), "{open}");
    }
}

/// A lambda's value is read again for each one after it.
#[test]
fn a_long_chain_of_lambdas_is_given_up() {
    let source = format!("class Shop(val shops: List<Shop>) {{\n    val a = shops{}.y\n}}\n", ".map{it.shops.first()}".repeat(40));
    let byte = source.rfind(".y").unwrap();
    let started = std::time::Instant::now();
    receiver_type(KOTLIN, &kotlin(&source), &source, byte, "");
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}
