//! What Kotlin's compiler writes of the declarations it compiled, for itself:
//! the `@Metadata` of a class file, and the `.kotlin_builtins` files of the
//! standard library, which are all there is of `String` or `List`. Both hold
//! the same messages, in Protocol Buffers' format, and so does the
//! `.kotlin_module` of a jar, which says where to look for functions.
//!
//! A type is written here as in Kotlin's source with every name in full, a
//! function type by its class: `kotlin.Function1<T, kotlin.Boolean>`, with
//! `library_types::THIS` before the first argument when that one is `this`. A
//! `suspend` function's is `kotlin.coroutines.SuspendFunction1`.

use crate::kotlin_names::java_name;
use crate::library_types::{THIS, name_and_arguments, without_wildcard};
use crate::type_signature::TypeArguments;

/// How the class of a `suspend` function's type starts.
pub(crate) const SUSPEND_FUNCTION: &str = "kotlin.coroutines.SuspendFunction";

/// The bound of a type parameter that is declared without one.
pub(crate) const ANY: &str = "kotlin.Any?";

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Class {
    /// `kotlin.collections.Map.Entry`
    pub name: String,
    /// Each with its bound.
    pub parameters: TypeArguments,
    pub supertypes: Vec<String>,
    pub members: Vec<Callable>,
    /// The public ones, each a function without a name of its own.
    pub constructors: Vec<Callable>,
    /// Those of its members that extend another type, for where `this` is one of
    /// this class.
    pub extensions: Vec<Callable>,
    /// A `fun interface`: a function may stand for a value of it.
    pub is_function: bool,
}

/// A public function or property.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Callable {
    pub name: String,
    pub is_function: bool,
    /// The type it extends.
    pub receiver: Option<String>,
    /// Its own, each with its bound.
    pub parameters: TypeArguments,
    pub arguments: Vec<Argument>,
    pub returns: String,
    pub read_only: bool,
    /// Its name and descriptor as a method of the class file, for a function.
    pub method: (String, String),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Argument {
    pub name: String,
    /// Of a `vararg`, the type of one value.
    pub type_: String,
    pub is_optional: bool,
    pub is_variadic: bool,
    /// Of a function's type, the names its parameters have, `""` for none:
    /// `index` of `(index: Int, T) -> Unit`.
    pub names: Vec<String>,
}

/// The functions and properties a file declares outside of a class, from the
/// `d1` and `d2` of its class's `@Metadata`.
pub(crate) fn package(data: &[u8], strings: &[String]) -> Option<Vec<Callable>> {
    let (names, package) = of_class_file(data, strings)?;
    Some(Scope::new(&names, package).callables(package, 3, 4))
}

/// The names of the type aliases it declares outside of any class.
pub(crate) fn type_aliases(data: &[u8], strings: &[String]) -> Vec<String> {
    let Some((names, package)) = of_class_file(data, strings) else { return Vec::new() };
    package.messages(5).filter_map(|alias| Some(names.text(alias.number(2)?))).collect()
}

/// The class whose class file has `d1` and `d2` in its `@Metadata`.
pub(crate) fn class(data: &[u8], strings: &[String]) -> Option<Class> {
    let (names, class) = of_class_file(data, strings)?;
    Some(class_of(&names, class))
}

fn of_class_file<'a>(data: &'a [u8], strings: &'a [String]) -> Option<(Names<'a>, Message<'a>)> {
    let mut reader = Reader { bytes: data };
    let length = reader.number()?;
    let records = Message(reader.take(length)?);
    Some((Names::of_class_file(records, strings), Message(reader.bytes)))
}

/// The classes that hold what the module of a `.kotlin_module` file declares
/// outside of any, by the names of their files.
pub(crate) fn module(file: &[u8]) -> Option<Vec<String>> {
    let number = |at: usize| Some(u32::from_be_bytes(file.get(at..at + 4)?.try_into().ok()?));
    // The version, as a count and its numbers, and flags since Kotlin 1.4.
    let count = usize::try_from(number(0)?).ok().filter(|count| (2..=8).contains(count))?;
    let has_flags = (number(4)?, number(8)?) >= (1, 4);
    let content = Message(file.get(4 * (1 + count + usize::from(has_flags))..)?);
    // For the files that ask for another package in Java.
    let of_java = content.texts(3);
    let classes = content.messages(1).flat_map(|package| {
        let in_package = |name: &str, class: String| if name.is_empty() { class } else { format!("{}/{class}", name.replace('.', "/")) };
        let name = package.texts(1).concat();
        let own = package.texts(2).into_iter().map(|class| in_package(&name, class));
        // The last number goes for the classes left.
        let numbers = package.numbers(6);
        let number = |at: usize| numbers.get(at).or(numbers.last()).map(|number| *number as usize);
        let others = package.texts(5).into_iter().enumerate();
        let others = others.filter_map(|(at, class)| Some(in_package(of_java.get(number(at)?)?, class)));
        own.chain(others).collect::<Vec<_>>()
    });
    Some(classes.collect())
}

/// The classes of a `.kotlin_builtins` file, and what it declares outside of
/// any: `arrayOf`.
pub(crate) fn builtins(file: &[u8]) -> Option<(Vec<Class>, Vec<Callable>)> {
    // The version, as a count and its numbers.
    let count = u32::from_be_bytes(file.get(..4)?.try_into().ok()?);
    let file = Message(file.get(4 + 4 * usize::try_from(count).ok()?..)?);
    let strings = file.message(1).map(|strings| strings.texts(1)).unwrap_or_default();
    let names = Names::Builtins {
        strings,
        qualified: file.message(2)?.messages(1).map(|name| (name.number(1), name.number(2).unwrap_or(0))).collect(),
    };
    let callables = file.message(3).map(|package| Scope::new(&names, package).callables(package, 3, 4));
    Some((file.messages(4).map(|class| class_of(&names, class)).collect(), callables.unwrap_or_default()))
}

/// The flag of a class that is a `fun interface`.
const IS_FUN_INTERFACE: u64 = 1 << 14;

fn class_of(names: &Names, class: Message) -> Class {
    let mut scope = Scope::new(names, class);
    let parameters = scope.declare(class.messages(5));
    let name = names.class(class.number(3).unwrap_or(0));
    let own: Vec<&str> = parameters.iter().map(|(name, _)| name.as_str()).collect();
    let created = if own.is_empty() { name.clone() } else { format!("{name}<{}>", own.join(", ")) };
    let constructors = class.messages(8).filter(|constructor| is_public(constructor.number(1).unwrap_or(6)));
    let constructors = constructors.map(|constructor| Callable {
        name: String::new(),
        is_function: true,
        receiver: None,
        parameters: parameters.clone(),
        arguments: scope.arguments(constructor, 2),
        returns: created.clone(),
        read_only: false,
        method: Default::default(),
    });
    Class {
        constructors: constructors.collect(),
        extensions: Vec::new(),
        is_function: class.number(1).unwrap_or(6) & IS_FUN_INTERFACE != 0,
        name,
        parameters,
        supertypes: scope.types(class, 6, 2),
        members: scope.callables(class, 9, 10),
    }
}

/// How the numbers that stand for names are read.
enum Names<'a> {
    ClassFile { records: Vec<Record<'a>>, strings: &'a [String] },
    /// Each qualified name is the one it is inside of and a string.
    Builtins { strings: Vec<String>, qualified: Vec<(Option<u64>, u64)> },
}

/// What is to be done with the string of the same index.
#[derive(Clone, Default)]
struct Record<'a> {
    text: Option<&'a str>,
    predefined: Option<u64>,
    operation: u64,
    part: Vec<u64>,
    replaced: Vec<u64>,
}

impl<'a> Names<'a> {
    fn of_class_file(table: Message<'a>, strings: &'a [String]) -> Self {
        let mut records = Vec::new();
        for record in table.messages(1) {
            let range = record.number(1).unwrap_or(1).min(strings.len() as u64);
            let record = Record {
                text: record.bytes(6).and_then(|text| std::str::from_utf8(text).ok()),
                predefined: record.number(2),
                operation: record.number(3).unwrap_or(0),
                part: record.numbers(4),
                replaced: record.numbers(5),
            };
            records.extend(std::iter::repeat_n(record, range as usize));
        }
        Self::ClassFile { records, strings }
    }

    fn text(&self, at: u64) -> String {
        let at = at as usize;
        let (records, strings) = match self {
            Self::Builtins { strings, .. } => return strings.get(at).cloned().unwrap_or_default(),
            Self::ClassFile { records, strings } => (records, strings),
        };
        let Some(record) = records.get(at) else {
            return strings.get(at).cloned().unwrap_or_default();
        };
        let predefined = record.predefined.and_then(|at| PREDEFINED.get(at as usize)).copied();
        let text = record.text.or(predefined).or(strings.get(at).map(String::as_str)).unwrap_or_default();
        let part = match record.part[..] {
            [start, end] => text.get(start as usize..end as usize),
            _ => None,
        };
        let mut text = part.unwrap_or(text).to_string();
        if let [from, to] = record.replaced[..]
            && let (Some(from), Some(to)) = (char_of(from), char_of(to))
        {
            text = text.replace(from, &to.to_string());
        }
        match record.operation {
            1 => text.replace('$', "."),
            // `Lkotlin/collections/Map$Entry;`
            2 => text.trim_start_matches('L').trim_end_matches(';').replace('$', "."),
            _ => text,
        }
    }

    /// `kotlin.collections.Map.Entry`
    fn class(&self, at: u64) -> String {
        let Self::Builtins { strings, qualified } = self else {
            return self.text(at).replace('/', ".");
        };
        let mut parts = Vec::new();
        let mut next = Some(at);
        while let Some((outer, name)) = next.and_then(|at| qualified.get(at as usize))
            && parts.len() < qualified.len()
        {
            parts.push(strings.get(*name as usize).map_or("", String::as_str));
            next = *outer;
        }
        parts.reverse();
        parts.join(".")
    }
}

fn char_of(number: u64) -> Option<char> {
    char::from_u32(number.try_into().ok()?)
}

/// The names a class file does not repeat.
const PREDEFINED: &[&str] = &[
    "kotlin/Any", "kotlin/Nothing", "kotlin/Unit", "kotlin/Throwable", "kotlin/Number", "kotlin/Byte", "kotlin/Double",
    "kotlin/Float", "kotlin/Int", "kotlin/Long", "kotlin/Short", "kotlin/Boolean", "kotlin/Char", "kotlin/CharSequence",
    "kotlin/String", "kotlin/Comparable", "kotlin/Enum", "kotlin/Array", "kotlin/ByteArray", "kotlin/DoubleArray",
    "kotlin/FloatArray", "kotlin/IntArray", "kotlin/LongArray", "kotlin/ShortArray", "kotlin/BooleanArray",
    "kotlin/CharArray", "kotlin/Cloneable", "kotlin/Annotation", "kotlin/collections/Iterable",
    "kotlin/collections/MutableIterable", "kotlin/collections/Collection", "kotlin/collections/MutableCollection",
    "kotlin/collections/List", "kotlin/collections/MutableList", "kotlin/collections/Set",
    "kotlin/collections/MutableSet", "kotlin/collections/Map", "kotlin/collections/MutableMap",
    "kotlin/collections/Map.Entry", "kotlin/collections/MutableMap.MutableEntry", "kotlin/collections/Iterator",
    "kotlin/collections/MutableIterator", "kotlin/collections/ListIterator", "kotlin/collections/MutableListIterator",
];

/// What the types of a declaration may refer to.
#[derive(Clone)]
struct Scope<'a> {
    names: &'a Names<'a>,
    /// The types told once, for several places, and from which one on they are
    /// nullable.
    shared: Vec<Message<'a>>,
    first_nullable: usize,
    /// Those declared so far, by their numbers.
    parameters: Vec<(u64, String)>,
}

/// How deep a type is read into its arguments.
const MAX_DEPTH: usize = 16;

impl<'a> Scope<'a> {
    fn new(names: &'a Names<'a>, declaration: Message<'a>) -> Self {
        let table = declaration.message(30);
        Self {
            names,
            shared: table.map(|table| table.messages(1).collect()).unwrap_or_default(),
            first_nullable: table.and_then(|table| table.number(2)).map_or(usize::MAX, |at| at as usize),
            parameters: Vec::new(),
        }
    }

    /// Adds type parameters, and returns each with its bound.
    fn declare(&mut self, declared: impl Iterator<Item = Message<'a>>) -> TypeArguments {
        let declared: Vec<Message> = declared.collect();
        for parameter in &declared {
            self.parameters.push((parameter.number(1).unwrap_or(0), self.names.text(parameter.number(2).unwrap_or(0))));
        }
        let bounds = declared.iter().map(|parameter| {
            let bounds = self.types(*parameter, 5, 6);
            bounds.into_iter().find(|bound| !bound.starts_with("kotlin.Any")).unwrap_or_else(|| ANY.to_string())
        });
        let first = self.parameters.len() - declared.len();
        self.parameters[first..].iter().map(|(_, name)| name.clone()).zip(bounds).collect()
    }

    /// The types in `field` of `message`, or the shared ones it names in
    /// `shared`.
    fn types(&self, message: Message<'a>, field: u64, shared: u64) -> Vec<String> {
        let own = message.messages(field).map(|type_| self.type_(type_, 0));
        own.chain(message.numbers(shared).into_iter().filter_map(|at| self.shared_type(at, 0))).collect()
    }

    fn type_at(&self, message: Message<'a>, field: u64, shared: u64, depth: usize) -> Option<String> {
        let own = message.message(field).map(|type_| self.type_(type_, depth));
        own.or_else(|| self.shared_type(message.number(shared)?, depth))
    }

    fn shared_type(&self, at: u64, depth: usize) -> Option<String> {
        let type_ = self.type_(*self.shared.get(at as usize)?, depth);
        Some(if at as usize >= self.first_nullable && !type_.ends_with('?') { type_ + "?" } else { type_ })
    }

    fn type_(&self, type_: Message<'a>, depth: usize) -> String {
        let mut written = if let Some(class) = type_.number(6) {
            self.names.class(class)
        } else if let Some(number) = type_.number(7) {
            let parameter = self.parameters.iter().rev().find(|(known, _)| *known == number);
            parameter.map(|(_, name)| name.clone()).unwrap_or_default()
        } else {
            type_.number(9).map(|name| self.names.text(name)).unwrap_or_default()
        };
        if written.is_empty() {
            return "?".to_string();
        }
        let arguments = type_.messages(2).map(|argument| {
            let written = self.type_at(argument, 2, 3, depth + 1);
            match (argument.number(1), written) {
                (Some(3), _) | (_, None) => "?".to_string(),
                (Some(0), Some(written)) => format!("in {written}"),
                (Some(1), Some(written)) => format!("out {written}"),
                (_, Some(written)) => written,
            }
        });
        let mut arguments: Vec<String> = if depth < MAX_DEPTH { arguments.collect() } else { Vec::new() };
        // `suspend (T) -> R`, a `(T, Continuation<R>) -> Any?` to the class
        // file.
        if type_.number(1).unwrap_or(0) & 1 != 0
            && let [.., continuation, _] = &arguments[..]
            && let Some((_, result)) = name_and_arguments(continuation)
        {
            let result = without_wildcard(result[0]).to_string();
            arguments.truncate(arguments.len() - 2);
            written = format!("{SUSPEND_FUNCTION}{}", arguments.len());
            arguments.push(result);
        }
        // What the compiler marks `T.() -> R` with, which is a `(T) -> R` else.
        let mut marks = type_.messages(100).filter_map(|mark| mark.number(1));
        if let Some(first) = arguments.first_mut().filter(|_| marks.any(|mark| self.names.class(mark) == "kotlin.ExtensionFunctionType")) {
            *first = THIS.to_string() + first;
        }
        if !arguments.is_empty() {
            written += &format!("<{}>", arguments.join(", "));
        }
        if type_.number(3) == Some(1) { written + "?" } else { written }
    }

    /// The names in the type of `argument`, a function's, that the values given
    /// to it have.
    fn names_in_function(&self, argument: Message<'a>) -> Vec<String> {
        let own = argument.message(3);
        let Some(type_) = own.or_else(|| self.shared.get(argument.number(5)? as usize).copied()) else { return Vec::new() };
        let has_mark = |type_: Message<'a>, name: &str| type_.messages(100).find(|mark| mark.number(1).is_some_and(|mark| self.names.class(mark) == name));
        // The first is `this`, the last what it returns, after the
        // `Continuation` of a `suspend` one.
        let first = usize::from(has_mark(type_, "kotlin.ExtensionFunctionType").is_some());
        let after = 1 + (type_.number(1).unwrap_or(0) & 1) as usize;
        let name_of = |value: Message<'a>| {
            let type_ = value.message(2).or_else(|| self.shared.get(value.number(3)? as usize).copied())?;
            let written = has_mark(type_, "kotlin.ParameterName")?.message(2)?.message(2)?;
            Some(self.names.text(written.number(5)?))
        };
        let names: Vec<String> = type_.messages(2).map(|value| name_of(value).unwrap_or_default()).collect();
        let names = names.get(first..names.len().saturating_sub(after)).unwrap_or_default();
        if names.iter().all(String::is_empty) { Vec::new() } else { names.to_vec() }
    }

    /// The public functions and properties in these fields of `message`.
    fn callables(&self, message: Message<'a>, functions: u64, properties: u64) -> Vec<Callable> {
        let functions = message.messages(functions).filter_map(|function| self.function(function));
        functions.chain(message.messages(properties).filter_map(|property| self.property(property))).collect()
    }

    fn function(&self, function: Message<'a>) -> Option<Callable> {
        if !is_public(function.number(9).unwrap_or(6)) {
            return None;
        }
        let mut scope = self.clone();
        let parameters = scope.declare(function.messages(4));
        let name = self.names.text(function.number(2)?);
        let arguments = scope.arguments(function, 6);
        let receiver = scope.type_at(function, 5, 8, 0);
        let returns = scope.type_at(function, 3, 7, 0)?;
        // What is not written here is as it would be guessed.
        let written = function.message(100);
        let text = |field: u64| Some(self.names.text(written?.number(field)?));
        let descriptor = text(2).unwrap_or_else(|| {
            let taken = receiver.iter().chain(arguments.iter().map(|argument| &argument.type_));
            let taken: String = taken.map(|type_| descriptor_of(type_)).collect();
            format!("({taken}){}", if returns == "kotlin.Unit" { "V".to_string() } else { descriptor_of(&returns) })
        });
        let method = (text(1).unwrap_or_else(|| name.clone()), descriptor);
        Some(Callable { name, is_function: true, receiver, parameters, arguments, returns, read_only: false, method })
    }

    /// What the parameters in `field` of `message` take.
    fn arguments(&self, message: Message<'a>, field: u64) -> Vec<Argument> {
        let argument = |argument: Message<'a>| {
            let repeated = self.type_at(argument, 4, 6, 0);
            Argument {
                name: argument.number(2).map(|name| self.names.text(name)).unwrap_or_default(),
                is_optional: argument.number(1).unwrap_or(0) & 2 != 0,
                is_variadic: repeated.is_some(),
                names: self.names_in_function(argument),
                type_: repeated.or_else(|| self.type_at(argument, 3, 5, 0)).unwrap_or_default(),
            }
        };
        message.messages(field).map(argument).collect()
    }

    fn property(&self, property: Message<'a>) -> Option<Callable> {
        let flags = property.number(11).unwrap_or(518);
        if !is_public(flags) {
            return None;
        }
        let mut scope = self.clone();
        let parameters = scope.declare(property.messages(4));
        Some(Callable {
            name: self.names.text(property.number(2)?),
            is_function: false,
            receiver: scope.type_at(property, 5, 10, 0),
            parameters,
            arguments: Vec::new(),
            returns: scope.type_at(property, 3, 9, 0)?,
            read_only: flags & 0x100 == 0,
            method: Default::default(),
        })
    }
}

fn is_public(flags: u64) -> bool {
    (flags >> 1) & 7 == 3
}

/// The descriptor of `type_`, where one that is not written can be guessed: a
/// class without arguments.
fn descriptor_of(type_: &str) -> String {
    let name = type_.trim_end_matches('?').split('<').next().unwrap_or_default();
    if let Some((letter, _)) = PRIMITIVES.iter().find(|(_, primitive)| name.strip_prefix("kotlin.") == Some(primitive)) {
        return letter.to_string();
    }
    if let Some(element) = name.strip_prefix("kotlin.").and_then(|name| name.strip_suffix("Array"))
        && let Some((letter, _)) = PRIMITIVES.iter().find(|(_, primitive)| *primitive == element)
    {
        return format!("[{letter}");
    }
    if let Some(count) = name.strip_prefix(SUSPEND_FUNCTION).and_then(|count| count.parse::<usize>().ok()) {
        return format!("Lkotlin/jvm/functions/Function{};", count + 1);
    }
    if let Some(function) = name.strip_prefix("kotlin.").filter(|name| name.starts_with("Function")) {
        return format!("Lkotlin/jvm/functions/{function};");
    }
    let name = java_name(name).unwrap_or(name);
    // A nested class's `$` aside: such a descriptor is written.
    format!("L{};", name.replace('.', "/"))
}

const PRIMITIVES: &[(char, &str)] = &[
    ('B', "Byte"), ('C', "Char"), ('D', "Double"), ('F', "Float"), ('I', "Int"), ('J', "Long"), ('S', "Short"),
    ('Z', "Boolean"),
];

/// A message of Protocol Buffers: numbered fields, in any order, some repeated.
#[derive(Clone, Copy)]
struct Message<'a>(&'a [u8]);

enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

impl<'a> Message<'a> {
    /// Up to the first field that cannot be read.
    fn fields(self) -> impl Iterator<Item = (u64, Value<'a>)> {
        let mut reader = Reader { bytes: self.0 };
        std::iter::from_fn(move || {
            let key = reader.number()?;
            let value = match key & 7 {
                0 => Value::Number(reader.number()?),
                1 => Value::Bytes(reader.take(8)?),
                2 => {
                    let length = reader.number()?;
                    Value::Bytes(reader.take(length)?)
                }
                5 => Value::Bytes(reader.take(4)?),
                _ => return None,
            };
            Some((key >> 3, value))
        })
    }

    fn all_bytes(self, field: u64) -> impl Iterator<Item = &'a [u8]> {
        self.fields().filter_map(move |(number, value)| match value {
            Value::Bytes(bytes) if number == field => Some(bytes),
            _ => None,
        })
    }

    fn bytes(self, field: u64) -> Option<&'a [u8]> {
        self.all_bytes(field).last()
    }

    fn messages(self, field: u64) -> impl Iterator<Item = Message<'a>> {
        self.all_bytes(field).map(Message)
    }

    fn message(self, field: u64) -> Option<Message<'a>> {
        self.bytes(field).map(Message)
    }

    fn texts(self, field: u64) -> Vec<String> {
        self.all_bytes(field).map(|text| String::from_utf8_lossy(text).into_owned()).collect()
    }

    fn number(self, field: u64) -> Option<u64> {
        let numbers = self.fields().filter_map(|(number, value)| match value {
            Value::Number(value) if number == field => Some(value),
            _ => None,
        });
        numbers.last()
    }

    /// Those of a repeated field, one by one or packed together.
    fn numbers(self, field: u64) -> Vec<u64> {
        let mut numbers = Vec::new();
        for (_, value) in self.fields().filter(|(number, _)| *number == field) {
            match value {
                Value::Number(number) => numbers.push(number),
                Value::Bytes(bytes) => {
                    let mut packed = Reader { bytes };
                    numbers.extend(std::iter::from_fn(|| packed.number()));
                }
            }
        }
        numbers
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: u64) -> Option<&'a [u8]> {
        let (taken, rest) = self.bytes.split_at_checked(length.try_into().ok()?)?;
        self.bytes = rest;
        Some(taken)
    }

    /// Seven bits in each byte, the lowest first.
    fn number(&mut self) -> Option<u64> {
        let mut number = 0;
        for at in 0..10 {
            let byte = self.take(1)?[0];
            number |= u64::from(byte & 0x7f) << (7 * at);
            if byte & 0x80 == 0 {
                return Some(number);
            }
        }
        None
    }
}

#[cfg(test)]
#[path = "kotlin_metadata_test.rs"]
mod kotlin_metadata_test;
