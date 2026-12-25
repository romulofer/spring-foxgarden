#[path = "code_model_test/java_test.rs"]
mod java_test;
#[path = "code_model_test/kotlin_test.rs"]
mod kotlin_test;
#[path = "code_model_test/lambdas_test.rs"]
mod lambdas_test;
#[path = "code_model_test/library_names_test.rs"]
mod library_names_test;

use std::cell::RefCell;
use std::collections::HashMap;

use super::*;
use crate::receiver_chain::is_identifier_char;

use crate::library_types::call;

use kotlin_test::{kotlin_receiver, kotlin_this_members};

fn parse(language: tree_sitter::Language, source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

fn java(source: &str) -> Tree {
    parse(tree_sitter_java::LANGUAGE.into(), source)
}

fn kotlin(source: &str) -> Tree {
    parse(crate::kotlin_grammar::LANGUAGE.into(), source)
}

fn parsed(language_id: &str, source: &str) -> Tree {
    if language_id == JAVA { java(source) } else { kotlin(source) }
}

fn names(members: &[TypeMember]) -> Vec<&str> {
    members.iter().map(|m| m.name.as_str()).collect()
}

const JAVA_CLASS: &str = "class Foo extends Base {\n    private int x;\n    private static final int MAX = 1;\n    private void helper() {\n    }\n    public final void locked() {\n    }\n    public String run(int times) {\n        return null;\n    }\n}\n";

#[test]
fn java_receivers_resolve_this_super_and_variables() {
    let source = "class Foo extends Base {\n    private Bar bar;\n    void go(Baz baz) {\n        int here = 0;\n    }\n}\n";
    let tree = java(source);
    let byte = source.find("int here").unwrap();

    let this = receiver_type(JAVA, &tree, source, byte, "this").unwrap();
    assert_eq!((this.type_name.as_str(), this.view, this.in_this_file), ("Foo", MemberView::Inside, true));

    let sup = receiver_type(JAVA, &tree, source, byte, "super").unwrap();
    assert_eq!((sup.type_name.as_str(), sup.view, sup.in_this_file), ("Base", MemberView::Inherited, false));

    let field = receiver_type(JAVA, &tree, source, byte, "bar").unwrap();
    assert_eq!((field.type_name.as_str(), field.view), ("Bar", MemberView::Outside));

    let param = receiver_type(JAVA, &tree, source, byte, "baz").unwrap();
    assert_eq!(param.type_name, "Baz");

    // No variable, so a member `Foo` may inherit.
    let unknown = receiver_type(JAVA, &tree, source, byte, "nowhere").unwrap();
    assert_eq!((unknown.type_name.as_str(), unknown.steps.len()), ("Foo", 1));
    assert_eq!(member_type(JAVA, &tree, source, "Foo", &unknown.steps[0]), None);
}

#[test]
fn super_without_a_supertype_is_object() {
    let source = "class Foo {\n    void go() {\n    }\n}\n";
    let tree = java(source);
    let byte = source.find("go").unwrap();
    let object = receiver_type(JAVA, &tree, source, byte, "super").unwrap();
    assert_eq!((object.library_names, object.view), (vec!["java.lang.Object".to_string()], MemberView::Inherited));
}

#[test]
fn enclosing_type_names_where_generated_code_goes() {
    let source = "class Foo {\n    void run() {\n    }\n}\n";
    let tree = java(source);
    let declaration = enclosing_type(JAVA, &tree, source, source.find("run").unwrap()).unwrap();
    assert_eq!(declaration.name, "Foo");
    let byte = declaration.insertion_byte.unwrap();
    assert_eq!(&source[byte..byte + 1], "}");
}

#[test]
fn types_with_fields_are_javas_alone() {
    let source = "class Foo {\n    private int x;\n}\n";
    let tree = java(source);
    let types = types_with_fields(JAVA, &tree, source);
    assert_eq!(types.len(), 1);
    assert_eq!(types[0].declaration.name, "Foo");
    assert_eq!(names(&types[0].fields), ["x"]);

    let kotlin_source = "class Foo(val x: Int)\n";
    let tree = kotlin(kotlin_source);
    assert!(types_with_fields(KOTLIN, &tree, kotlin_source).is_empty());
}

#[test]
fn another_extensions_language_gets_no_answers() {
    let tree = java(JAVA_CLASS);
    assert_eq!(enclosing_type("python", &tree, JAVA_CLASS, 20), None);
    assert_eq!(supertype("python", &tree, JAVA_CLASS, "Foo"), None);
    assert!(type_members("python", &tree, JAVA_CLASS, "Foo", MemberView::Inside).is_empty());
    assert_eq!(receiver_type("python", &tree, JAVA_CLASS, 20, "this"), None);
    assert_eq!(receiver_type("python", &tree, JAVA_CLASS, 20, "Foo"), None);
}

/// What `written`, up to its last `.`, resolves to in this file, its members
/// followed: the type, the name its file goes by, the view, and whether it is
/// in this file. The members that are not in it stay on the type's name.
fn qualified(language_id: &str, source: &str, written: &str) -> Option<(String, String, MemberView, bool)> {
    let tree = if language_id == JAVA { java(source) } else { kotlin(source) };
    let byte = source.rfind(written).unwrap() + written.len() - 1;
    let receiver = written[..written.len() - 1].rsplit(|c: char| !is_identifier_char(c)).next().unwrap();
    let found = receiver_type(language_id, &tree, source, byte, receiver)?;
    let found = follow_all(language_id, &tree, source, found)?;
    Some((found.type_name, found.source_name, found.view, found.in_this_file))
}

/// `found` with its members followed.
fn follow_all(language_id: &str, tree: &Tree, source: &str, found: ReceiverType) -> Option<ReceiverType> {
    Followed { language_id, tree, source, functions: RefCell::default() }.follow(found)
}

/// Follows what is told as the editor does, in one source.
struct Followed<'a> {
    language_id: &'a str,
    tree: &'a Tree,
    source: &'a str,
    /// What `this` is in each function, asked for once.
    functions: RefCell<HashMap<usize, Option<ReceiverType>>>,
}

impl Followed<'_> {
    fn follow(&self, found: ReceiverType) -> Option<ReceiverType> {
        let mut all = found.each();
        let last = all.pop()?;
        // One that is not in this file is not known to have the members.
        let first = all.into_iter().filter_map(|found| self.follow_one(found)).find(|found| found.in_this_file);
        first.or_else(|| self.follow_one(last))
    }

    fn this_in(&self, at: usize) -> Option<ReceiverType> {
        if let Some(known) = self.functions.borrow().get(&at) {
            return known.clone();
        }
        self.functions.borrow_mut().insert(at, None);
        let told = this_in_function(self.language_id, self.tree, self.source, at).and_then(|this| self.follow(this));
        self.functions.borrow_mut().insert(at, told.clone());
        told
    }

    fn follow_one(&self, mut found: ReceiverType) -> Option<ReceiverType> {
        while !found.steps.is_empty() {
            let mut step = found.steps.remove(0);
            step.returns = step.returns.and_then(|returns| self.follow(*returns)).map(Box::new);
            let rest = std::mem::take(&mut found.steps);
            let member_type = |found: &ReceiverType| member_type(self.language_id, self.tree, self.source, &found.type_name, &step);
            if let StepKind::This { at } = step.kind {
                found = self.this_in(at)?;
            } else if let StepKind::LambdaParameter(parameter) = &step.kind {
                let told = member_type(&found).filter(|_| found.in_this_file);
                match told.and_then(|told| self.follow(told)) {
                    Some(told) => found = told,
                    None => found.steps = parameter.otherwise.clone()?,
                }
            } else if found.in_this_file {
                found = member_type(&found)?;
                if found.otherwise.is_some() {
                    found = self.follow(found)?;
                }
            } else {
                found.type_name = format!("{}.{}", found.type_name, step.name);
            }
            found.steps.extend(rest);
        }
        Some(found)
    }
}

/// The name of the type `written` resolves to.
fn followed(language_id: &str, source: &str, written: &str) -> Option<String> {
    qualified(language_id, source, written).map(|(name, ..)| name)
}

#[test]
fn a_nested_type_is_found_through_the_types_before_it() {
    let source = "class Shop {\n    int stock;\n    class Item { void run() { Order.Line.x; a.b.Order.Line.Kind.x; Shop.Item.x; Shop.this.x; Shop.item.x; } }\n}\n";
    let resolved = |written: &str| qualified(JAVA, source, written);
    let answer = |name: &str, file: &str, view, here| Some((name.to_string(), file.to_string(), view, here));
    assert_eq!(resolved("Order.Line."), answer("Order.Line", "Order", MemberView::StaticWithInherited, false));
    assert_eq!(resolved("a.b.Order.Line.Kind."), answer("Order.Line.Kind", "Order", MemberView::StaticWithInherited, false));
    assert_eq!(resolved("Shop.Item."), answer("Shop.Item", "Shop", MemberView::StaticWithInherited, true));
    assert_eq!(resolved("Shop.this."), answer("Shop", "Shop", MemberView::Inside, true));
    assert_eq!(resolved("Shop.item."), None);
}

#[test]
fn a_label_after_this_names_the_kotlin_type_around() {
    let source = "class Shop {\n    val stock = 1\n    inner class Item { fun run() { this@Shop.x; Shop.Item.x } }\n}\n";
    let shop = ("Shop".to_string(), "Shop".to_string(), MemberView::Inside, true);
    assert_eq!(qualified(KOTLIN, source, "this@Shop."), Some(shop));
    let item = ("Shop.Item".to_string(), "Shop".to_string(), MemberView::Static, true);
    assert_eq!(qualified(KOTLIN, source, "Shop.Item."), Some(item));
}

/// `Loading` is declared twice, once in each sealed type.
#[test]
fn this_in_a_kotlin_nested_type_is_that_very_one() {
    let source = "sealed class A {\n    object Loading : A() {\n        val first = 1\n    }\n}\nsealed class B {\n    object Loading : B() {\n        val second = 1\n        fun run() { inside }\n    }\n}\n";
    assert_eq!(kotlin_this_members(source, "inside"), ["second", "run"]);
}

#[test]
fn a_type_name_lists_the_types_declared_in_it() {
    let source = "sealed interface State {\n    object Loading : State\n    class Done(val v: Int) : State\n    interface Part\n    enum class Kind { A }\n    private class Hidden\n    companion object { val first = 1 }\n}\n";
    let tree = kotlin(source);
    let members = type_members(KOTLIN, &tree, source, "State", MemberView::Static);
    assert_eq!(names(&members), ["first", "Loading", "Done", "Part", "Kind"]);
    let types: Vec<&str> = members.iter().filter(|m| m.kind == MemberKind::Type).map(|m| m.type_text.as_str()).collect();
    assert_eq!(types, ["object", "class", "interface", "class"]);

    let source = "class Foo { static int n; static class Builder {} }\n";
    let tree = java(source);
    let members = type_members(JAVA, &tree, source, "Foo", MemberView::Static);
    assert_eq!(names(&members), ["n", "Builder"]);
    assert_eq!((members[1].kind, members[1].type_text.as_str()), (MemberKind::Type, "class"));
    assert_eq!(names(&type_members(JAVA, &tree, source, "Foo", MemberView::Inside)), ["n"]);
}

/// What a type hands down: everything but its `private` members, and an
/// interface's static methods.
#[test]
fn the_inherited_view_leaves_out_what_a_subtype_does_not_get() {
    let tree = java(JAVA_CLASS);
    let members = type_members(JAVA, &tree, JAVA_CLASS, "Foo", MemberView::Inherited);
    assert_eq!(names(&members), ["locked", "run"]);

    let source = "class Base { static int n; static void of() {} }\ninterface I { int K = 1; static void of() {} void run(); }\n";
    let tree = java(source);
    assert_eq!(names(&type_members(JAVA, &tree, source, "Base", MemberView::Inherited)), ["n", "of"]);
    assert_eq!(names(&type_members(JAVA, &tree, source, "I", MemberView::Inherited)), ["K", "run"]);

    let source = "open class Base(private val a: Int, protected val b: Int) {\n    private fun hidden() {}\n    protected fun shown() {}\n}\n";
    let tree = kotlin(source);
    assert_eq!(names(&type_members(KOTLIN, &tree, source, "Base", MemberView::Inherited)), ["b", "shown"]);
}

#[test]
fn a_kotlin_enum_entry_extends_its_enum() {
    let source = "enum class Color {\n    RED {\n        fun only() { inside }\n    };\n\n    fun show() {}\n}\n";
    let expected = ("Color".to_string(), MemberView::Inherited, true);
    assert_eq!(kotlin_receiver(source, "inside", "super"), Some(expected));
}

const JAVA_CHAINS: &str = "import static com.example.Paint.MATTE;\nimport com.example.Crate.Lid;\nclass Shop {\n    enum Color { RED; Shade shade; }\n    static class Shade { Shop owner() { return null; } Shade[] all; }\n    Color color;\n    Lid lid;\n    Shade find(int id) { return null; }\n    Color find(int id, String name) { return null; }\n    Shade mix(int a) { return null; }\n    Color mix(String a) { return null; }\n    class Item {\n        Shop shop;\n        void run(Object any) {\n            RUN\n        }\n    }\n}\n";

#[test]
fn a_java_receiver_is_followed_through_its_members() {
    for (written, expected) in [
        ("shop.color.", Some("Shop.Color")),
        ("this.shop.color.shade.", Some("Shop.Shade")),
        ("Color.RED.", Some("Shop.Color")),
        ("Shop.Color.RED.shade.owner().", Some("Shop")),
        ("Shop.this.color.", Some("Shop.Color")),
        ("shop.find(1).", Some("Shop.Shade")),
        ("shop.find(1, \"a\").", Some("Shop.Color")),
        ("shop.find().", None),
        ("shop.mix(1).", None),
        ("shop.color().", None),
        // No file is called that.
        ("shop.color.shade.all.", Some("Array<Shop.Shade>")),
        ("shop.nothing.", None),
        ("new Shop().color.", Some("Shop.Color")),
        ("new com.example.Shop.Shade().owner().", Some("Shop")),
        ("((Shop) any).color.", Some("Shop.Color")),
        ("(any).", Some("Object")),
        ("(shop.color).shade.", Some("Shop.Shade")),
    ] {
        let source = JAVA_CHAINS.replace("RUN", &format!("{written}x;"));
        assert_eq!(followed(JAVA, &source, written).as_deref(), expected, "{written}");
    }
}

/// The types are in other files, so the steps are left to whoever reads those.
#[test]
fn what_is_imported_by_its_own_name_is_looked_for_in_the_outer_types_file() {
    let source = JAVA_CHAINS.replace("RUN", "shop.lid.x; Lid.OPEN.x; MATTE.x;");
    let (name, file, view, here) = qualified(JAVA, &source, "shop.lid.").unwrap();
    assert_eq!((name.as_str(), file.as_str(), view, here), ("Crate.Lid", "Crate", MemberView::Outside, false));
    assert_eq!(followed(JAVA, &source, "Lid.OPEN.").as_deref(), Some("Crate.Lid.OPEN"));
    assert_eq!(followed(JAVA, &source, "MATTE.").as_deref(), Some("Paint.MATTE"));
}

#[test]
fn a_kotlin_receiver_is_followed_through_its_members() {
    let source = "class Shop(val color: Color?) {\n    enum class Color {\n        RED;\n        val shade = Shade()\n    }\n    class Shade {\n        fun owner(): Shop = TODO()\n    }\n    object Main {\n        val shop = Shop(null)\n    }\n    val unknown = compute()\n    fun find(id: Int): Shade? = null\n    companion object { val first = Shade() }\n}\nclass Item(val shop: Shop) {\n    fun run(any: Any) {\n        RUN\n    }\n}\n";
    for (written, expected) in [
        ("shop.color?.", Some("Shop.Color")),
        ("shop.color!!.shade.", Some("Shop.Shade")),
        ("Shop.Color.RED.", Some("Shop.Color")),
        ("Shop.Main.shop.", Some("Shop")),
        ("Shop.first.owner().", Some("Shop")),
        ("this.shop.find(1)?.", Some("Shop.Shade")),
        ("this@Item.shop.", Some("Shop")),
        ("Shop(null).color.", Some("Shop.Color")),
        ("Shop.Shade().", Some("Shop.Shade")),
        ("(any as Shop).color.", Some("Shop.Color")),
        ("shop.unknown.", None),
        ("run(1).", Some("Unit")),
    ] {
        let source = source.replace("RUN", &format!("{written}x"));
        assert_eq!(followed(KOTLIN, &source, written).as_deref(), expected, "{written}");
    }
}

/// Each type's own `Builder`, not the first one of the file.
#[test]
fn a_members_type_is_the_one_nearest_to_it() {
    let source = "class Order {\n    static class Builder { }\n    static class Line {\n        static class Builder { }\n        static Builder start() { return null; }\n    }\n    static Builder start() { return null; }\n    void run() { Order.start().x; Line.start().x; }\n}\n";
    assert_eq!(followed(JAVA, source, "Order.start().").as_deref(), Some("Order.Builder"));
    assert_eq!(followed(JAVA, source, "Line.start().").as_deref(), Some("Order.Line.Builder"));
}

/// It may be one a supertype hands down.
#[test]
fn a_name_the_file_does_not_declare_is_a_member_of_this() {
    let source = "class Shop extends Base {\n    void run() { stock.count().x; }\n}\n";
    let tree = java(source);
    let found = receiver_type(JAVA, &tree, source, source.find(".x").unwrap(), "").unwrap();
    assert_eq!((found.type_name.as_str(), found.view), ("Shop", MemberView::Inside));
    let steps: Vec<_> = found.steps.iter().map(|step| (step.name.as_str(), step.arguments)).collect();
    assert_eq!(steps, [("stock", None), ("count", Some(0))]);
}

#[test]
fn a_java_variable_without_a_type_has_its_values() {
    let shop = "class Shop {\n    Color color;\n    Shop next;\n    Shop find(int id) { return null; }\n    enum Color { RED }\n    void run(Object any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("var x = find(1); x.y;", Some("Shop")),
        ("var x = this.next.color; x.y;", Some("Shop.Color")),
        ("var a = next; var x = a.find(2); x.color.y;", Some("Shop.Color")),
        ("var x = (Shop) any; x.y;", Some("Shop")),
        ("var next = next.color; next.y;", Some("Shop.Color")),
        ("var x = Color.RED; x.y;", Some("Shop.Color")),
        ("var x = 1 + find(1); x.y;", None),
        ("var x = \"a\"; x.y;", Some("String")),
        ("var x = 1 + \"a\"; x.y;", Some("String")),
        ("var x = 2L; x.y;", Some("long")),
        ("var x = !any; x.y;", Some("boolean")),
        ("var x = Shop.class; x.y;", Some("Class<Shop>")),
        ("var x = new Shop[3]; x.y;", Some("Array<Shop>")),
        ("var x = new Shop[3][]; x.y;", Some("Array<Array<Shop>>")),
        ("var x = any == null ? null : next; x.y;", Some("Shop")),
        ("var x = any == null ? this.next : next; x.y;", None),
        ("var x = any == null ? next : color; x.y;", None),
        ("var x = x.next; x.y;", None),
        ("for (var x : any) { x.y; }", Some("Object.iterator.next")),
    ] {
        let source = shop.replace("BODY", body);
        let written = &body[body[..body.find(".y").unwrap()].rfind(' ').unwrap() + 1..body.find(".y").unwrap() + 1];
        assert_eq!(followed(JAVA, &source, written).as_deref(), expected, "{body}");
    }
}

#[test]
fn java_patterns_resources_and_catches_declare_variables() {
    for (body, expected) in [
        ("if (any instanceof Shop x) { x.y; }", "Shop"),
        ("if (any instanceof final Shop x && x.y) { }", "Shop"),
        ("switch (any) { case Shop x -> x.y; }", "Shop"),
        ("if (any instanceof Pair(Shop x, int b)) { x.y; }", "Shop"),
        ("try (Shop x = open()) { x.y; }", "Shop"),
        ("try (var x = new Shop()) { x.y; }", "Shop"),
        ("try { } catch (Other x) { } catch (final Shop x) { x.y; }", "Shop"),
    ] {
        let source = format!("class Shop {{\n    void run(Object any) {{\n        {body}\n    }}\n}}\n");
        let byte = source.find(".y").unwrap();
        let found = receiver_type(JAVA, &java(&source), &source, byte, "x").unwrap();
        assert_eq!((found.type_name.as_str(), found.steps.len()), (expected, 0), "{body}");
    }
}

#[test]
fn a_kotlin_variable_without_a_type_has_its_values() {
    let shop = "class Shop(val color: Color?) {\n    enum class Color { RED }\n    val own = color\n    val loop = pool\n    val pool = loop\n    val sum = 1 + 2\n    fun find(id: Int): Shop? = null\n    fun first() = find(1)\n    fun run(any: Any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("val x = find(1)\n        x.y", Some("Shop")),
        ("val x = find(1) ?: return\n        x.y", Some("Shop")),
        ("val x = find(1)!!\n        x.color.y", Some("Shop.Color")),
        ("val x = any as Shop\n        x.y", Some("Shop")),
        ("val x = Shop(null).own\n        x.y", Some("Shop.Color")),
        ("this.first().own.y", Some("Shop.Color")),
        ("val own = own\n        own.y", Some("Shop.Color")),
        ("loop.y", None),
        ("sum.y", Some("Int.plus")),
        ("val x = 1 + 2\n        x.y", Some("Int.plus")),
        ("val x = any == 2\n        x.y", Some("Boolean")),
        ("val x = any is Shop\n        x.y", Some("Boolean")),
        ("val x = Shop::class.java\n        x.y", Some("Class<Shop>")),
        ("val x = Shop::class\n        x.y", Some("KClass<Shop>")),
        ("val x = if (any == 1) find(1) else null\n        x.y", Some("Shop")),
        ("val x = if (any == 1) { run(2); color } else { color }\n        x.y", Some("Shop.Color")),
        ("val x = if (any == 1) color else this\n        x.y", None),
    ] {
        let source = shop.replace("BODY", body);
        let end = body.find(".y").unwrap();
        let start = body[..end].rfind(char::is_whitespace).map_or(0, |blank| blank + 1);
        assert_eq!(followed(KOTLIN, &source, &body[start..=end]).as_deref(), expected, "{body}");
    }
}

/// What `body`, put in place of `BODY`, has before its `.y`.
fn followed_in(language_id: &str, source: &str, body: &str) -> Option<String> {
    let end = body.find(".y").unwrap();
    let start = body[..end].rfind(|c: char| c.is_whitespace() || "({".contains(c)).map_or(0, |blank| blank + 1);
    followed(language_id, &source.replace("BODY", body), &body[start..=end])
}

/// The repository itself declares neither.
#[test]
fn a_repository_gives_the_entity_it_is_written_with() {
    let import = "import org.springframework.data.jpa.repository.JpaRepository;\n";
    let step = |name: &str| MemberStep { arguments: Some(1), ..call(name) };
    let java_source = format!("{import}interface Orders extends JpaRepository<Order, Long> {{ }}\n");
    let kotlin_source = format!("{import}interface Orders : Named, JpaRepository<Order, Long>\n");
    for (language_id, source, tree) in
        [(JAVA, &java_source, java(&java_source)), (KOTLIN, &kotlin_source, kotlin(&kotlin_source))]
    {
        let found = |name| member_type(language_id, &tree, source, "Orders", &step(name)).map(|found| found.type_name);
        assert_eq!(found("findById").as_deref(), Some("Optional<Order>"));
        assert_eq!(found("save").as_deref(), Some("Order"));
        assert_eq!(found("unknown"), None);
    }
}

/// `Order` of a project's own `List<Order>` is not told by its name.
#[test]
fn a_type_of_the_file_named_like_a_librarys_is_its_own() {
    let source = "class Shop {\n    List<Shop> shops;\n    static class List<T> { Shop owner; }\n    void run() {\n        BODY\n    }\n}\n";
    assert_eq!(followed_in(JAVA, source, "shops.y").as_deref(), Some("Shop.List<Shop>"));
    assert_eq!(followed_in(JAVA, source, "shops.owner.y").as_deref(), Some("Shop"));
    assert_eq!(followed_in(JAVA, source, "shops.get(0).y"), None);
}

#[test]
fn a_java_receiver_is_followed_through_what_lombok_adds() {
    let source = "import lombok.*;\nimport java.util.List;\nclass Shop {\n    List<Order> orders;\n    @Data @Builder static class Order { private Customer customer; @Singular private List<Line> lines; }\n    @Value static class Customer { Line first; }\n    static class Line { }\n    void run(Order order, Order.OrderBuilder builder) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("order.getCustomer().y", Some("Shop.Customer")),
        ("order.getCustomer().getFirst().y", Some("Shop.Line")),
        ("order.setCustomer(null).y", Some("void")),
        ("Order.builder().y", Some("Shop.Order.OrderBuilder")),
        ("new Order.OrderBuilder().y", Some("Shop.Order.OrderBuilder")),
        ("builder.y", Some("Shop.Order.OrderBuilder")),
        ("Order.builder().customer(null).line(null).y", Some("Shop.Order.OrderBuilder")),
        ("Order.builder().customer(null).build().y", Some("Shop.Order")),
        ("Order.builder().build().getCustomer().y", Some("Shop.Customer")),
        ("orders.stream().map(Order::getCustomer).findFirst().get().y", Some("Shop.Customer")),
        ("orders.forEach(o -> o.getLines().get(0).y)", Some("Shop.Line")),
        ("val customer = order.getCustomer(); customer.y", Some("Shop.Customer")),
        ("for (val line : order.getLines()) { line.y }", Some("Shop.Line")),
        ("order.getNothing().y", None),
    ] {
        assert_eq!(followed_in(JAVA, source, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn a_java_receiver_is_followed_through_more_of_lombok() {
    let source = "import lombok.experimental.*;\nimport java.util.List;\nclass Shop {\n    @FieldNameConstants(asEnum = true) static class Order { @Delegate List<Line> lines; }\n    static class Line { }\n    static class Shape<S extends Shape<S>> { S shade() { return null; } Line line() { return null; } }\n    void run(Order order) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("order.get(0).y", Some("Shop.Line")),
        ("for (var line : order.lines) { line.y }", Some("Shop.Line")),
        ("Order.Fields.y", Some("Shop.Order.Fields")),
        ("Order.Fields.lines.y", Some("Shop.Order.Fields")),
        ("Order.Fields.valueOf(null).y", Some("Shop.Order.Fields")),
        ("Order.Other.y", None),
    ] {
        assert_eq!(followed_in(JAVA, source, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn a_method_that_returns_its_receiver_says_so() {
    let source = "import lombok.experimental.SuperBuilder;\n@SuperBuilder class A extends Base { int a; }\nclass Shape<T, S extends Shape<T, S>> { S shade() { return null; } T of() { return null; } Shape<T, S> plain() { return null; } }\n";
    let tree = java(source);
    let returns_itself = |type_name: &str, name: &str, arguments: usize| {
        let step = MemberStep { arguments: Some(arguments), ..call(name) };
        member_type(JAVA, &tree, source, type_name, &step).map(|found| found.is_the_receivers)
    };
    assert_eq!(returns_itself("A.ABuilder", "a", 1), Some(true));
    assert_eq!(returns_itself("A.ABuilder", "build", 0), Some(false));
    assert_eq!(returns_itself("Shape", "shade", 0), Some(true));
    assert_eq!(returns_itself("Shape", "of", 0), Some(false));
    assert_eq!(returns_itself("Shape", "plain", 0), Some(false));
}

#[test]
fn a_java_array_has_a_length() {
    let source = "class Shop { Shop[] shops; }\n";
    let members = type_members(JAVA, &java(source), source, "Array<Shop>", MemberView::Outside);
    let told: Vec<(&str, &str)> = members.iter().map(|member| (member.name.as_str(), member.type_text.as_str())).collect();
    assert_eq!(told, [("length", "int"), ("clone", "Shop[]")]);
}

#[test]
fn a_list_of_members_shows_types_without_their_packages() {
    use fg_extension::Extension;

    let source = "@lombok.extern.slf4j.Slf4j class Shop { java.util.List<java.time.LocalDate> days() { return null; } }\n";
    let told = |view| -> Vec<(String, String)> {
        let members = crate::SpringExtension.type_members(JAVA, JAVA, &java(source), source, "Shop", view).into_iter();
        members.map(|member| (member.name, member.type_text)).collect()
    };
    let named = |name: &str, type_text: &str| (name.to_string(), type_text.to_string());
    assert_eq!(told(MemberView::Inside), [named("log", "Logger"), named("days", "List<LocalDate>")]);
    assert_eq!(told(MemberView::Overridable), [named("days", "java.util.List<java.time.LocalDate>")]);
}
