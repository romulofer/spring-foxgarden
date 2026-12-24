use super::*;

fn declared(source: &str, path: &str) -> Vec<String> {
    let shown = |declared: Declared| {
        let parameters: Vec<String> = declared.parameters.iter().map(|(type_, name)| format!("{type_} {name}")).collect();
        format!("{}({})", declared.name, parameters.join(", "))
    };
    declared_in(source, path).into_iter().map(shown).collect()
}

const MAP: &str = r#"
package java.util; // class Never { void a(int b) {} }

import java.util.function.*;

/** Has a {@code void c(int d)} { */
@FunctionalInterface @Tag(names = {"(", "x"}) @java.lang.Deprecated
public interface Map<K extends Comparable<K>, V> {
    int LIMIT = max(1, new int[] {2, 3}), OTHER = 4;
    char OPEN = '{', QUOTE = '\'';
    String TEXT = """
        void no(int e) { "
        """;
    V put(K key, @Nullable V value);
    void putAll(Map<? extends K, ? extends V> m) throws IOException;
    static <A, B> Entry<A, B>[] entries(final java.util.Map.Entry<A, B>... entries) { if (a(b)) { return c; } }
    default void copy(char value[], int[] @Tag(1) [] at) {}
    interface Entry<K, V> extends Named {
        V setValue(V value);
        enum Kind { ONE(1) { void in(int g) {} }, TWO(2); Kind(int code) { this.code = code; } int with(long other) { return 1; } }
    }
    int size();
    record Pair(int a, int b) { Pair { } int sum(int c) { return c; } }
}
class Other { Other(int h) {} void last(int i) {} }
"#;

#[test]
fn a_types_methods_are_told_with_their_parameters() {
    let of_map = ["put(K key, V value)", "putAll(Map m)", "entries(Entry[] entries)", "copy(char[] value, int[][] at)", "size()"];
    assert_eq!(declared(MAP, "Map"), of_map);
    assert_eq!(declared(MAP, "Map$Entry"), ["setValue(V value)"]);
    let of_kind = declared(MAP, "Map$Entry$Kind");
    assert!(of_kind.ends_with(&["Kind(int code)".to_string(), "with(long other)".to_string()]), "{of_kind:?}");
    assert_eq!(declared(MAP, "Map$Pair"), ["sum(int c)"]);
    assert_eq!(declared(MAP, "Other"), ["Other(int h)", "last(int i)"]);
    assert_eq!(declared(MAP, "Never"), [""; 0]);
}

#[test]
fn a_source_cut_short_is_no_trouble() {
    for length in (0..MAP.len()).filter(|length| MAP.is_char_boundary(*length)) {
        declared(&MAP[..length], "Map");
        declared(&MAP[length..], "Map");
    }
}

#[test]
fn a_method_is_told_with_what_it_gives() {
    let told = |source: &str| method_at(source).map(|(declared, gives)| format!("{gives} {}/{}", declared.name, declared.parameters.len()));
    for (source, expected) in [
        ("public static OrderDto toDto(Order order) { return null; }", Some("OrderDto toDto/1")),
        ("@Tag(\"(\") static <K, V extends Comparable<V>> Map<K, List<? extends V>>\n    by(K a, Map<K, V> b,\n int... c) throws A {", Some("Map<K, List<? extends V>> by/3")),
        ("static java.util.List<String>[] all();", Some("java.util.List<String>[] all/0")),
        ("static final Order NONE = new Order(1);", None),
        ("static { run(1); }", None),
        ("static Order order;", None),
        ("static Order cut(", None),
    ] {
        assert_eq!(told(source).as_deref(), expected, "{source}");
    }
}
