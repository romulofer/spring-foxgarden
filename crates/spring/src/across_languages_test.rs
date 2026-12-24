use super::*;
use crate::lambda_names::lambda_names_test::as_written;

fn parse(language_id: &str, source: &str) -> Tree {
    let language = if language_id == JAVA { tree_sitter_java::LANGUAGE.into() } else { crate::kotlin_grammar::LANGUAGE.into() };
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

/// The members of a type of `source`, in `language_id`, as the other language
/// writes them: `getDay(): LocalDate`, `day: LocalDate`.
fn listed(language_id: &str, source: &str, type_name: &str, view: MemberView) -> Vec<String> {
    let reader = if language_id == JAVA { KOTLIN } else { JAVA };
    let members = type_members(reader, language_id, &parse(language_id, source), source, type_name, view).into_iter();
    members
        .map(|member| {
            let params: Vec<&str> = member.params.iter().map(|(type_, _)| type_.as_str()).collect();
            let call = if member.kind == MemberKind::Method { format!("({})", params.join(", ")) } else { String::new() };
            format!("{}{call}: {}", member.name, member.type_text)
        })
        .collect()
}

/// The type of the member `name` of a type of `source`, called with `arguments`
/// in a file of the other language.
fn told(language_id: &str, source: &str, type_name: &str, name: &str, arguments: Option<usize>) -> Option<String> {
    let reader = if language_id == JAVA { KOTLIN } else { JAVA };
    let step = MemberStep { arguments, ..call(name) };
    let found = member_type(reader, language_id, &parse(language_id, source), source, type_name, &step)?;
    Some(found.type_name)
}

const JAVA_ORDER: &str = "class Order {
    public static final int MAX = 3;
    public int[] sizes;
    private LocalDate day;
    private String secret;
    public LocalDate getDay() { return day; }
    public void setDay(LocalDate day) { }
    public boolean isPaid() { return true; }
    public Integer getCount(int from) { return 1; }
    public void getReady() { }
    public int[] getSizes() { return sizes; }
    public Object[] getParts() { return null; }
    public String toText(Object... args) { return null; }
    private String getHidden() { return null; }
    static Order getLast() { return null; }
    static class Line { }
}
";

#[test]
fn a_java_types_getters_are_properties_to_kotlin() {
    let properties = [
        "sizes: IntArray",
        "day: LocalDate",
        "setDay(LocalDate): ",
        "isPaid: Boolean",
        "getCount(Int): Int",
        "getReady(): ",
        "parts: Array<Any>",
        "toText(Any...): String",
    ];
    for view in [MemberView::Outside, MemberView::Inherited, MemberView::Inside] {
        assert_eq!(listed(JAVA, JAVA_ORDER, "Order", view), properties, "{view:?}");
    }
    assert_eq!(listed(JAVA, JAVA_ORDER, "Order", MemberView::Static), ["MAX: Int", "getLast(): Order", "Line: class"]);

    let members = type_members(KOTLIN, JAVA, &parse(JAVA, JAVA_ORDER), JAVA_ORDER, "Order", MemberView::Outside);
    let read_only = |name: &str| members.iter().find(|member| member.name == name).unwrap().read_only;
    assert!(!read_only("day") && read_only("isPaid"));
}

#[test]
fn kotlin_follows_a_java_types_members() {
    for (name, arguments, expected) in [
        ("day", None, Some("LocalDate")),
        ("getDay", Some(0), Some("LocalDate")),
        ("toText", Some(1), Some("String")),
        ("getLast", Some(0), Some("Order")),
        ("Line", None, Some("Order.Line")),
        ("Line", Some(0), Some("Order.Line")),
        // Nothing Kotlin can name.
        ("secret", None, None),
        ("hidden", None, None),
        ("last", None, None),
        ("getDay", None, None),
    ] {
        assert_eq!(told(JAVA, JAVA_ORDER, "Order", name, arguments).as_deref(), expected, "{name} {arguments:?}");
    }
    // A type that holds others is the same one to both.
    assert_eq!(told(JAVA, JAVA_ORDER, "List<Order>", "first", Some(0)).as_deref(), Some("Order"));
}

#[test]
fn a_java_record_enum_and_lombok_class_are_kotlins_too() {
    let record = "record Point(int x, List<Point> next) {\n    public int sum() { return 1; }\n}\n";
    assert_eq!(listed(JAVA, record, "Point", MemberView::Outside), ["x: Int", "next: List<Point>", "sum(): Int"]);
    assert_eq!(told(JAVA, record, "Point", "next", None).as_deref(), Some("List<Point>"));

    let status = "enum Status { NEW, DONE; }\n";
    assert_eq!(
        listed(JAVA, status, "Status", MemberView::Static),
        ["NEW: Status", "DONE: Status", "values(): Array<Status>", "valueOf(String): Status", "entries: EnumEntries<Status>"]
    );
    assert_eq!(told(JAVA, status, "Status", "DONE", None).as_deref(), Some("Status"));

    let lombok = "import lombok.*;\n@Data @Builder\nclass Shop {\n    private Order last;\n    private boolean open;\n}\n";
    let members = listed(JAVA, lombok, "Shop", MemberView::Outside);
    for member in ["last: Order", "isOpen: Boolean"] {
        assert!(members.iter().any(|listed| listed == member), "{member} in {members:?}");
    }
    assert_eq!(told(JAVA, lombok, "Shop", "last", None).as_deref(), Some("Order"));
    assert_eq!(listed(JAVA, lombok, "Shop.ShopBuilder", MemberView::Outside)[0], "last(Order): ShopBuilder");
}

const KOTLIN_ORDER: &str = "class Order(val id: Long, var day: LocalDate?, internal val code: String, private val secret: String, plain: Int) {
    var isPaid: Boolean = false
    val untyped = Shop()
    var total: Int = 0
        private set
    @JvmField val raw: IntArray = IntArray(1)
    val lines: MutableList<Int> = mutableListOf()
    val table: Array<Any>? = null
    val String.size2: Int get() = 1
    fun add(count: Int, note: String?): Unit { }
    fun Shop.extended() { }
    private fun hidden() { }
    suspend fun load(): Order = this
    class Line
    companion object {
        const val MAX = 3
        private const val HIDDEN = 3
        val shared: Order = Order()
        @JvmField val ROOT: Order = Order()
        @JvmStatic val last: Order = Order()
        @JvmStatic fun create(id: Long): Order = Order()
        fun other(): Order = Order()
    }
}
";

#[test]
fn a_kotlin_types_properties_are_getters_and_setters_to_java() {
    let members = [
        "getId(): long",
        "getDay(): LocalDate",
        "setDay(LocalDate): void",
        "isPaid(): boolean",
        "setPaid(boolean): void",
        "getUntyped(): Shop",
        "getTotal(): int",
        "raw: int[]",
        "getLines(): List<Integer>",
        "getTable(): Object[]",
        // They extend another type.
        "getSize2(String): int",
        "add(int, String): void",
        "extended(Shop): void",
        "load(Continuation<? super Order>): Object",
    ];
    for view in [MemberView::Outside, MemberView::Inherited, MemberView::Inside] {
        assert_eq!(listed(KOTLIN, KOTLIN_ORDER, "Order", view), members, "{view:?}");
    }
}

#[test]
fn what_java_has_by_a_kotlin_types_name_is_what_is_static_there() {
    assert_eq!(
        listed(KOTLIN, KOTLIN_ORDER, "Order", MemberView::Static),
        ["MAX: int", "ROOT: Order", "getLast(): Order", "create(long): Order", "Companion: Companion", "Line: class"]
    );
    let registry = "object Registry {\n    const val NAME = \"\"\n    @JvmStatic fun open() { }\n    val size: Int = 1\n    object Inner\n}\n";
    assert_eq!(
        listed(KOTLIN, registry, "Registry", MemberView::Static),
        ["NAME: String", "open(): void", "INSTANCE: Registry", "Inner: class"]
    );
    assert_eq!(listed(KOTLIN, registry, "Registry", MemberView::Outside), ["open(): void", "getSize(): int"]);
    let status = "enum class Status(val label: String) {\n    NEW(\"\"), DONE(\"\");\n    companion object Factory\n}\n";
    assert_eq!(
        listed(KOTLIN, status, "Status", MemberView::Static),
        [
            "NEW: Status",
            "DONE: Status",
            "values(): Status[]",
            "valueOf(String): Status",
            "getEntries(): EnumEntries<Status>",
            "Factory: Factory"
        ]
    );
    let hidden = "class Shop {\n    private companion object { const val MAX = 1 }\n}\n";
    assert_eq!(listed(KOTLIN, hidden, "Shop", MemberView::Static), ["MAX: int"]);
}

#[test]
fn java_follows_a_kotlin_types_members() {
    for (name, arguments, expected) in [
        ("getDay", Some(0), Some("LocalDate")),
        ("getUntyped", Some(0), Some("Shop")),
        ("isPaid", Some(0), Some("Boolean")),
        ("getLast", Some(0), Some("Order")),
        ("create", Some(1), Some("Order")),
        ("ROOT", None, Some("Order")),
        ("Line", None, Some("Order.Line")),
        // Nothing Java can name.
        ("day", None, None),
        ("shared", None, None),
        ("getShared", Some(0), None),
        ("getSecret", Some(0), None),
        ("getCode", Some(0), None),
    ] {
        assert_eq!(told(KOTLIN, KOTLIN_ORDER, "Order", name, arguments).as_deref(), expected, "{name} {arguments:?}");
    }
    let companion = told(KOTLIN, KOTLIN_ORDER, "Order", "Companion", None).unwrap();
    assert_eq!(
        listed(KOTLIN, KOTLIN_ORDER, &companion, MemberView::Outside),
        ["getShared(): Order", "getLast(): Order", "create(long): Order", "other(): Order"]
    );
    assert_eq!(told(KOTLIN, KOTLIN_ORDER, &companion, "getShared", Some(0)).as_deref(), Some("Order"));
    assert_eq!(told(KOTLIN, "object Registry\n", "Registry", "INSTANCE", None).as_deref(), Some("Registry"));
}

#[test]
fn a_kotlin_array_is_java_s() {
    let source = "class Shop(val orders: Array<Order>)\n";
    let array = told(KOTLIN, source, "Shop", "getOrders", Some(0)).unwrap();
    assert_eq!(listed(KOTLIN, source, &array, MemberView::Outside), ["length: int", "clone(): Order[]"]);
    assert_eq!(listed(JAVA, "class Shop { }\n", "Array<Order>", MemberView::Outside), [""; 0]);
}

#[test]
fn constructors_are_written_in_the_readers_language() {
    let java = "class Order { Order(int id, Object... tags) { } }";
    assert_eq!(listed(JAVA, java, "Order", MemberView::Constructors), ["Order(Int, Any...): "]);
    let kotlin = "class Order(id: Int, name: String?, vararg tags: Long)";
    assert_eq!(listed(KOTLIN, kotlin, "Order", MemberView::Constructors), ["Order(int, String, long...): "]);
}

#[test]
fn a_java_method_that_takes_a_function_is_given_a_lambda_in_kotlin() {
    let source = "class Orders {
    void each(Consumer<Order> by) { }
    void start(Runnable by) { }
    void edit(int id, Consumer<Order> by) { }
    void add(Order order) { }
    void both(BiConsumer<Integer, Order> by) { }
}
";
    let tree = parse(JAVA, source);
    let members = type_members(KOTLIN, JAVA, &tree, source, "Orders", MemberView::Outside);
    let given: Vec<String> = members.iter().map(|member| format!("{} {}", member.name, as_written(&member.lambda))).collect();
    assert_eq!(given, ["each { }", "start { }", "edit () { }", "add told by Order", "both { i, order -> }"]);
    let to_itself = code_model::type_members(JAVA, &tree, source, "Orders", MemberView::Outside);
    assert!(!to_itself.iter().any(|member| member.lambda.is_some()));
}

#[test]
fn java_has_a_class_for_what_a_kotlin_file_declares() {
    let source = "package shop
const val LIMIT = 3
val fallback = Order()
var rate: Int = 1
@get:JvmName(\"theOwner\") val Order.owner: Customer get() = TODO()
fun Order.toDto(note: String): OrderDto = TODO()
@JvmName(\"other\") fun renamed(): Customer = TODO()
fun <T> first(all: List<T>): T = all[0]
private fun hidden() = 1
class Order
";
    let listed = |view| listed(KOTLIN, source, "ShopKt", view);
    assert_eq!(
        listed(MemberView::Static),
        [
            "LIMIT: int", "getFallback(): Order", "getRate(): int", "setRate(int): void", "theOwner(Order): Customer",
            "toDto(Order, String): OrderDto", "other(): Customer", "first(List<T>): T",
        ]
    );
    let told = |name: &str, arguments: Option<usize>| told(KOTLIN, source, "ShopKt", name, arguments);
    assert_eq!(told("getFallback", Some(0)).as_deref(), Some("Order"));
    assert_eq!(told("theOwner", Some(1)).as_deref(), Some("Customer"));
    assert_eq!(told("toDto", Some(2)).as_deref(), Some("OrderDto"));
    assert_eq!(told("other", Some(0)).as_deref(), Some("Customer"));
    assert_eq!(told("renamed", Some(0)), None);

    let step = |given: &str| {
        let mut step = MemberStep { arguments: Some(1), ..call("first") };
        let type_ = code_model::written_type(KOTLIN, &parse(KOTLIN, source), source, given, MemberView::Outside);
        step.given.push(fg_extension::GivenValue { supertypes: Vec::new(), range: 0..0, is_function: false, name: None, type_ });
        step
    };
    let (tree, step) = (parse(KOTLIN, source), step("List<Order>"));
    assert!(member_depends_on_arguments(KOTLIN, &tree, source, "ShopKt", &step));
    assert_eq!(member_type(JAVA, KOTLIN, &tree, source, "ShopKt", &step).map(|found| found.type_name).as_deref(), Some("Order"));
}

#[test]
fn java_gives_a_member_that_extends_a_type_its_value_first() {
    let source = "object Mapping {\n    fun Order.toLine(): Line = TODO()\n    @JvmStatic fun Order.toDto(): Dto = TODO()\n}\n";
    assert_eq!(listed(KOTLIN, source, "Mapping", MemberView::Outside), ["toLine(Order): Line", "toDto(Order): Dto"]);
    assert_eq!(listed(KOTLIN, source, "Mapping", MemberView::Static), ["toDto(Order): Dto", "INSTANCE: Mapping"]);
    assert_eq!(told(KOTLIN, source, "Mapping", "toLine", Some(1)).as_deref(), Some("Line"));
}

#[test]
fn a_data_class_has_functions_it_does_not_declare() {
    let source = "data class Dto(val id: Long, private val note: String, var box: Box<Int>)\n";
    let seen = listed(KOTLIN, source, "Dto", MemberView::Outside);
    for expected in ["component1(): long", "component3(): Box<Integer>", "copy(long, String, Box<Integer>): Dto"] {
        assert!(seen.iter().any(|seen| seen == expected), "{expected} in {seen:?}");
    }
    assert!(!seen.iter().any(|seen| seen.starts_with("component2")), "{seen:?}");
    assert_eq!(told(KOTLIN, source, "Dto", "copy", Some(3)).as_deref(), Some("Dto"));
    assert!(!listed(KOTLIN, "class Dto(val id: Long)\n", "Dto", MemberView::Outside).iter().any(|seen| seen.starts_with("copy")));
}

#[test]
fn a_java_class_overrides_what_a_kotlin_one_leaves_open() {
    let source = "abstract class Base(open val size: Int) : Other() {
    open fun find(id: Long, vararg names: String): List<String> = emptyList()
    abstract fun run()
    override fun stop() {}
    final override fun close() {}
    fun fixed() {}
    private fun hidden() {}
    abstract var name: String
}
interface Shop { fun open(): Boolean }";
    let tree = parse(KOTLIN, source);
    let names = |type_name: &str| {
        let members = type_members(JAVA, KOTLIN, &tree, source, type_name, MemberView::Overridable);
        members.iter().map(|member| format!("{} {}/{}", member.type_text, member.name, member.params.len())).collect::<Vec<_>>()
    };

    assert_eq!(names("Base"), ["int getSize/0", "List<String> find/2", "void run/0", "void stop/0", "String getName/0", "void setName/1"]);
    assert_eq!(names("Shop"), ["boolean open/0"]);
}
