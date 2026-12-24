//! Class files, jars and a JDK made up for tests: what `javac`, `jar` and
//! `jlink` would write, as far as it is read here.

use std::io::Write;
use std::path::Path;

use crate::class_file::{ABSTRACT, INTERFACE, PUBLIC, STATIC, SYNTHETIC, VARARGS};

/// The class of `java`, a line `[hidden] [functional] [interface] <name> [signature]`,
/// then one for each member: `[static] [abstract] [private] [varargs] [synthetic] <name>[(<parameter>,...)] <signature>`,
/// where the signature of a method starts with `(` or `<`, and `type <name>`
/// for a type declared inside.
pub(crate) fn class(java: &str) -> Vec<u8> {
    let mut constants = Constants::default();
    let mut lines = java.trim().lines().map(str::trim);
    let head: Vec<&str> = lines.next().unwrap().split(' ').collect();
    let (is_public, head) = if head[0] == "hidden" { (false, &head[1..]) } else { (true, &head[..]) };
    let (is_functional, head) = if head[0] == "functional" { (true, &head[1..]) } else { (false, head) };
    let (is_interface, head) = if head[0] == "interface" { (true, &head[1..]) } else { (false, head) };
    let name = head[0];
    let (mut fields, mut methods, mut nested) = (Vec::new(), Vec::new(), Vec::new());
    for line in lines {
        if let Some(simple) = line.strip_prefix("type ") {
            let inner = constants.class(&format!("{name}${simple}"));
            nested.push([inner, 0, constants.text(simple), PUBLIC | STATIC]);
            continue;
        }
        let (words, signature) = line.rsplit_once(' ').unwrap();
        let mut access = PUBLIC;
        let mut member = "";
        for word in words.split(' ') {
            match word {
                "static" => access |= STATIC,
                "abstract" => access |= ABSTRACT,
                "private" => access &= !PUBLIC,
                "varargs" => access |= VARARGS,
                "synthetic" => access |= SYNTHETIC,
                _ => member = word,
            }
        }
        let is_method = signature.starts_with(['(', '<']);
        let mut bytes = Vec::new();
        let (member, names) = member.strip_suffix(')').and_then(|member| member.split_once('(')).unwrap_or((member, ""));
        let names: Vec<&str> = names.split(',').filter(|name| !name.is_empty()).collect();
        // The descriptor is not looked at when there is a signature.
        let count = 1 + u16::from(!names.is_empty());
        let numbers = [access, constants.text(member), constants.text("()V"), count, constants.text("Signature")];
        numbers.iter().for_each(|number| bytes.extend(number.to_be_bytes()));
        bytes.extend(2u32.to_be_bytes());
        bytes.extend(constants.text(signature).to_be_bytes());
        if !names.is_empty() {
            bytes.extend(constants.text("MethodParameters").to_be_bytes());
            bytes.extend((1 + names.len() as u32 * 4).to_be_bytes());
            bytes.push(names.len() as u8);
            for name in names {
                bytes.extend(constants.text(name).to_be_bytes());
                bytes.extend([0, 0]);
            }
        }
        if is_method { &mut methods } else { &mut fields }.push(bytes);
    }

    let mut body = Vec::new();
    let access = if is_public { PUBLIC } else { 0 } | if is_interface { INTERFACE } else { 0 };
    let superclass = if name == "java/lang/Object" { 0 } else { constants.class("java/lang/Object") };
    for number in [access, constants.class(name), superclass, 0] {
        body.extend(number.to_be_bytes());
    }
    for members in [fields, methods] {
        body.extend((members.len() as u16).to_be_bytes());
        body.extend(members.concat());
    }
    body.extend((1 + head.get(1).map_or(0, |_| 1u16) + u16::from(is_functional)).to_be_bytes());
    if is_functional {
        body.extend(constants.text("RuntimeVisibleAnnotations").to_be_bytes());
        body.extend(6u32.to_be_bytes());
        body.extend(1u16.to_be_bytes());
        body.extend(constants.text("Ljava/lang/FunctionalInterface;").to_be_bytes());
        body.extend(0u16.to_be_bytes());
    }
    if let Some(signature) = head.get(1) {
        body.extend(constants.text("Signature").to_be_bytes());
        body.extend(2u32.to_be_bytes());
        body.extend(constants.text(signature).to_be_bytes());
    }
    body.extend(constants.text("InnerClasses").to_be_bytes());
    body.extend((2 + nested.len() as u32 * 8).to_be_bytes());
    body.extend((nested.len() as u16).to_be_bytes());
    nested.concat().iter().for_each(|number| body.extend(number.to_be_bytes()));

    let mut class = 0xCAFE_BABEu32.to_be_bytes().to_vec();
    class.extend([0, 0, 0, 52]);
    class.extend((constants.count + 1).to_be_bytes());
    class.extend(constants.bytes);
    class.extend(body);
    class
}

#[derive(Default)]
struct Constants {
    bytes: Vec<u8>,
    count: u16,
}

impl Constants {
    fn add(&mut self, kind: u8, content: &[&[u8]]) -> u16 {
        self.bytes.push(kind);
        self.bytes.extend(content.concat());
        self.count += 1;
        self.count
    }

    fn text(&mut self, text: &str) -> u16 {
        self.add(1, &[&(text.len() as u16).to_be_bytes(), text.as_bytes()])
    }

    fn class(&mut self, name: &str) -> u16 {
        // A long before it, which takes two places.
        self.add(5, &[&[0; 8]]);
        self.count += 1;
        let name = self.text(name);
        self.add(7, &[&name.to_be_bytes()])
    }
}

/// A jar at `path` with `entries`: the odd ones compressed.
pub(crate) fn jar(path: &Path, entries: &[(&str, &[u8])]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut jar = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (at, (name, content)) in entries.iter().enumerate() {
        let method = if at % 2 == 0 { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
        jar.start_file(*name, zip::write::SimpleFileOptions::default().compression_method(method)).unwrap();
        jar.write_all(content).unwrap();
    }
    jar.set_comment("a comment after the end").unwrap();
    jar.finish().unwrap();
}

/// A JDK of `release` at `home`, whose module `java.base` has `classes`, each
/// given to `class`.
pub(crate) fn jdk(home: &Path, release: u32, classes: &[&str]) {
    std::fs::create_dir_all(home.join("lib")).unwrap();
    std::fs::write(home.join("release"), format!("JAVA_VERSION=\"{release}.0.1\"\n")).unwrap();
    let mut files = Vec::new();
    for java in classes {
        let name = java.split_whitespace().find(|word| word.contains('/')).unwrap();
        files.push((name, class(java)));
    }
    std::fs::write(home.join("lib").join("modules"), jimage(&files)).unwrap();
}

/// `lib/modules` with `classes` in the module `java.base`.
pub(crate) fn jimage(classes: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut strings = vec![0];
    let mut string = |text: &str| {
        let at = strings.len() as u32;
        strings.extend(text.bytes());
        strings.push(0);
        at
    };
    let module = string("java.base");
    // Each with its name's parts and content.
    let mut files: Vec<(String, [u32; 4], Vec<u8>)> = Vec::new();
    for (class, content) in classes {
        let (package, name) = class.rsplit_once('/').unwrap();
        let parts = [module, string(package), string(name), string("class")];
        files.push((format!("/java.base/{class}.class"), parts, content.clone()));
        let dotted = package.replace('/', ".");
        let name = format!("/packages/{dotted}");
        if !files.iter().any(|(known, ..)| *known == name) {
            let (base, extension) = dotted.rsplit_once('.').unwrap();
            // Another module has the package too, without a class in it.
            let modules = [1, string("java.empty"), 0, module].map(u32::to_ne_bytes).concat();
            files.push((name, [string("packages"), 0, string(base), string(extension)], modules));
        }
    }

    // Odd, as no seed tells some names apart in an even number of slots.
    let slot_count = files.len() * 2 + 1;
    let count = slot_count as u32;
    let (mut redirects, mut order) = (vec![0i32; slot_count], vec![usize::MAX; slot_count]);
    let mut by_slot: Vec<Vec<usize>> = vec![Vec::new(); slot_count];
    for (at, (name, ..)) in files.iter().enumerate() {
        by_slot[(super::jimage::hash(name, super::jimage::HASH_MULTIPLIER) as u32 % count) as usize].push(at);
    }
    let mut slots: Vec<usize> = (0..slot_count).collect();
    slots.sort_by_key(|slot| std::cmp::Reverse(by_slot[*slot].len()));
    for slot in slots {
        match &by_slot[slot][..] {
            [] => {}
            [only] => {
                let free = order.iter().position(|place| *place == usize::MAX).unwrap();
                order[free] = *only;
                redirects[slot] = -1 - free as i32;
            }
            several => {
                let places = |seed: i32| -> Vec<usize> {
                    several.iter().map(|at| (super::jimage::hash(&files[*at].0, seed) as u32 % count) as usize).collect()
                };
                let seed = (1..100_000).find(|seed| {
                    let places = places(*seed);
                    let all_apart = places.iter().enumerate().all(|(at, place)| !places[..at].contains(place));
                    all_apart && places.iter().all(|place| order[*place] == usize::MAX)
                });
                redirects[slot] = seed.unwrap();
                places(seed.unwrap()).into_iter().zip(several).for_each(|(place, at)| order[place] = *at);
            }
        }
    }

    let (mut contents, mut locations, mut offsets) = (Vec::<u8>::new(), Vec::<u8>::new(), vec![0u32; slot_count]);
    for (place, at) in order.into_iter().enumerate().filter(|(_, at)| *at != usize::MAX) {
        let (_, parts, content) = &files[at];
        offsets[place] = locations.len() as u32;
        let numbers = parts.iter().copied().chain([contents.len() as u32, 0, content.len() as u32]);
        for (kind, number) in numbers.enumerate().filter(|(_, number)| *number != 0) {
            locations.push(((kind as u8 + 1) << 3) | 3);
            locations.extend(number.to_be_bytes());
        }
        locations.push(0);
        contents.extend(content);
    }
    let header = [0xCAFE_DADA, 1 << 16, 0, files.len() as u32, count, locations.len() as u32, strings.len() as u32];
    let mut image: Vec<u8> = header.iter().flat_map(|number| number.to_ne_bytes()).collect();
    image.extend(redirects.iter().flat_map(|number| number.to_ne_bytes()));
    image.extend(offsets.iter().flat_map(|number| number.to_ne_bytes()));
    image.extend(locations);
    image.extend(strings);
    image.extend(contents);
    image
}

/// The class Kotlin makes of a file or a part of one, called `name`, that
/// declares `declarations` as `Metadata::members` reads them, and `typealias Name`. `deprecated` are
/// the methods marked so, by name and descriptor, and whether they are hidden.
pub(crate) fn kotlin_file(name: &str, declarations: &str, deprecated: &[(&str, &str, bool)]) -> Vec<u8> {
    let mut metadata = Metadata::default();
    let (aliases, members): (Vec<&str>, Vec<&str>) = lines(declarations).into_iter().partition(|line| line.starts_with("typealias "));
    let mut package = metadata.members(&members, [3, 4], &[]);
    for alias in aliases {
        let name = metadata.text(alias.trim_start_matches("typealias "));
        package.extend(field(5, &number(2, name)));
    }
    with_metadata(name, 2, metadata.strings, package, deprecated)
}

/// The class Kotlin makes of the class `declaration`, written as
/// `kotlin_builtins` has them, with its `constructor(Type)`s and `class fun` for
/// a `fun interface`, by the name of its file. The class file itself
/// tells of none of its members.
pub(crate) fn kotlin_class(name: &str, declaration: &str) -> Vec<u8> {
    let mut metadata = Metadata::default();
    let class = metadata.class_message(&lines(declaration));
    with_metadata(name, 1, metadata.strings, class, &[])
}

/// A `.kotlin_module` that names `classes` by their files, all in packages.
pub(crate) fn kotlin_module(classes: &[&str]) -> Vec<u8> {
    let parts = classes.iter().map(|class| {
        let (package, name) = class.rsplit_once('/').unwrap();
        field(1, &[field(1, package.replace('/', ".").as_bytes()), field(2, name.as_bytes())].concat())
    });
    let header = [3u32, 2, 0, 0, 0].iter().flat_map(|number| number.to_be_bytes());
    header.chain(parts.collect::<Vec<_>>().concat()).collect()
}

/// A class file called `name` with the `@Metadata` of `kind` that holds
/// `message`.
fn with_metadata(name: &str, kind: u32, strings: Vec<String>, message: Vec<u8>, deprecated: &[(&str, &str, bool)]) -> Vec<u8> {
    // One record for all of the strings, that says to take each as it is.
    let table = field(1, &number(1, strings.len() as u64));
    let data = [vec![0], varint(table.len() as u64), table, message].concat();

    let mut constants = Constants::default();
    let mut body = Vec::new();
    for number in [PUBLIC, constants.class(name), constants.class("java/lang/Object"), 0, 0, deprecated.len() as u16] {
        body.extend(number.to_be_bytes());
    }
    for (method, descriptor, is_hidden) in deprecated {
        let access = STATIC | if *is_hidden { SYNTHETIC } else { 0 };
        let numbers = [access, constants.text(method), constants.text(descriptor), 1, constants.text("Deprecated"), 0, 0];
        numbers.iter().for_each(|number| body.extend(number.to_be_bytes()));
    }
    let mut annotation = Vec::new();
    for number in [1, constants.text("Lkotlin/Metadata;"), 3, constants.text("k")] {
        annotation.extend(number.to_be_bytes());
    }
    annotation.push(b'I');
    annotation.extend(constants.add(3, &[&kind.to_be_bytes()]).to_be_bytes());
    // Each byte is a character, written as class files do.
    let written = |byte: &u8| if matches!(byte, 1..=0x7f) { vec![*byte] } else { vec![0xc0 | byte >> 6, 0x80 | byte & 0x3f] };
    let data: Vec<u8> = data.iter().flat_map(written).collect();
    let strings: Vec<&[u8]> = strings.iter().map(|text| text.as_bytes()).collect();
    for (name, values) in [("d1", &[&data[..]][..]), ("d2", &strings[..])] {
        annotation.extend(constants.text(name).to_be_bytes());
        annotation.push(b'[');
        annotation.extend((values.len() as u16).to_be_bytes());
        for value in values {
            annotation.push(b's');
            annotation.extend(constants.add(1, &[&(value.len() as u16).to_be_bytes(), value]).to_be_bytes());
        }
    }
    body.extend(1u16.to_be_bytes());
    body.extend(constants.text("RuntimeVisibleAnnotations").to_be_bytes());
    body.extend((annotation.len() as u32).to_be_bytes());
    body.extend(annotation);

    let mut class = 0xCAFE_BABEu32.to_be_bytes().to_vec();
    class.extend([0, 0, 0, 52]);
    class.extend((constants.count + 1).to_be_bytes());
    class.extend(constants.bytes);
    class.extend(body);
    class
}

/// A `.kotlin_builtins` file of `classes`, each a line
/// `class kotlin.collections.List<E> : kotlin.collections.Collection<E>`, its
/// supertypes with ` & ` between them, and then its members. What comes before
/// the first is declared outside of any.
pub(crate) fn kotlin_builtins(classes: &str) -> Vec<u8> {
    let mut metadata = Metadata { qualified: Some(Vec::new()), ..Metadata::default() };
    let lines = lines(classes);
    let mut messages = Vec::new();
    for class in lines.chunk_by(|_, line| !line.starts_with("class ")) {
        messages.extend(match class[0].starts_with("class ") {
            true => field(4, &metadata.class_message(class)),
            false => field(3, &metadata.members(class, [3, 4], &[])),
        });
    }
    let strings: Vec<u8> = metadata.strings.iter().flat_map(|text| field(1, text.as_bytes())).collect();
    let name = |(outer, name): &(Option<u64>, u64)| {
        field(1, &[outer.map_or(Vec::new(), |outer| number(1, outer)), number(2, *name)].concat())
    };
    let names: Vec<u8> = metadata.qualified.iter().flatten().flat_map(name).collect();
    [vec![0, 0, 0, 1, 0, 0, 0, 1], field(1, &strings), field(2, &names), messages].concat()
}

fn lines(text: &str) -> Vec<&str> {
    text.trim().lines().map(str::trim).collect()
}

/// Writes declarations as Kotlin's compiler does.
#[derive(Default)]
struct Metadata {
    strings: Vec<String>,
    /// Those of a `.kotlin_builtins` file: each with the one it is inside of.
    qualified: Option<Vec<(Option<u64>, u64)>>,
}

impl Metadata {
    /// The class of `lines`, the first of which names it.
    fn class_message(&mut self, lines: &[&str]) -> Vec<u8> {
        let head = lines[0].strip_prefix("class ").unwrap();
        let (head, is_function) = head.strip_prefix("fun ").map_or((head, false), |head| (head, true));
        let (head, supertypes) = head.split_once(" : ").unwrap_or((head, ""));
        let (name, parameters) = head.split_once('<').unwrap_or((head, ""));
        let parameters: Vec<&str> = parameters.trim_end_matches('>').split(", ").filter(|name| !name.is_empty()).collect();
        let mut message = number(3, self.class(name));
        if is_function {
            // Public, abstract and an interface.
            message.extend(number(1, 3 << 1 | 2 << 4 | 1 << 6 | 1 << 14));
        }
        message.extend(self.parameters(5, &parameters, &[]));
        for supertype in supertypes.split(" & ").filter(|supertype| !supertype.is_empty()) {
            message.extend(field(6, &self.type_(supertype, &parameters)));
        }
        let (constructors, members): (Vec<&str>, Vec<&str>) = lines[1..].iter().partition(|line| line.starts_with("constructor("));
        for constructor in constructors {
            let arguments = constructor.trim_start_matches("constructor(").trim_end_matches(')');
            message.extend(field(8, &self.arguments(2, arguments, &parameters)));
        }
        message.extend(self.members(&members, [9, 10], &parameters));
        message
    }

    fn text(&mut self, text: &str) -> u64 {
        let at = self.strings.iter().position(|known| known == text).unwrap_or_else(|| {
            self.strings.push(text.to_string());
            self.strings.len() - 1
        });
        at as u64
    }

    fn class(&mut self, name: &str) -> u64 {
        if self.qualified.is_none() {
            let types = name.find(char::is_uppercase).unwrap();
            return self.text(&(name[..types].replace('.', "/") + &name[types..]));
        }
        let mut outer = None;
        for part in name.split('.') {
            let part = (outer, self.text(part));
            let qualified = self.qualified.as_mut().unwrap();
            let at = qualified.iter().position(|known| *known == part).unwrap_or_else(|| {
                qualified.push(part);
                qualified.len() - 1
            });
            outer = Some(at as u64);
        }
        outer.unwrap()
    }

    /// `[private] fun <T : Bound> Receiver.name(Type, Type =, vararg Type): Type`
    /// and `val Receiver.name: Type`, every type in full. What follows ` = ` is
    /// the function's name and descriptor in the class file.
    fn members(&mut self, lines: &[&str], [functions, properties]: [u64; 2], outer: &[&str]) -> Vec<u8> {
        let mut message = Vec::new();
        for line in lines {
            let (line, method) = line.split_once(" = ").map_or((*line, None), |(line, method)| (line, Some(method)));
            let is_private = line.starts_with("private ");
            let line = line.trim_start_matches("private ");
            let (keyword, rest) = line.split_once(' ').unwrap();
            let (declared, rest) = match rest.strip_prefix('<') {
                Some(rest) => rest.split_once("> ").unwrap(),
                None => ("", rest),
            };
            let declared: Vec<&str> = declared.split(", ").filter(|name| !name.is_empty()).collect();
            let names = declared.iter().map(|declared| declared.split(" : ").next().unwrap());
            let known: Vec<&str> = outer.iter().copied().chain(names).collect();
            let is_function = keyword == "fun";
            let (head, returns) = rest.rsplit_once(": ").unwrap();
            let (head, arguments) = if is_function { head.split_once('(').unwrap() } else { (head, "") };
            let (receiver, name) = head.rsplit_once('.').unwrap_or(("", head));

            let mut member = number(2, self.text(name));
            member.extend(self.parameters(4, &declared, outer));
            member.extend(field(3, &self.type_(returns, &known)));
            if !receiver.is_empty() {
                member.extend(field(5, &self.type_(receiver, &known)));
            }
            member.extend(self.arguments(6, arguments.trim_end_matches(')'), &known));
            let public = 3 << 1;
            let is_var = if keyword == "var" { 0x100 } else { 0 };
            member.extend(number(if is_function { 9 } else { 11 }, if is_private { 2 } else { public | is_var }));
            if let Some((name, _)) = method.and_then(|method| method.split_once('(')) {
                let descriptor = &method.unwrap()[name.len()..];
                let signature = [number(1, self.text(name)), number(2, self.text(descriptor))].concat();
                member.extend(field(100, &signature));
            }
            message.extend(field(if is_function { functions } else { properties }, &member));
        }
        message
    }

    /// `Type, Type =, vararg Type`
    fn arguments(&mut self, at: u64, arguments: &str, known: &[&str]) -> Vec<u8> {
        let mut message = Vec::new();
        for argument in split(arguments) {
            let type_ = argument.trim_start_matches("vararg ").trim_end_matches(" =");
            let mut value = [number(1, if argument.ends_with(" =") { 2 } else { 0 }), number(2, self.text("a"))].concat();
            value.extend(field(3, &self.type_(type_, known)));
            if argument.starts_with("vararg ") {
                value.extend(field(4, &self.type_(type_, known)));
            }
            message.extend(field(at, &value));
        }
        message
    }

    /// `T : Bound`, numbered after those of the class around.
    fn parameters(&mut self, at: u64, declared: &[&str], outer: &[&str]) -> Vec<u8> {
        let names = declared.iter().map(|declared| declared.split(" : ").next().unwrap());
        let known: Vec<&str> = outer.iter().copied().chain(names).collect();
        let mut message = Vec::new();
        for (index, declared) in declared.iter().enumerate() {
            let (name, bound) = declared.split_once(" : ").unwrap_or((declared, ""));
            let mut parameter = [number(1, (outer.len() + index) as u64), number(2, self.text(name))].concat();
            if !bound.is_empty() {
                parameter.extend(field(5, &self.type_(bound, &known)));
            }
            message.extend(field(at, &parameter));
        }
        message
    }

    /// `kotlin.Function1<this T, R>` is a `T.() -> R`,
    /// `kotlin.Function1<at: T, R>` an `(at: T) -> R`, and what starts with
    /// `suspend ` a function that is one.
    fn type_(&mut self, written: &str, parameters: &[&str]) -> Vec<u8> {
        let nullable = if written.ends_with('?') { number(3, 1) } else { Vec::new() };
        let written = written.trim_end_matches('?');
        if let Some(function) = written.strip_prefix("suspend ") {
            return [number(1, 1), self.type_(function, parameters), nullable].concat();
        }
        let (name, arguments) = written.split_once('<').unwrap_or((written, ""));
        let mut message = match parameters.iter().position(|parameter| *parameter == name) {
            Some(at) => number(7, at as u64),
            None => number(6, self.class(name)),
        };
        for argument in split(arguments.strip_suffix('>').unwrap_or(arguments)) {
            let (projection, type_) = match argument.split_once(' ') {
                Some(("in", type_)) => (0, type_),
                Some(("out", type_)) => (1, type_),
                Some(("this", type_)) => {
                    let mark = number(1, self.class("kotlin.ExtensionFunctionType"));
                    message.extend(field(100, &mark));
                    (2, type_)
                }
                Some((name, type_)) if name.ends_with(':') => (2, type_),
                _ => (2, argument),
            };
            message.extend(field(2, &match argument {
                "*" => number(1, 3),
                _ => {
                    let mut type_ = self.type_(type_, parameters);
                    if let Some((name, _)) = argument.split_once(": ") {
                        let text = field(2, &[number(1, 9), number(5, self.text(name))].concat());
                        let mark = [number(1, self.class("kotlin.ParameterName")), field(2, &text)].concat();
                        type_.extend(field(100, &mark));
                    }
                    [number(1, projection), field(2, &type_)].concat()
                }
            }));
        }
        message.extend(nullable);
        message
    }
}

/// `text` at each `, ` outside of `<>`.
fn split(text: &str) -> Vec<&str> {
    let mut depth = 0;
    let parts = text.split(move |c| {
        depth += match c {
            '<' => 1,
            '>' => -1,
            _ => 0,
        };
        c == ',' && depth == 0
    });
    parts.map(str::trim).filter(|part| !part.is_empty()).collect()
}

fn varint(mut number: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    while number > 0x7f {
        bytes.push(number as u8 | 0x80);
        number >>= 7;
    }
    bytes.push(number as u8);
    bytes
}

fn number(at: u64, number: u64) -> Vec<u8> {
    [varint(at << 3), varint(number)].concat()
}

fn field(at: u64, content: &[u8]) -> Vec<u8> {
    [varint(at << 3 | 2), varint(content.len() as u64), content.to_vec()].concat()
}

/// A small `kotlin-stdlib` in `directory`.
pub(crate) fn kotlin_stdlib(directory: &Path) -> std::path::PathBuf {
    let types = kotlin_builtins(
        "fun <T> arrayOf(vararg T): kotlin.Array<T>
        class kotlin.Any
        fun equals(kotlin.Any?): kotlin.Boolean
        fun toString(): kotlin.String
        class kotlin.Comparable<T>
        fun compareTo(T): kotlin.Int
        class kotlin.CharSequence
        val length: kotlin.Int
        class kotlin.String : kotlin.Comparable<kotlin.String> & kotlin.CharSequence
        fun get(kotlin.Int): kotlin.Char
        fun toString(): kotlin.String
        class kotlin.String.Companion
        class kotlin.Int : kotlin.Comparable<kotlin.Int>
        fun plus(kotlin.Int): kotlin.Int
        class kotlin.Int.Companion
        val MAX_VALUE: kotlin.Int",
    );
    let collections = kotlin_builtins(
        "class kotlin.collections.Iterable<T>
        fun iterator(): kotlin.collections.Iterator<T>
        class kotlin.collections.Iterator<T>
        fun next(): T
        class kotlin.collections.Collection<E> : kotlin.collections.Iterable<E>
        val size: kotlin.Int
        class kotlin.collections.MutableCollection<E> : kotlin.collections.Collection<E>
        fun add(E): kotlin.Boolean
        class kotlin.collections.List<E> : kotlin.collections.Collection<E>
        fun get(kotlin.Int): E
        class kotlin.collections.MutableList<E> : kotlin.collections.List<E> & kotlin.collections.MutableCollection<E>
        fun removeAt(kotlin.Int): E
        class kotlin.collections.Map<K, V>
        fun get(K): V?
        val entries: kotlin.collections.Set<kotlin.collections.Map.Entry<K, V>>
        class kotlin.collections.MutableMap<K, V> : kotlin.collections.Map<K, V>
        fun put(K, V): V?
        class kotlin.collections.Map.Entry<K, V>
        val key: K
        fun component1(): K",
    );
    let standard = kotlin_file(
        "kotlin/StandardKt__StandardKt",
        "fun <T, R> T.let(kotlin.Function1<T, R>): R
        fun kotlin.Any?.hash(): kotlin.Int
        fun <A, B> A.to(B): kotlin.collections.Map.Entry<A, B>
        fun printed(kotlin.Any?): kotlin.Unit
        fun <T> held(kotlin.Function0<T>): T
        fun <T> listOf(T): kotlin.collections.List<T>
        fun <T> listOf(vararg T): kotlin.collections.List<T>
        fun gone(): kotlin.Int = gone()I",
        &[("gone", "()I", true)],
    );
    let ranges = kotlin_file("kotlin/ranges/RangesKt", "fun <T : kotlin.Comparable<T>> T.atLeast(T): T", &[]);
    let texts = kotlin_file(
        "kotlin/text/StringsKt__StringsKt",
        "fun kotlin.CharSequence.trim(): kotlin.CharSequence
        fun kotlin.String.trim(): kotlin.String
        fun kotlin.String.trim(kotlin.Function1<kotlin.Char, kotlin.Boolean>): kotlin.String
        fun kotlin.CharSequence.split(vararg kotlin.String, kotlin.Boolean =): kotlin.collections.List<kotlin.String>
        val kotlin.CharSequence.lastIndex: kotlin.Int
        fun kotlin.String.toUpperCase(): kotlin.String
        fun kotlin.String.gone(): kotlin.String
        fun kotlin.String.Companion.format(kotlin.String, vararg kotlin.Any?): kotlin.String
        fun <C : kotlin.CharSequence> C.each(kotlin.Int): C",
        &[("toUpperCase", "(Ljava/lang/String;)Ljava/lang/String;", false), ("gone", "(Ljava/lang/String;)Ljava/lang/String;", true)],
    );
    let lists = kotlin_file(
        "kotlin/collections/CollectionsKt___CollectionsKt",
        "fun <T> kotlin.collections.Iterable<T>.filter(kotlin.Function1<T, kotlin.Boolean>): kotlin.collections.List<T>
        fun <T, R> kotlin.collections.Iterable<T>.map(kotlin.Function1<T, R>): kotlin.collections.List<R>
        fun <T> kotlin.collections.List<T>.firstOrNull(): T?
        fun <T> kotlin.collections.Iterable<T?>.filterNotNull(): kotlin.collections.List<T>
        fun <T> kotlin.collections.Iterable<kotlin.collections.Iterable<T>>.flatten(): kotlin.collections.List<T>
        fun kotlin.collections.Iterable<kotlin.Int>.sum(): kotlin.Int
        fun <T : kotlin.Comparable<T>> kotlin.collections.Iterable<T>.sorted(): kotlin.collections.List<T>
        fun <T, C : kotlin.collections.Iterable<T>> C.onEach(kotlin.Function1<T, kotlin.Unit>): C
        fun <T> kotlin.collections.List<T>.component1(): T",
        &[],
    );
    let elsewhere = kotlin_file("kotlin/io/path/PathsKt", "fun kotlin.String.asPath(): kotlin.String", &[]);
    let path = directory.join("kotlin-stdlib-2.0.0.jar");
    let entries: [(&str, &[u8]); 9] = [
        ("kotlin/kotlin.kotlin_builtins", &types),
        ("kotlin/collections/collections.kotlin_builtins", &collections),
        ("kotlin/StandardKt__StandardKt.class", &standard),
        ("kotlin/ranges/RangesKt.class", &ranges),
        ("kotlin/text/StringsKt__StringsKt.class", &texts),
        ("kotlin/collections/CollectionsKt___CollectionsKt.class", &lists),
        ("kotlin/io/path/PathsKt.class", &elsewhere),
        ("kotlin/text/BrokenKt.class", b"\xca\xfe\xba\xbe"),
        ("META-INF/MANIFEST.MF", b""),
    ];
    jar(&path, &entries);
    path
}
