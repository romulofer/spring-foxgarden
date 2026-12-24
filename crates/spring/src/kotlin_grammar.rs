//! Kotlin's grammar, as `tree-sitter-kotlin-ng` compiles it but for some valid
//! code that it takes for an error, and what an error leaves of the tree is of
//! little use to anything read from it:
//!
//! - A member of a class needs neither a `;` nor a line break after it where the
//!   class ends on its line: `class Own { val stock = 1 }`,
//!   `companion object { const val LIMIT = 3 }`.
//! - An accessor may follow a `;`: `var stock = 1; private set`,
//!   `var y get() = at.y; set(value) { }`.
//! - A comma may follow the last type parameter: `interface Box<T : Any,>`.
//! - `catch` may stand on a line of its own after another `catch`.
//! - A modifier may stand between an annotation on a line of its own and
//!   `constructor`.
//! - The names of modifiers name other things as well: `open("Items")`,
//!   `open = true`, `let { external -> }`, `1 < out.size`; and so does
//!   `dynamic`.
//!
//! What ends a member or a statement is told by the scanner the grammar brings
//! along, and what is a keyword by another function, both of which its table
//! points to. So the table is copied, and the copy points to some that look at
//! more of the text than the grammar's own.

use std::cell::Cell;
use std::collections::VecDeque;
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
const MULTILINE_STRING_CONTENT: usize = 6;
const CONSTRUCTOR: usize = 7;
const GET: usize = 8;
const SET: usize = 9;

/// The keywords that a declaration follows, and otherwise are names like others.
const MODIFIERS: &[&str] = &[
    "abstract", "actual", "annotation", "companion", "const", "crossinline", "data", "enum", "expect", "external", "final",
    "infix", "inline", "inner", "internal", "lateinit", "noinline", "open", "operator", "override", "private", "protected",
    "public", "sealed", "tailrec", "value", "vararg",
];

/// The same before a type, which may start with a `(`.
const TYPE_MODIFIERS: &[&str] = &["out", "suspend"];

/// How many blanks are gone through to what comes after a word: the lines
/// between a modifier and what it is of are few.
const MAX_BLANKS: usize = 200;

/// The longest text looked through for a `constructor` or an accessor.
const MAX_AHEAD: usize = 400;

type Lex = unsafe extern "C" fn(*mut Lexer, u16) -> bool;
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
    lex: Lex,
    lex_keyword: Lex,
    keyword_capture_token: u16,
    _scanner_tables: [*const c_void; 2],
    _create: *const c_void,
    _destroy: *const c_void,
    scan: Option<Scan>,
    _serialize: *const c_void,
    _deserialize: *const c_void,
    _primary_state_ids: *const c_void,
}

/// `TSLexer`, the text as the parser gives it to the grammar.
#[repr(C)]
struct Lexer {
    lookahead: i32,
    result_symbol: u16,
    advance: unsafe extern "C" fn(*mut Lexer, bool),
    mark_end: unsafe extern "C" fn(*mut Lexer),
    _get_column: *const c_void,
    _is_at_included_range_start: *const c_void,
    eof: unsafe extern "C" fn(*const Lexer) -> bool,
    _log: *const c_void,
}

/// A lexer that keeps what is read of the parser's own.
#[repr(C)]
struct Recorder {
    /// Comes first: the grammar's scanner takes a recorder for this.
    lexer: Lexer,
    own: *mut Lexer,
    read: VecDeque<char>,
}

impl Recorder {
    fn new(own: *mut Lexer) -> Self {
        // SAFETY: the parser's lexer, alive while the scanner runs. The
        // scanner asks a lexer for nothing but these four.
        let (lookahead, result_symbol) = unsafe { ((*own).lookahead, (*own).result_symbol) };
        let none = std::ptr::null();
        Self {
            lexer: Lexer {
                lookahead,
                result_symbol,
                advance: advance_recorded,
                mark_end: mark_end_recorded,
                _get_column: none,
                _is_at_included_range_start: none,
                eof: eof_recorded,
                _log: none,
            },
            own,
            read: VecDeque::new(),
        }
    }
}

unsafe extern "C" fn advance_recorded(lexer: *mut Lexer, skips: bool) {
    // SAFETY: only a `Recorder` has this function, and starts with its lexer.
    unsafe {
        let recorder = &mut *lexer.cast::<Recorder>();
        recorder.read.push_back(character(recorder.lexer.lookahead));
        ((*recorder.own).advance)(recorder.own, skips);
        recorder.lexer.lookahead = (*recorder.own).lookahead;
    }
}

unsafe extern "C" fn mark_end_recorded(lexer: *mut Lexer) {
    // SAFETY: as in `advance_recorded`.
    unsafe {
        let own = (*lexer.cast::<Recorder>()).own;
        ((*own).mark_end)(own);
    }
}

unsafe extern "C" fn eof_recorded(lexer: *const Lexer) -> bool {
    // SAFETY: as in `advance_recorded`.
    unsafe {
        let own = (*lexer.cast::<Recorder>()).own;
        ((*own).eof)(own)
    }
}

fn character(lookahead: i32) -> char {
    u32::try_from(lookahead).ok().and_then(char::from_u32).unwrap_or_default()
}

struct Patched {
    table: Table,
    lex: Lex,
    lex_keyword: Lex,
    scan: Scan,
    /// What to do with each symbol that is a keyword.
    words: Vec<Word>,
}

impl Patched {
    fn word(&self, symbol: u16) -> Word {
        self.words.get(usize::from(symbol)).copied().unwrap_or(Word::Keyword)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Word {
    /// It is what the grammar takes it for.
    Keyword,
    /// It is one only before a declaration.
    Modifier,
    /// It is one only before a type.
    TypeModifier,
    /// It is none: `dynamic`, a type of Kotlin for JavaScript, which reads as
    /// well as a type by its name.
    Name,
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
            let grammar: tree_sitter::Language = tree_sitter_kotlin_ng::LANGUAGE.into();
            let symbols = (0..grammar.node_kind_count()).map(|id| grammar.node_kind_for_id(id as u16).unwrap_or_default());
            let words = symbols.map(|symbol| match symbol {
                "dynamic" => Word::Name,
                symbol if MODIFIERS.contains(&symbol) => Word::Modifier,
                symbol if TYPE_MODIFIERS.contains(&symbol) => Word::TypeModifier,
                _ => Word::Keyword,
            });
            let (lex, own_lex_keyword) = (table.lex, table.lex_keyword);
            let table = Table { scan: Some(scan_what_ends), lex: lex_with_what_follows, lex_keyword, ..table };
            Some(Patched { table, lex, lex_keyword: own_lex_keyword, scan, words: words.collect() })
        })
        .as_ref()
}

unsafe extern "C" fn kotlin() -> *const () {
    match patched() {
        Some(patched) => (&raw const patched.table).cast(),
        None => unsafe { tree_sitter_kotlin_ng::LANGUAGE.into_raw()() },
    }
}

/// Reads on in the text after a token, which has its end marked already.
struct Ahead {
    /// What was read of it before.
    read: VecDeque<char>,
    lexer: *mut Lexer,
    left: usize,
}

impl Ahead {
    /// What comes after the token that `lexer` just read.
    fn after_token(lexer: *mut Lexer) -> Self {
        Self { read: VecDeque::new(), lexer, left: MAX_BLANKS }
    }

    /// The character that comes next, `'\0'` at the end of the text.
    fn next(&self) -> char {
        if self.left == 0 {
            return '\0';
        }
        // SAFETY: made only of the lexer that the parser gave, while it is used.
        self.read.front().copied().unwrap_or_else(|| character(unsafe { (*self.lexer).lookahead }))
    }

    fn go_on(&mut self) {
        self.left = self.left.saturating_sub(1);
        if self.read.pop_front().is_none() {
            // SAFETY: as in `next`.
            unsafe { ((*self.lexer).advance)(self.lexer, false) };
        }
    }

    fn skip_blanks(&mut self) {
        while self.next().is_whitespace() {
            self.go_on();
        }
    }

    fn word(&mut self) -> String {
        let mut word = String::new();
        while self.next().is_alphanumeric() || self.next() == '_' {
            word.push(self.next());
            self.go_on();
        }
        word
    }

    /// Goes on after the `)` of the `(` that comes next.
    fn skip_parentheses(&mut self) {
        let mut depth = 0;
        loop {
            match self.next() {
                '\0' => return,
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            self.go_on();
            if depth <= 0 {
                return;
            }
        }
    }

    /// The first word after any modifiers and annotations, and whether there
    /// were some.
    fn declared(&mut self) -> (String, bool) {
        let mut has_modifiers = false;
        loop {
            self.skip_blanks();
            if self.next() == '@' {
                while !self.next().is_whitespace() && !matches!(self.next(), '(' | '\0') {
                    self.go_on();
                }
                if self.next() == '(' {
                    self.skip_parentheses();
                }
            } else {
                let word = self.word();
                if !MODIFIERS.contains(&word.as_str()) {
                    return (word, has_modifiers);
                }
            }
            has_modifiers = true;
        }
    }

    /// Whether what comes next lets `word`, which ends here, be a keyword.
    fn follows(&mut self, word: Word) -> bool {
        if matches!(word, Word::Keyword | Word::Name) {
            return word == Word::Keyword;
        }
        self.skip_blanks();
        match self.next() {
            '(' => word == Word::TypeModifier,
            // Nothing is there yet.
            '\0' => true,
            '/' => {
                self.go_on();
                matches!(self.next(), '/' | '*')
            }
            next => next.is_alphabetic() || matches!(next, '_' | '`' | '@'),
        }
    }
}

thread_local! {
    /// Whether the `;` or `,` that comes next is one the grammar has no place
    /// for. The scanner looks at each place before the function that reads the
    /// tokens does.
    static LEAVES_OUT_NEXT: Cell<bool> = const { Cell::new(false) };
}

/// Whether a word is a keyword depends on what comes after it, so that has to
/// be read here too: the parser reuses a token of the tree before an edit unless
/// the edit is in what was read for it.
unsafe extern "C" fn lex_with_what_follows(lexer: *mut Lexer, state: u16) -> bool {
    let Some(patched) = patched() else { return false };
    if LEAVES_OUT_NEXT.take() {
        // SAFETY: the parser's own lexer. What is skipped is like a blank.
        unsafe {
            while matches!(character((*lexer).lookahead), ' ' | '\t' | ';' | ',') {
                ((*lexer).advance)(lexer, true);
            }
        }
    }
    // SAFETY: the parser's own arguments, handed on as they are.
    let is_token = unsafe { (patched.lex)(lexer, state) };
    let token = unsafe { (*lexer).result_symbol };
    let word = patched.word(token);
    if is_token && token == patched.table.keyword_capture_token {
        Ahead::after_token(lexer).follows(Word::Modifier);
    } else if is_token && !Ahead::after_token(lexer).follows(word) {
        // Where a label may stand, the keywords are told here.
        unsafe { (*lexer).result_symbol = patched.table.keyword_capture_token };
    }
    is_token
}

/// The keyword that the word is, `false` for a name.
unsafe extern "C" fn lex_keyword(lexer: *mut Lexer, state: u16) -> bool {
    let Some(patched) = patched() else { return false };
    // SAFETY: as above.
    let is_keyword = unsafe { (patched.lex_keyword)(lexer, state) };
    is_keyword && Ahead::after_token(lexer).follows(patched.word(unsafe { (*lexer).result_symbol }))
}

/// The end of a member told here is an empty token where the member ends, like
/// the one a line break gives. Spaces are skipped, which the grammar's own
/// scanner would do as well, and it goes on from there when it is no `}` they
/// lead to. What it answers does not tell whether one does: it may have read
/// past a `?` and a line break by then, looking for a `?.`.
///
/// Where a statement may end too, the parser is recovering from an error, and
/// asks for everything there is.
///
/// An end that the grammar's scanner tells is none where what comes next still
/// belongs to what is said to end.
unsafe extern "C" fn scan_what_ends(payload: *mut c_void, lexer: *mut Lexer, valid: *const bool) -> bool {
    let Some(patched) = patched() else { return false };
    LEAVES_OUT_NEXT.set(false);
    // SAFETY: the parser's own arguments, handed on as they are; `valid` has
    // a value for each of the scanner's tokens.
    let is_valid = |token: usize| unsafe { *valid.add(token) };
    let (is_statement, is_member) = (is_valid(SEMI), is_valid(CLASS_MEMBER_SEMI));
    // SAFETY: as above.
    if !is_valid(MULTILINE_STRING_CONTENT) && character(unsafe { (*lexer).lookahead }) == ',' {
        // No token of the scanner starts with one.
        let mut ahead = Ahead::after_token(lexer);
        ahead.go_on();
        ahead.skip_blanks();
        LEAVES_OUT_NEXT.set(ahead.next() == '>');
        return false;
    }
    if is_statement == is_member {
        return unsafe { (patched.scan)(payload, lexer, valid) };
    }
    if is_member {
        // SAFETY: as above.
        unsafe {
            ((*lexer).mark_end)(lexer);
            while matches!(u8::try_from((*lexer).lookahead), Ok(b' ' | b'\t')) {
                ((*lexer).advance)(lexer, true);
            }
            if (*lexer).lookahead == i32::from(b'}') {
                (*lexer).result_symbol = CLASS_MEMBER_SEMI as u16;
                return true;
            }
        }
    }

    let mut recorder = Recorder::new(lexer);
    // SAFETY: a recorder starts with a lexer, and does what one does.
    let is_told = unsafe { (patched.scan)(payload, (&raw mut recorder).cast(), valid) };
    let token = recorder.lexer.result_symbol;
    unsafe { (*lexer).result_symbol = token };
    if !is_told || !matches!(usize::from(token), SEMI | CLASS_MEMBER_SEMI) {
        return is_told;
    }
    let mut ahead = Ahead { read: recorder.read, lexer, left: MAX_AHEAD };
    ahead.skip_blanks();
    if ahead.next() == ';' {
        ahead.go_on();
        let is_after_property = is_valid(GET) || is_valid(SET);
        let goes_on = is_after_property && {
            let (word, has_modifiers) = ahead.declared();
            // In a function `set(1)` is a call.
            matches!(word.as_str(), "get" | "set") && (has_modifiers || is_member)
        };
        LEAVES_OUT_NEXT.set(goes_on);
        return !goes_on;
    }
    let (word, _) = ahead.declared();
    ahead.skip_blanks();
    let goes_on = match (word.as_str(), ahead.next()) {
        ("constructor", _) => is_valid(CONSTRUCTOR),
        ("catch", '(') | ("finally", '{') => is_statement,
        _ => false,
    };
    !goes_on
}

#[cfg(test)]
#[path = "kotlin_grammar_test.rs"]
mod kotlin_grammar_test;
