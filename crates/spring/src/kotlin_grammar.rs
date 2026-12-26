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
//! - An annotated `set` may follow a getter that is an expression:
//!   `get() = a`, then `@Inject set(b) { }`. The annotation is passed over.
//! - A collection may be empty: `@Uses(names = [])`. It is read as a name.
//! - A string may say how many `$` its values take: `$$"cost: $1, $$total"`. One
//!   `$` before a name is taken for a value there as well.
//! - A function type in parentheses may be annotated: `@Composable (() -> Unit)`.
//!   The annotation is passed over.
//! - A function may say what has to be around it, `context(log: Logger) fun a()`,
//!   which is passed over.
//! - A lambda may start with a value in parentheses: `every { (task).inputs }`.
//!   It is read as a name.
//! - A branch of `when` may ask for more, `is Order if order.isPaid ->`. The `if`
//!   is read as a `,`.
//! - A statement may start after a comment on its line, `/* one */ val a = 1`.
//! - The constructor of a class may stand on the next line without its keyword.
//! - What an annotation is given may have a `)` in a string.
//! - A string on one line may have a name for a value, `"$total"`, which the
//!   grammar takes for text.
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

/// What the lexer is given after a `$` in a string on one line, where a name
/// goes before text. The grammar's own states are few.
const AFTER_DOLLAR: u16 = 0xFF00;

/// The scanner's tokens, by their places in the grammar's `externals`.
const SEMI: usize = 0;
const CLASS_MEMBER_SEMI: usize = 1;
const BLOCK_COMMENT: usize = 2;
const Q_DOT: usize = 5;
const MULTILINE_STRING_CONTENT: usize = 6;
const CONSTRUCTOR: usize = 7;
const GET: usize = 8;
const SET: usize = 9;
const DOLLAR: usize = 10;

/// The keywords that a declaration follows, and otherwise are names like others.
const MODIFIERS: &[&str] = &[
    "abstract", "actual", "annotation", "companion", "const", "crossinline", "data", "enum", "expect", "external", "final",
    "infix", "inline", "inner", "internal", "lateinit", "noinline", "open", "operator", "override", "private", "protected",
    "public", "sealed", "tailrec", "value", "vararg",
];

/// The same before a type, which may start with a `(`.
const TYPE_MODIFIERS: &[&str] = &["out", "suspend"];

/// The words that go on with what the line before them says.
const GOES_ON: &[&str] = &["as", "by", "catch", "constructor", "else", "finally", "get", "in", "is", "set", "where"];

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
    _tables: [*const c_void; 12],
    lex_modes: *const LexMode,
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

/// `TSLexMode`: what the lexer and the scanner are given for one of the parser's
/// states.
#[repr(C)]
#[derive(Clone, Copy)]
struct LexMode {
    lex_state: u16,
    _external_lex_state: u16,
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

    /// Whether what was read is a line break and then a `/* .. */` on one line. Its
    /// end is not marked: a statement before it may have to end first.
    fn has_comment_on_own_line(&self) -> bool {
        let mut read = self.read.iter().copied();
        let mut is_after_break = false;
        while let Some(c) = read.next() {
            is_after_break |= c == '\n';
            if !c.is_whitespace() {
                return is_after_break && c == '/' && read.next() == Some('*') && !read.any(|c| c == '\n');
            }
        }
        false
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
        let recorder = &*lexer.cast::<Recorder>();
        if !recorder.has_comment_on_own_line() {
            ((*recorder.own).mark_end)(recorder.own);
        }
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
    /// The symbols of `[`, `{`, `if`, `,` and `/* .. */`.
    bracket: u16,
    brace: u16,
    if_: u16,
    comma: u16,
    comment: u16,
    /// The grammar's own state for the lexer in place of `AFTER_DOLLAR`.
    in_string: u16,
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
            let comment = grammar.id_for_node_kind("block_comment", true);
            let [bracket, brace, if_, comma] = ["[", "{", "if", ","].map(|kind| grammar.id_for_node_kind(kind, false));
            let (lex_modes, in_string) = lex_modes_with_names_in_strings(&grammar, &table);
            let (lex, own_lex_keyword) = (table.lex, table.lex_keyword);
            let table = Table { scan: Some(scan_what_ends), lex: lex_with_what_follows, lex_keyword, lex_modes: lex_modes.as_ptr(), ..table };
            Some(Patched { table, lex, lex_keyword: own_lex_keyword, scan, words: words.collect(), bracket, brace, if_, comma, comment, in_string })
        })
        .as_ref()
}

/// The table's `lex_modes` with `AFTER_DOLLAR` where a `$` leads to and both a
/// name and a string's text may come, and the state that was there.
fn lex_modes_with_names_in_strings(grammar: &tree_sitter::Language, table: &Table) -> (&'static [LexMode], u16) {
    // SAFETY: the table has one for each of the parser's states.
    let mut modes = unsafe { std::slice::from_raw_parts(table.lex_modes, grammar.parse_state_count()) }.to_vec();
    let mut in_string = AFTER_DOLLAR;
    let dollar = grammar.id_for_node_kind("$", false);
    // In the first state anything may come: the parser is recovering there.
    let mut after_dollar: Vec<u16> = (1..modes.len()).map(|state| grammar.next_state(state as u16, dollar)).filter(|state| *state != 0).collect();
    after_dollar.sort_unstable();
    after_dollar.dedup();
    for state in after_dollar {
        let next: Vec<u16> = grammar.lookahead_iterator(state).into_iter().flatten().collect();
        let is_text = |symbol: &u16| grammar.node_kind_for_id(*symbol) == Some("string_content");
        if next.contains(&table.keyword_capture_token) && next.iter().any(is_text) {
            in_string = std::mem::replace(&mut modes[usize::from(state)].lex_state, AFTER_DOLLAR);
        }
    }
    (modes.leak(), in_string)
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

    /// Goes on after the `)` of the `(` that comes next, and gives what is
    /// between them but in no other parentheses or string.
    fn skip_parentheses(&mut self) -> String {
        let (mut depth, mut is_string, mut own) = (0, false, String::new());
        loop {
            match self.next() {
                '\0' => return own,
                '"' => is_string = !is_string,
                '\\' if is_string => self.go_on(),
                '(' if !is_string => depth += 1,
                ')' if !is_string => depth -= 1,
                next if !is_string && depth == 1 => own.push(next),
                _ => {}
            }
            self.go_on();
            if depth <= 0 {
                return own;
            }
        }
    }

    /// Whether `@Name (() -> Unit)` comes next, the annotation of a type and no
    /// call of its constructor. With a `?` after it the grammar takes it.
    fn is_annotated_function_type(&mut self) -> bool {
        while !self.next().is_whitespace() && !matches!(self.next(), '(' | '\0') {
            self.go_on();
        }
        if !self.next().is_whitespace() {
            return false;
        }
        self.skip_blanks();
        if self.next() != '(' || !self.skip_parentheses().contains("->") {
            return false;
        }
        self.skip_blanks();
        !matches!(self.next(), '?' | '-')
    }

    /// Whether `context(log: Logger)` comes next, and what has it. What a call of
    /// a function with that name is given has no `:`, and after the parameters of
    /// one there is something else.
    fn is_context(&mut self) -> bool {
        if self.word() != "context" || self.next() != '(' || !self.skip_parentheses().replace("::", "").contains(':') {
            return false;
        }
        let (word, has_modifiers) = self.declared();
        has_modifiers || matches!(word.as_str(), "fun" | "val" | "var" | "class" | "interface" | "object")
    }

    /// Whether `(name)` comes next, and is no parameter of a lambda.
    fn is_value_in_parentheses(&mut self) -> bool {
        self.skip_blanks();
        if self.next() != '(' {
            return false;
        }
        self.go_on();
        if self.word().is_empty() || self.next() != ')' {
            return false;
        }
        self.go_on();
        self.skip_blanks();
        !matches!(self.next(), '-' | ',' | '\0')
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

/// What comes next that the grammar has no place for.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LeftOut {
    #[default]
    Nothing,
    /// A `;` or `,`.
    Separator,
    Annotations,
    /// `@Composable`, without values.
    TypeAnnotation,
    /// `context(log: Logger)`.
    Context,
}

thread_local! {
    /// The scanner looks at each place before the function that reads the tokens
    /// does.
    static LEFT_OUT_NEXT: Cell<LeftOut> = const { Cell::new(LeftOut::Nothing) };
    /// Whether an expression may start with the next token: it goes on with none,
    /// and is no string.
    static MAY_START: Cell<bool> = const { Cell::new(false) };
    /// Whether the next token is `(name)`, to be read as one name.
    static NEXT_IS_IN_PARENTHESES: Cell<bool> = const { Cell::new(false) };
    /// Whether the next token is a `/* .. */`.
    static NEXT_IS_COMMENT: Cell<bool> = const { Cell::new(false) };
    /// Whether the next token comes after a type or an expression that has not
    /// ended: an `if` there is the guard of a branch.
    static IS_AFTER_VALUE: Cell<bool> = const { Cell::new(false) };
}

/// Passes over what comes next, which is then like a blank.
///
/// # Safety
/// `lexer` is the parser's own.
unsafe fn leave_out(lexer: *mut Lexer, what: LeftOut) {
    let next = || character(unsafe { (*lexer).lookahead });
    let skip = || unsafe { ((*lexer).advance)(lexer, true) };
    match what {
        LeftOut::Nothing => {}
        LeftOut::Separator => {
            while matches!(next(), ' ' | '\t' | ';' | ',') {
                skip();
            }
        }
        LeftOut::TypeAnnotation => {
            while next().is_whitespace() {
                skip();
            }
            while next() != '\0' && !next().is_whitespace() {
                skip();
            }
        }
        LeftOut::Context => {
            while next() != '(' && next() != '\0' {
                skip();
            }
            let mut depth = 0;
            loop {
                depth += i32::from(next() == '(') - i32::from(next() == ')');
                if next() == '\0' || depth == 0 {
                    break;
                }
                skip();
            }
            skip();
        }
        LeftOut::Annotations => loop {
            while next().is_whitespace() {
                skip();
            }
            if next() != '@' {
                return;
            }
            let mut depth = 0;
            while next() != '\0' && (depth > 0 || !next().is_whitespace()) {
                depth += i32::from(next() == '(') - i32::from(next() == ')');
                skip();
            }
        },
    }
}

/// Reads one token up to the character that ends it, told with the one before.
///
/// # Safety
/// `lexer` is the parser's own.
unsafe fn read_until(lexer: *mut Lexer, is_end: fn(char, char) -> bool) {
    let next = || character(unsafe { (*lexer).lookahead });
    let go_on = |skips: bool| unsafe { ((*lexer).advance)(lexer, skips) };
    while next().is_whitespace() {
        go_on(true);
    }
    let mut last = '\0';
    while next() != '\0' && !is_end(last, next()) {
        last = next();
        go_on(false);
    }
    go_on(false);
    unsafe { ((*lexer).mark_end)(lexer) };
}

/// Whether a word is a keyword depends on what comes after it, so that has to
/// be read here too: the parser reuses a token of the tree before an edit unless
/// the edit is in what was read for it.
unsafe extern "C" fn lex_with_what_follows(lexer: *mut Lexer, mut state: u16) -> bool {
    let Some(patched) = patched() else { return false };
    // SAFETY: the parser's own lexer.
    unsafe { leave_out(lexer, LEFT_OUT_NEXT.take()) };
    // SAFETY: as above.
    unsafe {
        if NEXT_IS_COMMENT.take() {
            read_until(lexer, |last, next| last == '*' && next == '/');
            (*lexer).result_symbol = patched.comment;
            return true;
        }
        if NEXT_IS_IN_PARENTHESES.take() {
            read_until(lexer, |_, next| next == ')');
            (*lexer).result_symbol = patched.table.keyword_capture_token;
            return true;
        }
    }
    if state == AFTER_DOLLAR {
        state = patched.in_string;
        // The grammar's lexer would take the longest text there is.
        let next = || character(unsafe { (*lexer).lookahead });
        if next().is_alphabetic() || next() == '_' {
            while next().is_alphanumeric() || next() == '_' {
                unsafe { ((*lexer).advance)(lexer, false) };
            }
            unsafe {
                ((*lexer).mark_end)(lexer);
                (*lexer).result_symbol = patched.table.keyword_capture_token;
            }
            return true;
        }
    }
    // SAFETY: the parser's own arguments, handed on as they are.
    let mut is_token = unsafe { (patched.lex)(lexer, state) };
    // SAFETY: as above. No token was found, so nothing but blanks is read.
    let next = || character(unsafe { (*lexer).lookahead });
    if !is_token && MAY_START.get() && next() == '$' {
        while next() == '$' {
            unsafe { ((*lexer).advance)(lexer, false) };
        }
        is_token = next() == '"' && unsafe { (patched.lex)(lexer, state) };
    }
    let token = unsafe { (*lexer).result_symbol };
    let word = patched.word(token);
    if is_token && token == patched.bracket && MAY_START.get() {
        let mut ahead = Ahead::after_token(lexer);
        ahead.skip_blanks();
        if ahead.next() == ']' {
            ahead.go_on();
            // SAFETY: as above.
            unsafe {
                ((*lexer).mark_end)(lexer);
                (*lexer).result_symbol = patched.table.keyword_capture_token;
            }
        }
    } else if is_token && token == patched.brace {
        let mut ahead = Ahead::after_token(lexer);
        NEXT_IS_IN_PARENTHESES.set(ahead.is_value_in_parentheses());
    } else if is_token && token == patched.table.keyword_capture_token {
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
    if is_keyword && IS_AFTER_VALUE.get() && unsafe { (*lexer).result_symbol } == patched.if_ {
        unsafe { (*lexer).result_symbol = patched.comma };
        return true;
    }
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
    LEFT_OUT_NEXT.set(LeftOut::Nothing);
    // SAFETY: the parser's own arguments, handed on as they are; `valid` has
    // a value for each of the scanner's tokens.
    let is_valid = |token: usize| unsafe { *valid.add(token) };
    let (is_statement, is_member) = (is_valid(SEMI), is_valid(CLASS_MEMBER_SEMI));
    // In a string the `$` is a token, and after an expression `?.`.
    let is_string = is_valid(DOLLAR) || is_valid(MULTILINE_STRING_CONTENT);
    MAY_START.set(!is_string && !is_valid(Q_DOT));
    // `get` names something wherever an expression may start.
    IS_AFTER_VALUE.set(!is_string && !is_statement && !is_member && (is_valid(Q_DOT) || !is_valid(GET)));
    // SAFETY: as above.
    if !is_valid(MULTILINE_STRING_CONTENT) && character(unsafe { (*lexer).lookahead }) == ',' {
        // No token of the scanner starts with one.
        let mut ahead = Ahead::after_token(lexer);
        ahead.go_on();
        ahead.skip_blanks();
        LEFT_OUT_NEXT.set(if ahead.next() == '>' { LeftOut::Separator } else { LeftOut::Nothing });
        return false;
    }
    if !is_statement && !is_member && MAY_START.get() {
        // The grammar's scanner would skip these as well, and none of its tokens
        // starts like what is looked for here.
        while character(unsafe { (*lexer).lookahead }).is_whitespace() {
            unsafe { ((*lexer).advance)(lexer, true) };
        }
        let mut ahead = Ahead { left: MAX_AHEAD, ..Ahead::after_token(lexer) };
        match ahead.next() {
            '@' => {
                if ahead.is_annotated_function_type() {
                    LEFT_OUT_NEXT.set(LeftOut::TypeAnnotation);
                }
                return false;
            }
            'c' => {
                if ahead.is_context() {
                    LEFT_OUT_NEXT.set(LeftOut::Context);
                }
                return false;
            }
            _ => {}
        }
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
    if is_valid(SET) && !is_valid(GET) && is_valid(Q_DOT) && recorder.read.iter().find(|c| !c.is_whitespace()) == Some(&'@') {
        // After a getter's expression, which an annotation would go on with.
        let mut ahead = Ahead { read: recorder.read, lexer, left: MAX_AHEAD };
        if ahead.declared().0 == "set" {
            LEFT_OUT_NEXT.set(LeftOut::Annotations);
            return false;
        }
        return is_told || usize::from(token) != Q_DOT;
    }
    if is_told && usize::from(token) == BLOCK_COMMENT && recorder.has_comment_on_own_line() {
        let mut ahead = Ahead { read: VecDeque::new(), lexer, left: MAX_AHEAD };
        while matches!(ahead.next(), ' ' | '\t') {
            ahead.go_on();
        }
        let is_statement_next = (ahead.next().is_alphabetic() || ahead.next() == '@') && {
            let (word, _) = ahead.declared();
            !GOES_ON.contains(&word.as_str())
        };
        NEXT_IS_COMMENT.set(!is_statement_next);
        unsafe { (*lexer).result_symbol = if is_statement { SEMI } else { CLASS_MEMBER_SEMI } as u16 };
        return is_statement_next;
    }
    let is_past_annotation = (is_valid(GET) || is_valid(SET)) && recorder.read.contains(&'@');
    if !(is_told || is_past_annotation) || !matches!(usize::from(token), SEMI | CLASS_MEMBER_SEMI) {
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
        if goes_on {
            LEFT_OUT_NEXT.set(LeftOut::Separator);
        }
        return !goes_on;
    }
    if ahead.next() == '(' {
        // Of a class, right after its name. Where a name may stand, each of them
        // may.
        return !is_valid(CONSTRUCTOR) || is_valid(GET);
    }
    let (word, _) = ahead.declared();
    if !is_told {
        // The grammar's scanner stops at any `)` in what an annotation is given.
        return !matches!(word.as_str(), "get" | "set");
    }
    ahead.skip_blanks();
    let goes_on = match (word.as_str(), ahead.next()) {
        ("constructor", _) => is_valid(CONSTRUCTOR),
        ("catch", '(') | ("finally", '{') => is_statement,
        _ => false,
    };
    !goes_on
}

/// `Extension::is_misread`: the grammar takes a loop that is the branch of an `if`
/// or an `else` for a call (`if (a) for (b in c) d()`). Its tables have no state
/// for it, so the loop is read by itself to see whether that is all.
pub(crate) fn is_misread(source: &str, error: std::ops::Range<usize>) -> bool {
    let start = error.start.min(source.len());
    let Some(before) = source.get(..start) else { return false };
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let is_word = |at: usize, word: &str| {
        let is_part = |c: char| c.is_alphanumeric() || c == '_';
        !source[..at].ends_with(is_part) && !source[at + word.len()..].starts_with(is_part)
    };
    let loops = ["for", "while", "do"].into_iter().flat_map(|word| before[line_start..].match_indices(word));
    let Some(at) = loops.map(|(at, word)| (line_start + at, word)).filter(|(at, word)| is_word(*at, word)).map(|(at, _)| at).max() else { return false };
    // A branch: after the condition of an `if`, an `else`, or another loop's.
    let around = source[..at].trim_end();
    if !(around.ends_with(')') || around.strip_suffix("else").is_some_and(|before| is_word(before.len(), "else"))) {
        return false;
    }
    let end = source[start..].find('\n').map_or(source.len(), |at| start + at);
    let mut parser = tree_sitter::Parser::new();
    if parser.set_language(&LANGUAGE.into()).is_err() {
        return false;
    }
    let alone = format!("fun f() {{\n{}\n}}", &source[at..end]);
    parser.parse(&alone, None).is_some_and(|tree| !tree.root_node().has_error())
}

#[cfg(test)]
#[path = "kotlin_grammar_test.rs"]
mod kotlin_grammar_test;
