use std::path::PathBuf;

use fg_extension::ComponentMap;

use super::*;

fn read(name: &str, source: &str) -> (PathBuf, FileComponents) {
    let path = PathBuf::from("/shop/src/main").join(name);
    let (language, id) = if name.ends_with("kt") {
        (crate::kotlin_grammar::LANGUAGE.into(), KOTLIN)
    } else {
        (tree_sitter_java::LANGUAGE.into(), JAVA)
    };
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    let tree = parser.parse(source, None).expect("parse");
    (path.clone(), components(id, &path, &tree, source))
}

/// Each bean of the files, as `name kind Type`, and under it what it is given
/// for each of its needs.
fn wired(files: &[(&str, &str)]) -> Vec<String> {
    let map = ComponentMap::new(files.iter().map(|(name, source)| read(name, source)).collect());
    let name = |index: &usize| map.components[*index].1.name.as_str();
    let mut lines = Vec::new();
    for ((_, bean), given) in map.components.iter().zip(&map.given) {
        lines.push(format!("{} {} {}", bean.name, bean.kind, bean.type_.shown()));
        for (need, given) in bean.needs.iter().zip(given) {
            let given: Vec<&str> = given.iter().map(name).collect();
            lines.push(format!("  {}: {}", need.type_.shown(), given.join(" ")));
        }
    }
    lines
}

const PORT: &str = "package shop;\npublic interface Port {}\n";

#[test]
fn a_constructors_parameters_are_given_by_type() {
    let service = "package shop.orders;
import shop.Port;
import org.springframework.stereotype.Service;
@Service
public class OrderService {
    private final Port port;
    public OrderService(Port port, @Value(\"${limit}\") Rate rate, int limit) { this.port = port; }
}
";
    let adapter = "package shop;\n@Component(\"disk\") class DiskAdapter implements Port {}\n";

    let lines = wired(&[("Port.java", PORT), ("OrderService.java", service), ("DiskAdapter.java", adapter)]);
    assert_eq!(lines, ["orderService @Service OrderService", "  Port: disk", "disk @Component DiskAdapter"]);
}

#[test]
fn of_several_constructors_the_annotated_one_counts_and_none_without() {
    let of = |constructors: &str| wired(&[("A.java", &format!("package a;\n@Service class A {{ {constructors} }}"))]);

    assert_eq!(of("A(B b) {} @Autowired A(C c) {}"), ["a @Service A", "  C: "]);
    assert_eq!(of("A(B b) {} A() {}"), ["a @Service A"]);
}

#[test]
fn fields_setters_and_lomboks_constructor_are_read() {
    let source = "package a;
@Service
@RequiredArgsConstructor
class A {
    private static final Logger LOG = null;
    private final B b;
    private final D d = new D();
    @Autowired @Qualifier(\"special\") private C c;
    private E e;
    @Autowired void setF(F f) {}
}
";
    let beans = "package a;
@Configuration
class Beans {
    @Bean B b() { return new B(); }
    @Bean C plain() { return new C(); }
    @Bean(name = \"special\") C other(B b) { return new C(); }
    @Bean void nothing() {}
}
";
    assert_eq!(
        wired(&[("A.java", source), ("Beans.java", beans)]),
        [
            "a @Service A", "  B: b", "  C: special", "  F: ", "beans @Configuration Beans", "b @Bean B",
            "plain @Bean C", "special @Bean C", "  B: b",
        ]
    );
}

#[test]
fn a_repository_of_spring_data_needs_no_class() {
    let source = "package a;
import org.springframework.data.jpa.repository.JpaRepository;
interface Orders extends JpaRepository<Order, Long> {}
@NoRepositoryBean interface Base<T> extends JpaRepository<T, Long> {}
interface Users extends Base<User> {}
interface Plain extends Comparable<Plain> {}
@Service class S { S(Orders orders, Base<User> users) {} }
";
    assert_eq!(
        wired(&[("A.java", source)]),
        ["orders JpaRepository Orders", "users Base Users", "s @Service S", "  Orders: orders", "  Base<User>: users"]
    );
}

#[test]
fn collections_and_providers_ask_for_what_is_in_them() {
    let source = "package a;
interface Rule {}
@Component @Primary class First implements Rule {}
@Component class Second implements Rule {}
@Service class Engine {
    Engine(List<? extends Rule> all, Map<String, Rule> byName, Rule[] array, ObjectProvider<Rule> lazy, Optional<Nothing> no) {}
}
";
    assert_eq!(
        wired(&[("A.java", source)])[2..],
        ["engine @Service Engine", "  Rule: first second", "  Rule: first second", "  Rule: first second", "  Rule: first", "  Nothing: "]
    );
}

#[test]
fn kotlin_is_read_too_and_wired_with_java() {
    let source = "package shop.web
import shop.Port
import shop.UseCase

@RestController
class OrderController(private val place: PlaceOrder, @Qualifier(\"disk\") private val port: Port) {
    @Autowired lateinit var clock: Clock
    @Value(\"\\${name}\") lateinit var name: Title
}

@UseCase
class PlaceOrder(private val ports: List<Port>)

@Configuration
class Beans {
    @Bean fun clock(): Clock = Clock.systemUTC()
    @Bean(\"disk\") fun adapter(clock: Clock) = DiskPort(clock)
}

class DiskPort(val clock: Clock) : Port
abstract class Unused : Port
";
    let marker = "package shop

@Target(AnnotationTarget.CLASS)
@Component
annotation class UseCase
";
    assert_eq!(
        wired(&[("Port.java", PORT), ("Web.kt", source), ("UseCase.kt", marker)]),
        [
            "orderController @RestController OrderController", "  PlaceOrder: placeOrder", "  Port: disk", "  Clock: clock",
            "placeOrder @UseCase PlaceOrder", "  Port: disk", "beans @Configuration Beans", "clock @Bean Clock",
            "disk @Bean DiskPort", "  Clock: clock",
        ]
    );
}

#[test]
fn an_import_tells_two_types_of_one_name_apart() {
    let a = "package a;\n@Component public class Client {}\n";
    let b = "package b;\n@Component(\"other\") public class Client {}\n";
    let user = "package c;\nimport b.*;\n@Service class S { S(Client one, a.Client two) {} }\n";

    let lines = wired(&[("A.java", a), ("B.java", b), ("S.java", user)]);
    assert_eq!(lines[2..], ["s @Service S", "  Client: other", "  Client: client"]);
}

#[test]
fn beans_of_tests_are_left_out() {
    let source = "package a;\n@Component class A {}\n";
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).unwrap();
    let tree = parser.parse(source, None).unwrap();
    let in_folder = |folder: &str| components(JAVA, &Path::new(folder).join("A.java"), &tree, source).components.len();

    assert_eq!(in_folder("/shop/src/main/java"), 1);
    assert_eq!(in_folder("/shop/src/test/java"), 0);
    assert_eq!(in_folder("/shop/src/integrationTest/java"), 0);
    assert_eq!(in_folder("/tests/shop"), 1);
}

#[test]
fn a_beans_name_is_springs() {
    assert_eq!(["OrderService", "URLReader", "X"].map(bean_name), ["orderService", "URLReader", "x"]);
}
