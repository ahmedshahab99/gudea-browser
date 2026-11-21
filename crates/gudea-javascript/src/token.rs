//! Token contract for the GUDEA JavaScript tokenizer.
//!
//! The scanner emits [`Token`]s that borrow raw text from the source buffer
//! (`&str` slices — zero copy); cooked values (string contents) are owned.
//! Keyword resolution happens in the scanner; contextual keywords (`async`,
//! `of`, `get`, `set`, `let`, `static`, `yield`, `await`, `from`, `as`) stay
//! identifiers and are recognized by the parser.
//!
//! # Coverage and status
//!
//! - `Token`/`TokenKind`/`Punct`/`Keyword` contract — **Implemented and tested**.
//! - Token flags (newline-before, escapes, legacy octal) — **Implemented**.
//! - `Atom` interning for identifiers — **Planned** (AST stores `String`).

use crate::span::Span;
use std::borrow::Cow;
use std::fmt;

/// Lexical goal symbol the parser requests (ECMA-262 input elements).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LexGoal {
    /// `InputElementDiv`: `/` scans as `/` or `/=`.
    Div,
    /// `InputElementRegExp`: `/` scans as a regular-expression literal.
    RegExp,
    /// `InputElementTemplateTail`: resume template scanning after a `}`.
    TemplateTail,
}

/// Where a template chunk sits inside a template literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplatePos {
    /// `` `head${ `` — starts the template, ends at `${`.
    Head,
    /// `` }middle${ `` — between substitutions.
    Middle,
    /// `` }tail` `` or a no-substitution literal — ends the template.
    Tail,
}

/// Reserved words resolved by the scanner (never usable as identifiers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyword {
    Break,
    Case,
    Catch,
    Class,
    Const,
    Continue,
    Debugger,
    Default,
    Delete,
    Do,
    Else,
    Enum,
    Export,
    Extends,
    False,
    Finally,
    For,
    Function,
    If,
    Import,
    In,
    Instanceof,
    New,
    Null,
    Return,
    Super,
    Switch,
    This,
    Throw,
    True,
    Try,
    Typeof,
    Var,
    Void,
    While,
    With,
}

impl Keyword {
    /// Resolve an identifier's decoded text to a reserved word, if any.
    pub fn from_ident(s: &str) -> Option<Keyword> {
        Some(match s {
            "break" => Keyword::Break,
            "case" => Keyword::Case,
            "catch" => Keyword::Catch,
            "class" => Keyword::Class,
            "const" => Keyword::Const,
            "continue" => Keyword::Continue,
            "debugger" => Keyword::Debugger,
            "default" => Keyword::Default,
            "delete" => Keyword::Delete,
            "do" => Keyword::Do,
            "else" => Keyword::Else,
            "enum" => Keyword::Enum,
            "export" => Keyword::Export,
            "extends" => Keyword::Extends,
            "false" => Keyword::False,
            "finally" => Keyword::Finally,
            "for" => Keyword::For,
            "function" => Keyword::Function,
            "if" => Keyword::If,
            "import" => Keyword::Import,
            "in" => Keyword::In,
            "instanceof" => Keyword::Instanceof,
            "new" => Keyword::New,
            "null" => Keyword::Null,
            "return" => Keyword::Return,
            "super" => Keyword::Super,
            "switch" => Keyword::Switch,
            "this" => Keyword::This,
            "throw" => Keyword::Throw,
            "true" => Keyword::True,
            "try" => Keyword::Try,
            "typeof" => Keyword::Typeof,
            "var" => Keyword::Var,
            "void" => Keyword::Void,
            "while" => Keyword::While,
            "with" => Keyword::With,
            _ => return None,
        })
    }

    /// Source spelling of the keyword.
    pub fn as_str(&self) -> &'static str {
        match self {
            Keyword::Break => "break",
            Keyword::Case => "case",
            Keyword::Catch => "catch",
            Keyword::Class => "class",
            Keyword::Const => "const",
            Keyword::Continue => "continue",
            Keyword::Debugger => "debugger",
            Keyword::Default => "default",
            Keyword::Delete => "delete",
            Keyword::Do => "do",
            Keyword::Else => "else",
            Keyword::Enum => "enum",
            Keyword::Export => "export",
            Keyword::Extends => "extends",
            Keyword::False => "false",
            Keyword::Finally => "finally",
            Keyword::For => "for",
            Keyword::Function => "function",
            Keyword::If => "if",
            Keyword::Import => "import",
            Keyword::In => "in",
            Keyword::Instanceof => "instanceof",
            Keyword::New => "new",
            Keyword::Null => "null",
            Keyword::Return => "return",
            Keyword::Super => "super",
            Keyword::Switch => "switch",
            Keyword::This => "this",
            Keyword::Throw => "throw",
            Keyword::True => "true",
            Keyword::Try => "try",
            Keyword::Typeof => "typeof",
            Keyword::Var => "var",
            Keyword::Void => "void",
            Keyword::While => "while",
            Keyword::With => "with",
        }
    }
}

/// Punctuators (maximal munch, up to 4 characters).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Punct {
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Dot,
    Ellipsis,
    Semi,
    Comma,
    Lt,
    Gt,
    Le,
    Ge,
    EqEq,
    NotEq,
    EqEqEq,
    NotEqEq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    PlusPlus,
    MinusMinus,
    Tilde,
    Bang,
    Question,
    QuestionDot,
    QuestionQuestion,
    QuestionQuestionEq,
    Colon,
    Eq,
    Amp,
    Pipe,
    Caret,
    AmpAmp,
    PipePipe,
    AmpAmpEq,
    PipePipeEq,
    StarStar,
    StarStarEq,
    Shl,
    Shr,
    Ushr,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    CaretEq,
    ShlEq,
    ShrEq,
    UshrEq,
    Arrow,
}

impl Punct {
    /// Source spelling of the punctuator.
    pub fn as_str(&self) -> &'static str {
        match self {
            Punct::LBrace => "{",
            Punct::RBrace => "}",
            Punct::LParen => "(",
            Punct::RParen => ")",
            Punct::LBracket => "[",
            Punct::RBracket => "]",
            Punct::Dot => ".",
            Punct::Ellipsis => "...",
            Punct::Semi => ";",
            Punct::Comma => ",",
            Punct::Lt => "<",
            Punct::Gt => ">",
            Punct::Le => "<=",
            Punct::Ge => ">=",
            Punct::EqEq => "==",
            Punct::NotEq => "!=",
            Punct::EqEqEq => "===",
            Punct::NotEqEq => "!==",
            Punct::Plus => "+",
            Punct::Minus => "-",
            Punct::Star => "*",
            Punct::Slash => "/",
            Punct::Percent => "%",
            Punct::PlusPlus => "++",
            Punct::MinusMinus => "--",
            Punct::Tilde => "~",
            Punct::Bang => "!",
            Punct::Question => "?",
            Punct::QuestionDot => "?.",
            Punct::QuestionQuestion => "??",
            Punct::QuestionQuestionEq => "??=",
            Punct::Colon => ":",
            Punct::Eq => "=",
            Punct::Amp => "&",
            Punct::Pipe => "|",
            Punct::Caret => "^",
            Punct::AmpAmp => "&&",
            Punct::PipePipe => "||",
            Punct::AmpAmpEq => "&&=",
            Punct::PipePipeEq => "||=",
            Punct::StarStar => "**",
            Punct::StarStarEq => "**=",
            Punct::Shl => "<<",
            Punct::Shr => ">>",
            Punct::Ushr => ">>>",
            Punct::PlusEq => "+=",
            Punct::MinusEq => "-=",
            Punct::StarEq => "*=",
            Punct::SlashEq => "/=",
            Punct::PercentEq => "%=",
            Punct::AmpEq => "&=",
            Punct::PipeEq => "|=",
            Punct::CaretEq => "^=",
            Punct::ShlEq => "<<=",
            Punct::ShrEq => ">>=",
            Punct::UshrEq => ">>>=",
            Punct::Arrow => "=>",
        }
    }
}

/// Numeric value computed from a numeric literal's raw text.
#[derive(Debug, Clone, PartialEq)]
pub enum NumericValue {
    /// Decimal / hex / octal / binary literals evaluate to a double.
    Float(f64),
    /// BigInt literals (`1n`, `0x1fn`): radix + digit characters
    /// (separators removed, no sign, no `n` suffix). Value conversion is
    /// deferred to the future runtime (BigInt arithmetic is **Planned**).
    BigInt { radix: u32, digits: String },
}

/// Per-token flags, packed as bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TokenFlags {
    bits: u8,
}

impl TokenFlags {
    /// A line terminator separates this token from the previous one
    /// (drives automatic semicolon insertion and restricted productions).
    pub const NEWLINE_BEFORE: u8 = 1;
    /// An identifier contained `\uXXXX` escapes.
    pub const CONTAINS_ESCAPE: u8 = 2;
    /// A legacy octal numeric literal (`0755`) was seen (strict-mode error).
    pub const LEGACY_OCTAL: u8 = 4;
    /// A legacy octal *escape* (`\1`..`\377`) was seen in a string/template.
    pub const OCTAL_ESCAPE: u8 = 8;
    /// A cooked value contained a lone surrogate (`\uD800`), which was
    /// mapped to U+FFFD (see OQ-2 in the crate docs).
    pub const LONE_SURROGATE: u8 = 16;
    /// An identifier is a strict-mode reserved word (`yield`, `static`, ...).
    pub const STRICT_RESERVED: u8 = 32;

    /// Empty flag set.
    pub const fn empty() -> TokenFlags {
        TokenFlags { bits: 0 }
    }

    /// Set a flag bit.
    pub fn insert(&mut self, bit: u8) {
        self.bits |= bit;
    }

    /// Test a flag bit.
    pub fn contains(self, bit: u8) -> bool {
        self.bits & bit != 0
    }

    /// Raw bit set.
    pub const fn bits(self) -> u8 {
        self.bits
    }
}

/// One lexical token.
///
/// Raw text is borrowed from the source (`&str` slices); cooked values are
/// owned `String`s. Spans are half-open byte ranges into the source.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind<'a> {
    /// IdentifierName after keyword resolution (contextual keywords land
    /// here too). The text is decoded (escapes resolved).
    Identifier(Cow<'a, str>),
    /// `#name` private identifier (class members).
    PrivateIdentifier(Cow<'a, str>),
    /// Reserved word.
    Keyword(Keyword),
    /// Punctuator (including `/` and `/=` under [`LexGoal::Div`]).
    Punctuator(Punct),
    /// Numeric literal: raw source text plus computed value.
    Numeric {
        raw: &'a str,
        value: NumericValue,
    },
    /// String literal: raw text between the quotes, plus cooked contents.
    StringLit {
        raw: &'a str,
        cooked: String,
    },
    /// One template chunk. `cooked` is `Err` when the chunk has escape
    /// errors (legal only for tagged templates).
    Template {
        raw: &'a str,
        cooked: Result<String, String>,
        pos: TemplatePos,
    },
    /// Regular-expression literal (pattern + flags, uncompiled).
    Regex {
        pattern: &'a str,
        flags: &'a str,
    },
    /// End of input.
    Eof,
}

/// A token with its source span and flags.
#[derive(Debug, Clone, PartialEq)]
pub struct Token<'a> {
    /// What the token is.
    pub kind: TokenKind<'a>,
    /// Byte span into the source.
    pub span: Span,
    /// Token flags (see [`TokenFlags`]).
    pub flags: TokenFlags,
}

impl<'a> Token<'a> {
    /// A line terminator precedes this token (ASI metadata).
    pub fn newline_before(&self) -> bool {
        self.flags.contains(TokenFlags::NEWLINE_BEFORE)
    }

    /// True if this is the identifier `name` (contextual keyword match).
    pub fn is_ident_named(&self, name: &str) -> bool {
        matches!(&self.kind, TokenKind::Identifier(n) if n.as_ref() == name)
    }

    /// True for any identifier token (contextual keywords included).
    pub fn is_identifier(&self) -> bool {
        matches!(self.kind, TokenKind::Identifier(_))
    }
}

impl fmt::Display for TokenKind<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenKind::Identifier(n) => write!(f, "ident({})", n),
            TokenKind::PrivateIdentifier(n) => write!(f, "private({})", n),
            TokenKind::Keyword(k) => write!(f, "keyword({})", k.as_str()),
            TokenKind::Punctuator(p) => write!(f, "punct({})", p.as_str()),
            TokenKind::Numeric { raw, .. } => write!(f, "number({})", raw),
            TokenKind::StringLit { raw, .. } => write!(f, "string({:?})", raw),
            TokenKind::Template { raw, pos, .. } => write!(f, "template({:?}, {:?})", pos, raw),
            TokenKind::Regex { pattern, flags } => write!(f, "regex(/{}/ {})", pattern, flags),
            TokenKind::Eof => write!(f, "eof"),
        }
    }
}

impl fmt::Display for Token<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.kind, f)
    }
}
