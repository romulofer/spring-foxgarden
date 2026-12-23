//! Class files, jars and a JDK made up for tests: what `javac`, `jar` and
//! `jlink` would write, as far as it is read here.

use std::io::Write;
use std::path::Path;

use crate::class_file::{INTERFACE, PUBLIC, STATIC, SYNTHETIC, VARARGS};

/// The class of `java`, a line `[interface] <name> [signature]`, then one for
/// each member: `[static] [private] [varargs] [synthetic] <name> <signature>`,
/// where the signature of a method starts with `(` or `<`, and `type <name>`
/// for a type declared inside.
pub(crate) fn class(java: &str) -> Vec<u8> {
    let mut constants = Constants::default();
    let mut lines = java.trim().lines().map(str::trim);
    let head: Vec<&str> = lines.next().unwrap().split(' ').collect();
    let (is_interface, head) = if head[0] == "interface" { (true, &head[1..]) } else { (false, &head[..]) };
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
                "private" => access &= !PUBLIC,
                "varargs" => access |= VARARGS,
                "synthetic" => access |= SYNTHETIC,
                _ => member = word,
            }
        }
        let is_method = signature.starts_with(['(', '<']);
        let mut bytes = Vec::new();
        // The descriptor is not looked at when there is a signature.
        let numbers = [access, constants.text(member), constants.text("()V"), 1, constants.text("Signature")];
        numbers.iter().for_each(|number| bytes.extend(number.to_be_bytes()));
        bytes.extend(2u32.to_be_bytes());
        bytes.extend(constants.text(signature).to_be_bytes());
        if is_method { &mut methods } else { &mut fields }.push(bytes);
    }

    let mut body = Vec::new();
    let access = PUBLIC | if is_interface { INTERFACE } else { 0 };
    let superclass = if name == "java/lang/Object" { 0 } else { constants.class("java/lang/Object") };
    for number in [access, constants.class(name), superclass, 0] {
        body.extend(number.to_be_bytes());
    }
    for members in [fields, methods] {
        body.extend((members.len() as u16).to_be_bytes());
        body.extend(members.concat());
    }
    body.extend((1 + head.get(1).map_or(0, |_| 1u16)).to_be_bytes());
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
