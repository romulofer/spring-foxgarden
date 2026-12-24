use super::*;
use crate::class_file::parse_kotlin;
use crate::test_classes::{kotlin_builtins, kotlin_class, kotlin_file, kotlin_module};

/// `fun <T> kotlin.Array<T>.first(kotlin.Int=): T?`
fn written(callable: &Callable) -> String {
    let parameters: Vec<String> = callable.parameters.iter().map(|(name, bound)| format!("{name}: {bound}")).collect();
    let parameters = if parameters.is_empty() { String::new() } else { format!("<{}> ", parameters.join(", ")) };
    let receiver = callable.receiver.as_ref().map(|receiver| format!("{receiver}.")).unwrap_or_default();
    let arguments = callable.arguments.iter().map(|argument| {
        let (variadic, optional) = (if argument.is_variadic { "..." } else { "" }, if argument.is_optional { "=" } else { "" });
        format!("{}{variadic}{optional}", argument.type_)
    });
    let arguments = if callable.is_function { format!("({})", arguments.collect::<Vec<_>>().join(", ")) } else { String::new() };
    format!("{parameters}{receiver}{}{arguments}: {}", callable.name, callable.returns)
}

#[test]
fn a_files_functions_are_read_with_their_types() {
    let class = kotlin_file(
        "kotlin/text/StringsKt__StringsKt",
        "fun kotlin.CharSequence.split(vararg kotlin.String, kotlin.Boolean =): kotlin.collections.List<kotlin.String>
        fun <K, V : kotlin.Comparable<V>> kotlin.collections.Map<out K, V>.top(kotlin.Function1<in V, *>): kotlin.collections.Map.Entry<K, V>?
        private fun kotlin.String.secret(): kotlin.Int
        var kotlin.String.last: kotlin.Char
        val size: kotlin.Int",
        &[],
    );
    let file = parse_kotlin(&class).unwrap();
    let callables = package(&file.data, &file.strings).unwrap();

    assert_eq!(file.package, "kotlin.text");
    assert_eq!(
        callables.iter().map(written).collect::<Vec<_>>(),
        [
            "kotlin.CharSequence.split(kotlin.String..., kotlin.Boolean=): kotlin.collections.List<kotlin.String>",
            "<K: kotlin.Any?, V: kotlin.Comparable<V>> kotlin.collections.Map<out K, V>.top(kotlin.Function1<in V, ?>): kotlin.collections.Map.Entry<K, V>?",
            "kotlin.String.last: kotlin.Char",
            "size: kotlin.Int",
        ]
    );
    assert!(!callables[2].read_only && callables[3].read_only);
}

#[test]
fn the_builtins_classes_are_read() {
    let file = kotlin_builtins(
        "fun <T> arrayOf(vararg T): kotlin.Array<T>
        class kotlin.collections.Map<K, V>
        fun get(K): V?
        fun <R : K> cast(R): kotlin.collections.Map<R, V>
        class kotlin.collections.Map.Entry<K, V> : kotlin.Any & kotlin.Comparable<K>
        val key: K",
    );
    let (classes, callables) = builtins(&file).unwrap();

    assert_eq!(classes.iter().map(|class| class.name.as_str()).collect::<Vec<_>>(), ["kotlin.collections.Map", "kotlin.collections.Map.Entry"]);
    assert_eq!(classes[0].members.iter().map(written).collect::<Vec<_>>(), ["get(K): V?", "<R: K> cast(R): kotlin.collections.Map<R, V>"]);
    assert_eq!(classes[1].supertypes, ["kotlin.Any", "kotlin.Comparable<K>"]);
    assert_eq!(classes[1].parameters, [("K".to_string(), ANY.to_string()), ("V".to_string(), ANY.to_string())]);
    assert_eq!(callables.iter().map(written).collect::<Vec<_>>(), ["<T: kotlin.Any?> arrayOf(T...): kotlin.Array<T>"]);
    assert_eq!(builtins(&file[..3]), None);
    assert_eq!(builtins(&file[..8]), None);
}

/// The method a function is in the class file is written there, unless it is
/// the one to be expected.
#[test]
fn a_function_tells_its_method() {
    let class = kotlin_file(
        "shop/OrdersKt",
        "fun kotlin.CharSequence?.a(kotlin.Int, kotlin.IntArray, kotlin.Function1<kotlin.Char, kotlin.Unit>): kotlin.Unit
        fun kotlin.collections.List<kotlin.Int>.b(shop.Order): kotlin.String = bOfInt(Ljava/util/List;)Lx;",
        &[],
    );
    let file = parse_kotlin(&class).unwrap();
    let methods: Vec<(String, String)> = package(&file.data, &file.strings).unwrap().into_iter().map(|callable| callable.method).collect();

    assert_eq!(
        methods.iter().map(|(name, descriptor)| (name.as_str(), descriptor.as_str())).collect::<Vec<_>>(),
        [("a", "(Ljava/lang/CharSequence;I[ILkotlin/jvm/functions/Function1;)V"), ("bOfInt", "(Ljava/util/List;)Lx;")]
    );
}

/// The compiler writes a name it can make out of another one as a change to
/// that, and leaves out the most common ones.
#[test]
fn names_are_made_of_others() {
    let strings = ["Lkotlin/text/Regex$Companion;", "", "a_b", "shop/Order$Line", "twice", "twice"].map(str::to_string);
    let record = |text, predefined, operation, part: &[u64], replaced: &[u64]| Record {
        text,
        predefined,
        operation,
        part: part.to_vec(),
        replaced: replaced.to_vec(),
    };
    let records = vec![
        record(None, None, 2, &[], &[]),
        record(None, Some(32), 0, &[], &[]),
        record(None, None, 0, &[1, 3], &[u64::from(b'_'), u64::from(b'.')]),
        record(None, None, 1, &[], &[]),
        record(Some("own"), None, 0, &[], &[]),
    ];
    let names = Names::ClassFile { records, strings: &strings };

    let texts = (0..6).map(|at| names.text(at)).collect::<Vec<_>>();
    assert_eq!(texts, ["kotlin/text/Regex.Companion", "kotlin/collections/List", ".b", "shop/Order.Line", "own", "twice"]);
    assert_eq!(names.class(1), "kotlin.collections.List");
    assert_eq!(names.text(99), "");
}

/// Types can be told once for all of a class's members.
#[test]
fn a_type_can_be_a_shared_one() {
    let strings = ["f", "kotlin/String"].map(str::to_string);
    let number = |at: u8, number: u8| vec![at << 3, number];
    let field = |at: u8, content: Vec<u8>| [vec![at << 3 | 2, content.len() as u8], content].concat();
    let string = field(1, number(6, 1));
    // Field 30 takes two bytes, and the second type is nullable.
    let table = [string.clone(), string, number(2, 1)].concat();
    let table = [vec![0xf2, 0x01, table.len() as u8], table].concat();
    let function = field(3, [number(2, 0), number(7, 1), number(8, 0)].concat());
    let data = [vec![0], function, table].concat();

    let callables = package(&data, &strings).unwrap();
    assert_eq!(callables.iter().map(written).collect::<Vec<_>>(), ["kotlin.String.f(): kotlin.String?"]);
}

#[test]
fn what_is_cut_short_is_read_as_far_as_it_goes() {
    let class = kotlin_file("kotlin/AKt", "fun kotlin.Int.a(): kotlin.Int\nfun kotlin.Int.b(): kotlin.Int", &[]);
    let file = parse_kotlin(&class).unwrap();
    for end in 0..file.data.len() {
        let read = package(&file.data[..end], &file.strings).unwrap_or_default();
        assert!(read.len() <= 2);
    }
    for end in 0..class.len() {
        assert_eq!(parse_kotlin(&class[..end]), None);
    }
    assert_eq!(parse_kotlin(&crate::test_classes::class("shop/Order\n a I")), None);
}

#[test]
fn a_class_of_a_library_is_read() {
    let file = kotlin_class(
        "shop/Page$Head",
        "class shop.Page.Head<T> : shop.Block<T>
        fun table(vararg T, kotlin.Function1<this shop.Table<T>, kotlin.Unit> =): kotlin.Unit
        val title: kotlin.String?",
    );
    let file = parse_kotlin(&file).unwrap();
    assert!(file.is_class);
    let class = class(&file.data, &file.strings).unwrap();

    assert_eq!((class.name.as_str(), &class.supertypes[..]), ("shop.Page.Head", &["shop.Block<T>".to_string()][..]));
    assert_eq!(
        class.members.iter().map(written).collect::<Vec<_>>(),
        ["table(T..., kotlin.Function1<this shop.Table<T>, kotlin.Unit>=): kotlin.Unit", "title: kotlin.String?"]
    );
}

/// To the class file such a function takes one more value and gives any.
#[test]
fn a_suspend_function_is_a_type_of_its_own() {
    let class = kotlin_file(
        "shop/OrdersKt",
        "fun a(suspend kotlin.Function3<this shop.Scope, kotlin.Int, kotlin.coroutines.Continuation<in shop.Order>, kotlin.Any?>): kotlin.Unit
        fun b(suspend kotlin.Function1<kotlin.coroutines.Continuation<in kotlin.Unit>, kotlin.Any?>?): kotlin.Unit",
        &[],
    );
    let file = parse_kotlin(&class).unwrap();
    let callables = package(&file.data, &file.strings).unwrap();

    assert_eq!(
        callables.iter().map(written).collect::<Vec<_>>(),
        [
            "a(kotlin.coroutines.SuspendFunction2<this shop.Scope, kotlin.Int, shop.Order>): kotlin.Unit",
            "b(kotlin.coroutines.SuspendFunction0<kotlin.Unit>?): kotlin.Unit",
        ]
    );
    assert_eq!(callables[0].method.1, "(Lkotlin/jvm/functions/Function3;)V");
}

#[test]
fn a_module_names_the_classes_with_functions() {
    let file = kotlin_module(&["shop/api/OrdersKt", "shop/PagesKt"]);
    let classes = ["shop/api/OrdersKt", "shop/PagesKt"].map(str::to_string);
    assert_eq!(module(&file).unwrap(), classes);
    // Without the flags, which came with Kotlin 1.4.
    let old = [&[3u32, 1, 3, 0].map(u32::to_be_bytes).concat()[..], &file[20..]].concat();
    assert_eq!(module(&old).unwrap(), classes);
    for end in 0..file.len() {
        assert!(module(&file[..end]).unwrap_or_default().len() <= 2);
    }
    assert_eq!(module(&[0xff; 40]), None);
}

#[test]
fn a_module_names_the_classes_in_other_packages_than_their_files() {
    // As `kotlin-test-junit` has it.
    let file = b"\0\0\0\x03\0\0\0\x02\0\0\0\x04\0\0\0\0\0\0\0\0\
        \x0a\x1f\x0a\x0bkotlin.test*\x0dAnnotationsKt2\x01\0\
        \x1a\x1dkotlin.test.junit.annotations";
    assert_eq!(module(file).unwrap(), ["kotlin/test/junit/annotations/AnnotationsKt"]);
}
