//! Kotlin's grammar, as `tree-sitter-kotlin-ng` compiles it but for one
//! thing: a member of a class needs neither a `;` nor a line break after it
//! where the class ends on its line (`class Own { val stock = 1 }`,
//! `companion object { const val LIMIT = 3 }`). The grammar takes that for an
//! error, and what an error leaves of the tree is of little use to anything
//! read from it.
//!
//! What ends a member is told by the scanner the grammar brings along, a
//! function its table points to. So the table is copied, and the copy points
//! to one that first looks for what the grammar's own does not tell: that a
//! member ends before a `}`.

use std::ffi::c_void;
use std::sync::OnceLock;
use tree_sitter_language::LanguageFn;

pub const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(kotlin) };

/// The one version of the table [`Table`] describes. Another one means that
/// the grammar was generated anew, and is then left as it is.
const ABI_VERSION: u32 = 14;

/// The scanner's tokens, by their places in the grammar's `externals`.
const SEMI: usize = 0;
const CLASS_MEMBER_SEMI: usize = 1;

type Scan = unsafe extern "C" fn(*mut c_void, *mut Lexer, *const bool) -> bool;

/// `TSLanguage` of the grammar's `tree_sitter/parser.h`, version 14: what is
/// not used here only by its size.
#[repr(C)]
#[derive(Clone, Copy)]
struct Table {
    version: u32,
    _counts: [u32; 8],
    _max_alias_sequence_length: u16,
    _tables: [*const c_void; 13],
    _lex_functions: [*const c_void; 2],
    _keyword_capture_token: u16,
    _scanner_tables: [*const c_void; 2],
    _create: *const c_void,
    _destroy: *const c_void,
    scan: Option<Scan>,
    _serialize: *const c_void,
    _deserialize: *const c_void,
    _primary_state_ids: *const c_void,
}

/// The beginning of `TSLexer`, all that is read of it.
#[repr(C)]
struct Lexer {
    lookahead: i32,
    result_symbol: u16,
    advance: unsafe extern "C" fn(*mut Lexer, bool),
    mark_end: unsafe extern "C" fn(*mut Lexer),
}

struct Patched {
    table: Table,
    scan: Scan,
}

// What the table points to is constant and compiled in.
unsafe impl Send for Patched {}
unsafe impl Sync for Patched {}

/// `None` where the grammar's table is not one this knows how to read.
fn patched() -> Option<&'static Patched> {
    static PATCHED: OnceLock<Option<Patched>> = OnceLock::new();
    PATCHED
        .get_or_init(|| {
            let own = tree_sitter_kotlin_ng::LANGUAGE.into_raw();
            // SAFETY: every version of the table starts with its number, and
            // the rest is read only once that number says how it is laid out.
            let table = unsafe {
                let own = own();
                if *own.cast::<u32>() != ABI_VERSION {
                    return None;
                }
                *own.cast::<Table>()
            };
            let scan = table.scan?;
            Some(Patched { table: Table { scan: Some(scan_with_ends_of_members), ..table }, scan })
        })
        .as_ref()
}

unsafe extern "C" fn kotlin() -> *const () {
    match patched() {
        Some(patched) => (&raw const patched.table).cast(),
        None => unsafe { tree_sitter_kotlin_ng::LANGUAGE.into_raw()() },
    }
}

/// The end of a member told here is an empty token where the member ends, like
/// the one a line break gives. Spaces are skipped, which the grammar's own
/// scanner would do as well, and it goes on from there when it is no `}` they
/// lead to. What it answers does not tell whether one does: it may have read
/// past a `?` and a line break by then, looking for a `?.`.
///
/// Where a statement may end too, the parser is recovering from an error, and
/// asks for everything there is.
unsafe extern "C" fn scan_with_ends_of_members(payload: *mut c_void, lexer: *mut Lexer, valid: *const bool) -> bool {
    let Some(patched) = patched() else { return false };
    // SAFETY: the parser's own arguments, handed on as they are; `valid` has
    // a value for each of the scanner's tokens.
    unsafe {
        if *valid.add(CLASS_MEMBER_SEMI) && !*valid.add(SEMI) {
            ((*lexer).mark_end)(lexer);
            while matches!(u8::try_from((*lexer).lookahead), Ok(b' ' | b'\t')) {
                ((*lexer).advance)(lexer, true);
            }
            if (*lexer).lookahead == i32::from(b'}') {
                (*lexer).result_symbol = CLASS_MEMBER_SEMI as u16;
                return true;
            }
        }
        (patched.scan)(payload, lexer, valid)
    }
}

#[cfg(test)]
#[path = "kotlin_grammar_test.rs"]
mod kotlin_grammar_test;
