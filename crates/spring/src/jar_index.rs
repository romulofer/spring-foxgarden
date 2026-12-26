//! Where the classes of many jars are, found in one lookup. Opening a jar takes
//! milliseconds, too many for the few a typed `.` may need, so their tables of
//! contents are read once and one number is kept of each name.

use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::fs::File;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use flate2::read::DeflateDecoder;

use crate::class_names::is_offered;

#[derive(Default)]
pub(crate) struct JarIndex {
    jars: Vec<PathBuf>,
    /// By `name`. Of one that several jars have, the first jar's comes first.
    classes: Vec<Entry>,
    /// Those a file may import, until they are taken.
    names: Vec<String>,
    /// The packages of all, until they are taken.
    packages: HashSet<Box<str>>,
    /// The files that say which classes hold what Kotlin declares outside of
    /// any.
    kotlin_modules: Vec<Entry>,
}

struct Entry {
    /// The hash of the class's name.
    name: u64,
    jar: u32,
    /// Where its header in the jar is.
    header: u32,
    compressed_size: u32,
    is_compressed: bool,
}

const END_SIGNATURE: &[u8] = b"PK\x05\x06";
const END_SIZE: usize = 22;
const ENTRY_SIGNATURE: &[u8] = b"PK\x01\x02";
const ENTRY_SIZE: usize = 46;
const HEADER_SIZE: usize = 30;
/// Far above any class.
const MAX_CLASS_SIZE: u64 = 16 << 20;

impl JarIndex {
    /// The classes in `jars`. One that cannot be read is left out.
    pub fn of_jars(jars: impl IntoIterator<Item = PathBuf>) -> Self {
        let class = |entry: &str| entry.strip_suffix(".class").map(str::to_string);
        Self::new(jars, class)
    }

    /// The classes a JDK keeps of an older `release`, in its `lib/ct.sym`:
    /// `BCDEFG/java.base/java/util/List.sig` has the releases 11 to 16.
    pub fn of_older_release(ct_sym: PathBuf, release: u32) -> Self {
        let Some(release) = char::from_digit(release, 36).map(|digit| digit.to_ascii_uppercase()) else {
            return Self::default();
        };
        Self::new([ct_sym], |entry| {
            let (releases, path) = entry.strip_suffix(".sig")?.split_once('/')?;
            if !releases.contains(release) || releases.contains('-') {
                return None;
            }
            // JDKs before 12 have no modules here.
            let path = path.split_once('/').filter(|(module, _)| module.contains('.')).map_or(path, |(_, path)| path);
            Some(path.to_string())
        })
    }

    /// The sources a JDK has of its own classes, in its `lib/src.zip`, each by
    /// the class it is named after. Those of older ones have no modules.
    pub fn of_jdk_sources(src_zip: PathBuf) -> Self {
        let mut index = Self::new([src_zip], |entry| {
            let path = entry.strip_suffix(".java")?;
            let path = path.split_once('/').filter(|(module, _)| module.contains('.')).map_or(path, |(_, path)| path);
            (path.starts_with("java/") || path.starts_with("javax/")).then(|| path.to_string())
        });
        index.names = Vec::new();
        index
    }

    /// The Java sources of the libraries `jars` where they are on this computer,
    /// each by the class it is named after: Maven keeps them beside the jar, Gradle
    /// in a folder beside the jar's.
    pub fn of_library_sources(jars: &[PathBuf]) -> Self {
        let mut index = Self::new(jars.iter().filter_map(|jar| sources_of(jar)), |entry| entry.strip_suffix(".java").map(str::to_string));
        (index.names, index.packages) = (Vec::new(), HashSet::new());
        index
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    fn new(jars: impl IntoIterator<Item = PathBuf>, class_name: impl Fn(&str) -> Option<String>) -> Self {
        let mut index = Self::default();
        for jar in jars {
            if index.jars.contains(&jar) {
                continue;
            }
            let number = index.jars.len() as u32;
            let Some(found) = entries(&jar, number, &class_name, &mut index) else { continue };
            index.classes.extend(found);
            index.jars.push(jar);
        }
        index.classes.sort_by_key(|entry| (entry.name, entry.jar));
        index.classes.shrink_to_fit();
        index
    }

    /// The names of the classes a file may import, which it keeps no longer.
    pub fn take_names(&mut self) -> Vec<String> {
        std::mem::take(&mut self.names)
    }

    /// What has any class, `java/util`, not kept either.
    pub fn take_packages(&mut self) -> HashSet<Box<str>> {
        std::mem::take(&mut self.packages)
    }

    /// The content of each `META-INF/*.kotlin_module`.
    pub fn kotlin_modules(&self) -> impl Iterator<Item = Vec<u8>> {
        self.kotlin_modules.iter().filter_map(|entry| read(self.jars.get(entry.jar as usize)?, entry))
    }

    /// The class file of `class_name`, `java/util/Map$Entry`.
    pub fn class(&self, class_name: &str) -> Option<Vec<u8>> {
        let name = hash(class_name);
        let first = self.classes.partition_point(|entry| entry.name < name);
        let entry = self.classes.get(first).filter(|entry| entry.name == name)?;
        read(self.jars.get(entry.jar as usize)?, entry)
    }
}

/// `spring-core-7.0.jar`'s `spring-core-7.0-sources.jar`.
fn sources_of(jar: &Path) -> Option<PathBuf> {
    let name = format!("{}-sources.jar", jar.file_name()?.to_str()?.strip_suffix(".jar")?);
    let beside = jar.with_file_name(&name);
    if beside.is_file() {
        return Some(beside);
    }
    // `files-2.1/<group>/<name>/<version>/<hash of the file>/<file>`
    let version = jar.ancestors().nth(2).filter(|_| jar.ancestors().any(|folder| folder.ends_with("files-2.1")))?;
    let folders = std::fs::read_dir(version).ok()?.flatten();
    folders.map(|folder| folder.path().join(&name)).find(|sources| sources.is_file())
}

fn hash(name: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    hasher.finish()
}

/// What `jar`'s table of contents says of its classes, each named by
/// `class_name`. Adds to `index` the names of those a file may import, and the
/// jar's Kotlin modules.
fn entries(jar: &Path, number: u32, class_name: impl Fn(&str) -> Option<String>, index: &mut JarIndex) -> Option<Vec<Entry>> {
    let mut file = File::open(jar).ok()?;
    let length = file.metadata().ok()?.len();
    // The end record, followed by a comment of up to 64 KB.
    let tail_length = length.min(END_SIZE as u64 + u64::from(u16::MAX));
    let tail = read_at(&mut file, length - tail_length, tail_length)?;
    let end = tail.windows(END_SIGNATURE.len()).rposition(|bytes| bytes == END_SIGNATURE)?;
    let (size, start) = (u32_at(&tail, end + 12)?, u32_at(&tail, end + 16)?);
    let table = read_at(&mut file, start.into(), size.into())?;

    let mut entries = Vec::new();
    let mut at = 0;
    while table.get(at..)?.starts_with(ENTRY_SIGNATURE) {
        let length = |offset: usize| u16_at(&table, at + offset).map(usize::from);
        let (name_length, extra, comment) = (length(28)?, length(30)?, length(32)?);
        let name = table.get(at + ENTRY_SIZE..at + ENTRY_SIZE + name_length)?;
        let name = std::str::from_utf8(name).unwrap_or_default();
        let entry = |name: &str| {
            Some(Entry {
                name: hash(name),
                jar: number,
                header: u32_at(&table, at + 42)?,
                compressed_size: u32_at(&table, at + 20)?,
                is_compressed: length(10)? != 0,
            })
        };
        if let Some(name) = class_name(name) {
            entries.push(entry(&name)?);
            if let Some((package, _)) = name.rsplit_once('/').filter(|(package, _)| !index.packages.contains(*package)) {
                index.packages.insert(package.into());
            }
            if is_offered(&name) {
                index.names.push(name);
            }
        } else if name.starts_with("META-INF/") && name.ends_with(".kotlin_module") {
            index.kotlin_modules.push(entry(name)?);
        }
        at += ENTRY_SIZE + name_length + extra + comment;
    }
    Some(entries)
}

fn read(jar: &Path, entry: &Entry) -> Option<Vec<u8>> {
    let mut file = File::open(jar).ok()?;
    let header = read_at(&mut file, entry.header.into(), HEADER_SIZE as u64)?;
    let skipped = u64::from(u16_at(&header, 26)?) + u64::from(u16_at(&header, 28)?);
    let content = read_at(&mut file, u64::from(entry.header) + HEADER_SIZE as u64 + skipped, entry.compressed_size.into())?;
    if !entry.is_compressed {
        return Some(content);
    }
    let mut class = Vec::new();
    DeflateDecoder::new(&content[..]).take(MAX_CLASS_SIZE).read_to_end(&mut class).ok()?;
    Some(class)
}

fn read_at(file: &mut File, at: u64, length: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = Vec::new();
    file.take(length).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == length).then_some(bytes)
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
#[path = "jar_index_test.rs"]
mod jar_index_test;
