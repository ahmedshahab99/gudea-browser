//! # WHATWG named character reference table
//!
//! Generated lookup data for the tokenizer's named character reference
//! decoding ([`crate::tokenizer`]).
//!
//! # Coverage
//!
//! Everything in this module is **Implemented and tested** (see the unit
//! tests at the bottom of this file):
//!
//! * **Source** — the complete named character reference table of the
//!   WHATWG HTML Standard, taken verbatim from
//!   <https://html.spec.whatwg.org/entities.json> (fetched 2026-11-20).
//!   The data below is a direct transcription of that file; it is not
//!   reconstructed from memory.
//! * **Entries** — all **2231** identifiers of the table (the 2231 keys of
//!   `entities.json`, e.g. `amp`, `amp;`, `NotEqualTilde;`), sorted by
//!   [`Entity::name`] in byte order so that [`lookup`] can binary-search.
//! * **Multi-code-point replacements** — all **93** entries whose
//!   replacement is two code points (e.g. `NotEqualTilde;` → U+2242 U+0338)
//!   keep both code points in [`Entity::codepoints`]; every other entry maps
//!   to a single code point.
//! * **Legacy (no-semicolon) entities** — the **106** identifiers that have
//!   no `;` suffix in the source table (e.g. `amp`, `not`) carry
//!   [`Entity::legacy_no_semicolon`] = `true`; the tokenizer may match them
//!   without a trailing `;` per the spec's named character reference rules
//!   (subject to the historical attribute-value quirk).
//!
//! # Matching rules
//!
//! The tokenizer implements the spec's longest-match rule over these
//! identifiers:
//!
//! 1. A name ending in `;` (e.g. `notin;`) matches only when the `;` is
//!    present, and wins over any shorter legacy match (`&notin;` is U+2209,
//!    not U+00AC + `in;`).
//! 2. Otherwise the longest legacy entity that is a prefix of the
//!    alphanumeric run matches (`&notit;` → `not` + `it;` → U+00AC + `it;`).
//! 3. A legacy match not terminated by `;` is cancelled entirely by the
//!    historical attribute-value quirk when it is followed by `=` or an
//!    ASCII alphanumeric inside an attribute value (`&ampx` in a value stays
//!    literally `&ampx`); elsewhere it decodes and records the spec's
//!    `missing-semicolon-after-character-reference` parse error.
//!
//! Unknown identifiers are not in the table and stay literal text in the
//! tokenizer (with the spec's `unknown-named-character-reference` parse
//! error when a `;` immediately follows the unknown name).
//!
//! # Not covered here
//!
//! Numeric character references (`&#...;`, `&#x...;`) are handled directly
//! by the tokenizer and do not use this table.

/// One entry of the WHATWG named character reference table.
pub struct Entity {
    /// The identifier **without** the leading `&`. Names that require a
    /// trailing semicolon include it (e.g. `"amp;"`); the 106 legacy names
    /// are stored without one (e.g. `"amp"`).
    pub name: &'static str,
    /// The replacement: one or two Unicode scalar values.
    pub codepoints: &'static [u32],
    /// `true` for the 106 legacy entities that may appear without a `;`.
    pub legacy_no_semicolon: bool,
}

impl Entity {
    /// The replacement text for this entity (one or two characters).
    pub fn replacement_text(&self) -> String {
        self.codepoints
            .iter()
            .map(|&cp| char::from_u32(cp).unwrap_or('\u{FFFD}'))
            .collect()
    }
}

/// The full named character reference table: 2231 identifiers, sorted by
/// [`Entity::name`] in byte order (matching `str`'s `Ord`).
pub static ENTITIES: &[Entity] = &[
    Entity {
        name: "AElig",
        codepoints: &[198],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "AElig;",
        codepoints: &[198],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "AMP",
        codepoints: &[38],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "AMP;",
        codepoints: &[38],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Aacute",
        codepoints: &[193],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Aacute;",
        codepoints: &[193],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Abreve;",
        codepoints: &[258],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Acirc",
        codepoints: &[194],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Acirc;",
        codepoints: &[194],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Acy;",
        codepoints: &[1040],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Afr;",
        codepoints: &[120068],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Agrave",
        codepoints: &[192],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Agrave;",
        codepoints: &[192],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Alpha;",
        codepoints: &[913],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Amacr;",
        codepoints: &[256],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "And;",
        codepoints: &[10835],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Aogon;",
        codepoints: &[260],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Aopf;",
        codepoints: &[120120],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ApplyFunction;",
        codepoints: &[8289],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Aring",
        codepoints: &[197],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Aring;",
        codepoints: &[197],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ascr;",
        codepoints: &[119964],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Assign;",
        codepoints: &[8788],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Atilde",
        codepoints: &[195],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Atilde;",
        codepoints: &[195],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Auml",
        codepoints: &[196],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Auml;",
        codepoints: &[196],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Backslash;",
        codepoints: &[8726],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Barv;",
        codepoints: &[10983],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Barwed;",
        codepoints: &[8966],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Bcy;",
        codepoints: &[1041],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Because;",
        codepoints: &[8757],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Bernoullis;",
        codepoints: &[8492],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Beta;",
        codepoints: &[914],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Bfr;",
        codepoints: &[120069],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Bopf;",
        codepoints: &[120121],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Breve;",
        codepoints: &[728],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Bscr;",
        codepoints: &[8492],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Bumpeq;",
        codepoints: &[8782],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CHcy;",
        codepoints: &[1063],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "COPY",
        codepoints: &[169],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "COPY;",
        codepoints: &[169],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Cacute;",
        codepoints: &[262],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Cap;",
        codepoints: &[8914],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CapitalDifferentialD;",
        codepoints: &[8517],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Cayleys;",
        codepoints: &[8493],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ccaron;",
        codepoints: &[268],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ccedil",
        codepoints: &[199],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Ccedil;",
        codepoints: &[199],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ccirc;",
        codepoints: &[264],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Cconint;",
        codepoints: &[8752],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Cdot;",
        codepoints: &[266],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Cedilla;",
        codepoints: &[184],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CenterDot;",
        codepoints: &[183],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Cfr;",
        codepoints: &[8493],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Chi;",
        codepoints: &[935],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CircleDot;",
        codepoints: &[8857],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CircleMinus;",
        codepoints: &[8854],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CirclePlus;",
        codepoints: &[8853],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CircleTimes;",
        codepoints: &[8855],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ClockwiseContourIntegral;",
        codepoints: &[8754],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CloseCurlyDoubleQuote;",
        codepoints: &[8221],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CloseCurlyQuote;",
        codepoints: &[8217],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Colon;",
        codepoints: &[8759],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Colone;",
        codepoints: &[10868],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Congruent;",
        codepoints: &[8801],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Conint;",
        codepoints: &[8751],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ContourIntegral;",
        codepoints: &[8750],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Copf;",
        codepoints: &[8450],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Coproduct;",
        codepoints: &[8720],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CounterClockwiseContourIntegral;",
        codepoints: &[8755],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Cross;",
        codepoints: &[10799],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Cscr;",
        codepoints: &[119966],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Cup;",
        codepoints: &[8915],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "CupCap;",
        codepoints: &[8781],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DD;",
        codepoints: &[8517],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DDotrahd;",
        codepoints: &[10513],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DJcy;",
        codepoints: &[1026],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DScy;",
        codepoints: &[1029],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DZcy;",
        codepoints: &[1039],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Dagger;",
        codepoints: &[8225],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Darr;",
        codepoints: &[8609],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Dashv;",
        codepoints: &[10980],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Dcaron;",
        codepoints: &[270],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Dcy;",
        codepoints: &[1044],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Del;",
        codepoints: &[8711],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Delta;",
        codepoints: &[916],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Dfr;",
        codepoints: &[120071],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DiacriticalAcute;",
        codepoints: &[180],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DiacriticalDot;",
        codepoints: &[729],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DiacriticalDoubleAcute;",
        codepoints: &[733],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DiacriticalGrave;",
        codepoints: &[96],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DiacriticalTilde;",
        codepoints: &[732],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Diamond;",
        codepoints: &[8900],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DifferentialD;",
        codepoints: &[8518],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Dopf;",
        codepoints: &[120123],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Dot;",
        codepoints: &[168],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DotDot;",
        codepoints: &[8412],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DotEqual;",
        codepoints: &[8784],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleContourIntegral;",
        codepoints: &[8751],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleDot;",
        codepoints: &[168],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleDownArrow;",
        codepoints: &[8659],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleLeftArrow;",
        codepoints: &[8656],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleLeftRightArrow;",
        codepoints: &[8660],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleLeftTee;",
        codepoints: &[10980],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleLongLeftArrow;",
        codepoints: &[10232],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleLongLeftRightArrow;",
        codepoints: &[10234],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleLongRightArrow;",
        codepoints: &[10233],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleRightArrow;",
        codepoints: &[8658],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleRightTee;",
        codepoints: &[8872],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleUpArrow;",
        codepoints: &[8657],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleUpDownArrow;",
        codepoints: &[8661],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DoubleVerticalBar;",
        codepoints: &[8741],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownArrow;",
        codepoints: &[8595],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownArrowBar;",
        codepoints: &[10515],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownArrowUpArrow;",
        codepoints: &[8693],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownBreve;",
        codepoints: &[785],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownLeftRightVector;",
        codepoints: &[10576],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownLeftTeeVector;",
        codepoints: &[10590],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownLeftVector;",
        codepoints: &[8637],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownLeftVectorBar;",
        codepoints: &[10582],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownRightTeeVector;",
        codepoints: &[10591],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownRightVector;",
        codepoints: &[8641],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownRightVectorBar;",
        codepoints: &[10583],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownTee;",
        codepoints: &[8868],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "DownTeeArrow;",
        codepoints: &[8615],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Downarrow;",
        codepoints: &[8659],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Dscr;",
        codepoints: &[119967],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Dstrok;",
        codepoints: &[272],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ENG;",
        codepoints: &[330],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ETH",
        codepoints: &[208],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ETH;",
        codepoints: &[208],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Eacute",
        codepoints: &[201],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Eacute;",
        codepoints: &[201],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ecaron;",
        codepoints: &[282],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ecirc",
        codepoints: &[202],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Ecirc;",
        codepoints: &[202],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ecy;",
        codepoints: &[1069],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Edot;",
        codepoints: &[278],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Efr;",
        codepoints: &[120072],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Egrave",
        codepoints: &[200],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Egrave;",
        codepoints: &[200],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Element;",
        codepoints: &[8712],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Emacr;",
        codepoints: &[274],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "EmptySmallSquare;",
        codepoints: &[9723],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "EmptyVerySmallSquare;",
        codepoints: &[9643],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Eogon;",
        codepoints: &[280],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Eopf;",
        codepoints: &[120124],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Epsilon;",
        codepoints: &[917],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Equal;",
        codepoints: &[10869],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "EqualTilde;",
        codepoints: &[8770],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Equilibrium;",
        codepoints: &[8652],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Escr;",
        codepoints: &[8496],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Esim;",
        codepoints: &[10867],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Eta;",
        codepoints: &[919],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Euml",
        codepoints: &[203],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Euml;",
        codepoints: &[203],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Exists;",
        codepoints: &[8707],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ExponentialE;",
        codepoints: &[8519],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Fcy;",
        codepoints: &[1060],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ffr;",
        codepoints: &[120073],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "FilledSmallSquare;",
        codepoints: &[9724],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "FilledVerySmallSquare;",
        codepoints: &[9642],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Fopf;",
        codepoints: &[120125],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ForAll;",
        codepoints: &[8704],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Fouriertrf;",
        codepoints: &[8497],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Fscr;",
        codepoints: &[8497],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "GJcy;",
        codepoints: &[1027],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "GT",
        codepoints: &[62],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "GT;",
        codepoints: &[62],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gamma;",
        codepoints: &[915],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gammad;",
        codepoints: &[988],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gbreve;",
        codepoints: &[286],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gcedil;",
        codepoints: &[290],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gcirc;",
        codepoints: &[284],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gcy;",
        codepoints: &[1043],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gdot;",
        codepoints: &[288],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gfr;",
        codepoints: &[120074],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gg;",
        codepoints: &[8921],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gopf;",
        codepoints: &[120126],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "GreaterEqual;",
        codepoints: &[8805],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "GreaterEqualLess;",
        codepoints: &[8923],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "GreaterFullEqual;",
        codepoints: &[8807],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "GreaterGreater;",
        codepoints: &[10914],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "GreaterLess;",
        codepoints: &[8823],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "GreaterSlantEqual;",
        codepoints: &[10878],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "GreaterTilde;",
        codepoints: &[8819],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gscr;",
        codepoints: &[119970],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Gt;",
        codepoints: &[8811],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "HARDcy;",
        codepoints: &[1066],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Hacek;",
        codepoints: &[711],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Hat;",
        codepoints: &[94],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Hcirc;",
        codepoints: &[292],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Hfr;",
        codepoints: &[8460],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "HilbertSpace;",
        codepoints: &[8459],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Hopf;",
        codepoints: &[8461],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "HorizontalLine;",
        codepoints: &[9472],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Hscr;",
        codepoints: &[8459],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Hstrok;",
        codepoints: &[294],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "HumpDownHump;",
        codepoints: &[8782],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "HumpEqual;",
        codepoints: &[8783],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "IEcy;",
        codepoints: &[1045],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "IJlig;",
        codepoints: &[306],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "IOcy;",
        codepoints: &[1025],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Iacute",
        codepoints: &[205],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Iacute;",
        codepoints: &[205],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Icirc",
        codepoints: &[206],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Icirc;",
        codepoints: &[206],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Icy;",
        codepoints: &[1048],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Idot;",
        codepoints: &[304],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ifr;",
        codepoints: &[8465],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Igrave",
        codepoints: &[204],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Igrave;",
        codepoints: &[204],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Im;",
        codepoints: &[8465],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Imacr;",
        codepoints: &[298],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ImaginaryI;",
        codepoints: &[8520],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Implies;",
        codepoints: &[8658],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Int;",
        codepoints: &[8748],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Integral;",
        codepoints: &[8747],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Intersection;",
        codepoints: &[8898],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "InvisibleComma;",
        codepoints: &[8291],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "InvisibleTimes;",
        codepoints: &[8290],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Iogon;",
        codepoints: &[302],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Iopf;",
        codepoints: &[120128],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Iota;",
        codepoints: &[921],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Iscr;",
        codepoints: &[8464],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Itilde;",
        codepoints: &[296],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Iukcy;",
        codepoints: &[1030],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Iuml",
        codepoints: &[207],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Iuml;",
        codepoints: &[207],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Jcirc;",
        codepoints: &[308],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Jcy;",
        codepoints: &[1049],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Jfr;",
        codepoints: &[120077],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Jopf;",
        codepoints: &[120129],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Jscr;",
        codepoints: &[119973],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Jsercy;",
        codepoints: &[1032],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Jukcy;",
        codepoints: &[1028],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "KHcy;",
        codepoints: &[1061],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "KJcy;",
        codepoints: &[1036],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Kappa;",
        codepoints: &[922],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Kcedil;",
        codepoints: &[310],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Kcy;",
        codepoints: &[1050],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Kfr;",
        codepoints: &[120078],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Kopf;",
        codepoints: &[120130],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Kscr;",
        codepoints: &[119974],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LJcy;",
        codepoints: &[1033],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LT",
        codepoints: &[60],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "LT;",
        codepoints: &[60],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lacute;",
        codepoints: &[313],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lambda;",
        codepoints: &[923],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lang;",
        codepoints: &[10218],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Laplacetrf;",
        codepoints: &[8466],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Larr;",
        codepoints: &[8606],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lcaron;",
        codepoints: &[317],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lcedil;",
        codepoints: &[315],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lcy;",
        codepoints: &[1051],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftAngleBracket;",
        codepoints: &[10216],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftArrow;",
        codepoints: &[8592],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftArrowBar;",
        codepoints: &[8676],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftArrowRightArrow;",
        codepoints: &[8646],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftCeiling;",
        codepoints: &[8968],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftDoubleBracket;",
        codepoints: &[10214],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftDownTeeVector;",
        codepoints: &[10593],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftDownVector;",
        codepoints: &[8643],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftDownVectorBar;",
        codepoints: &[10585],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftFloor;",
        codepoints: &[8970],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftRightArrow;",
        codepoints: &[8596],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftRightVector;",
        codepoints: &[10574],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftTee;",
        codepoints: &[8867],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftTeeArrow;",
        codepoints: &[8612],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftTeeVector;",
        codepoints: &[10586],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftTriangle;",
        codepoints: &[8882],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftTriangleBar;",
        codepoints: &[10703],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftTriangleEqual;",
        codepoints: &[8884],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftUpDownVector;",
        codepoints: &[10577],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftUpTeeVector;",
        codepoints: &[10592],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftUpVector;",
        codepoints: &[8639],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftUpVectorBar;",
        codepoints: &[10584],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftVector;",
        codepoints: &[8636],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LeftVectorBar;",
        codepoints: &[10578],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Leftarrow;",
        codepoints: &[8656],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Leftrightarrow;",
        codepoints: &[8660],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LessEqualGreater;",
        codepoints: &[8922],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LessFullEqual;",
        codepoints: &[8806],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LessGreater;",
        codepoints: &[8822],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LessLess;",
        codepoints: &[10913],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LessSlantEqual;",
        codepoints: &[10877],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LessTilde;",
        codepoints: &[8818],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lfr;",
        codepoints: &[120079],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ll;",
        codepoints: &[8920],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lleftarrow;",
        codepoints: &[8666],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lmidot;",
        codepoints: &[319],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LongLeftArrow;",
        codepoints: &[10229],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LongLeftRightArrow;",
        codepoints: &[10231],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LongRightArrow;",
        codepoints: &[10230],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Longleftarrow;",
        codepoints: &[10232],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Longleftrightarrow;",
        codepoints: &[10234],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Longrightarrow;",
        codepoints: &[10233],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lopf;",
        codepoints: &[120131],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LowerLeftArrow;",
        codepoints: &[8601],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "LowerRightArrow;",
        codepoints: &[8600],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lscr;",
        codepoints: &[8466],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lsh;",
        codepoints: &[8624],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lstrok;",
        codepoints: &[321],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Lt;",
        codepoints: &[8810],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Map;",
        codepoints: &[10501],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Mcy;",
        codepoints: &[1052],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "MediumSpace;",
        codepoints: &[8287],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Mellintrf;",
        codepoints: &[8499],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Mfr;",
        codepoints: &[120080],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "MinusPlus;",
        codepoints: &[8723],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Mopf;",
        codepoints: &[120132],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Mscr;",
        codepoints: &[8499],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Mu;",
        codepoints: &[924],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NJcy;",
        codepoints: &[1034],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Nacute;",
        codepoints: &[323],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ncaron;",
        codepoints: &[327],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ncedil;",
        codepoints: &[325],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ncy;",
        codepoints: &[1053],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NegativeMediumSpace;",
        codepoints: &[8203],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NegativeThickSpace;",
        codepoints: &[8203],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NegativeThinSpace;",
        codepoints: &[8203],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NegativeVeryThinSpace;",
        codepoints: &[8203],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NestedGreaterGreater;",
        codepoints: &[8811],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NestedLessLess;",
        codepoints: &[8810],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NewLine;",
        codepoints: &[10],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Nfr;",
        codepoints: &[120081],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NoBreak;",
        codepoints: &[8288],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NonBreakingSpace;",
        codepoints: &[160],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Nopf;",
        codepoints: &[8469],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Not;",
        codepoints: &[10988],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotCongruent;",
        codepoints: &[8802],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotCupCap;",
        codepoints: &[8813],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotDoubleVerticalBar;",
        codepoints: &[8742],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotElement;",
        codepoints: &[8713],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotEqual;",
        codepoints: &[8800],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotEqualTilde;",
        codepoints: &[8770, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotExists;",
        codepoints: &[8708],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotGreater;",
        codepoints: &[8815],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotGreaterEqual;",
        codepoints: &[8817],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotGreaterFullEqual;",
        codepoints: &[8807, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotGreaterGreater;",
        codepoints: &[8811, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotGreaterLess;",
        codepoints: &[8825],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotGreaterSlantEqual;",
        codepoints: &[10878, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotGreaterTilde;",
        codepoints: &[8821],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotHumpDownHump;",
        codepoints: &[8782, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotHumpEqual;",
        codepoints: &[8783, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotLeftTriangle;",
        codepoints: &[8938],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotLeftTriangleBar;",
        codepoints: &[10703, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotLeftTriangleEqual;",
        codepoints: &[8940],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotLess;",
        codepoints: &[8814],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotLessEqual;",
        codepoints: &[8816],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotLessGreater;",
        codepoints: &[8824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotLessLess;",
        codepoints: &[8810, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotLessSlantEqual;",
        codepoints: &[10877, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotLessTilde;",
        codepoints: &[8820],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotNestedGreaterGreater;",
        codepoints: &[10914, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotNestedLessLess;",
        codepoints: &[10913, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotPrecedes;",
        codepoints: &[8832],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotPrecedesEqual;",
        codepoints: &[10927, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotPrecedesSlantEqual;",
        codepoints: &[8928],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotReverseElement;",
        codepoints: &[8716],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotRightTriangle;",
        codepoints: &[8939],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotRightTriangleBar;",
        codepoints: &[10704, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotRightTriangleEqual;",
        codepoints: &[8941],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSquareSubset;",
        codepoints: &[8847, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSquareSubsetEqual;",
        codepoints: &[8930],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSquareSuperset;",
        codepoints: &[8848, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSquareSupersetEqual;",
        codepoints: &[8931],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSubset;",
        codepoints: &[8834, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSubsetEqual;",
        codepoints: &[8840],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSucceeds;",
        codepoints: &[8833],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSucceedsEqual;",
        codepoints: &[10928, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSucceedsSlantEqual;",
        codepoints: &[8929],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSucceedsTilde;",
        codepoints: &[8831, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSuperset;",
        codepoints: &[8835, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotSupersetEqual;",
        codepoints: &[8841],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotTilde;",
        codepoints: &[8769],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotTildeEqual;",
        codepoints: &[8772],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotTildeFullEqual;",
        codepoints: &[8775],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotTildeTilde;",
        codepoints: &[8777],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "NotVerticalBar;",
        codepoints: &[8740],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Nscr;",
        codepoints: &[119977],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ntilde",
        codepoints: &[209],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Ntilde;",
        codepoints: &[209],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Nu;",
        codepoints: &[925],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "OElig;",
        codepoints: &[338],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Oacute",
        codepoints: &[211],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Oacute;",
        codepoints: &[211],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ocirc",
        codepoints: &[212],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Ocirc;",
        codepoints: &[212],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ocy;",
        codepoints: &[1054],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Odblac;",
        codepoints: &[336],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ofr;",
        codepoints: &[120082],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ograve",
        codepoints: &[210],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Ograve;",
        codepoints: &[210],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Omacr;",
        codepoints: &[332],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Omega;",
        codepoints: &[937],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Omicron;",
        codepoints: &[927],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Oopf;",
        codepoints: &[120134],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "OpenCurlyDoubleQuote;",
        codepoints: &[8220],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "OpenCurlyQuote;",
        codepoints: &[8216],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Or;",
        codepoints: &[10836],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Oscr;",
        codepoints: &[119978],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Oslash",
        codepoints: &[216],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Oslash;",
        codepoints: &[216],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Otilde",
        codepoints: &[213],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Otilde;",
        codepoints: &[213],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Otimes;",
        codepoints: &[10807],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ouml",
        codepoints: &[214],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Ouml;",
        codepoints: &[214],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "OverBar;",
        codepoints: &[8254],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "OverBrace;",
        codepoints: &[9182],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "OverBracket;",
        codepoints: &[9140],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "OverParenthesis;",
        codepoints: &[9180],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "PartialD;",
        codepoints: &[8706],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Pcy;",
        codepoints: &[1055],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Pfr;",
        codepoints: &[120083],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Phi;",
        codepoints: &[934],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Pi;",
        codepoints: &[928],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "PlusMinus;",
        codepoints: &[177],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Poincareplane;",
        codepoints: &[8460],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Popf;",
        codepoints: &[8473],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Pr;",
        codepoints: &[10939],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Precedes;",
        codepoints: &[8826],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "PrecedesEqual;",
        codepoints: &[10927],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "PrecedesSlantEqual;",
        codepoints: &[8828],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "PrecedesTilde;",
        codepoints: &[8830],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Prime;",
        codepoints: &[8243],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Product;",
        codepoints: &[8719],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Proportion;",
        codepoints: &[8759],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Proportional;",
        codepoints: &[8733],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Pscr;",
        codepoints: &[119979],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Psi;",
        codepoints: &[936],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "QUOT",
        codepoints: &[34],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "QUOT;",
        codepoints: &[34],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Qfr;",
        codepoints: &[120084],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Qopf;",
        codepoints: &[8474],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Qscr;",
        codepoints: &[119980],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RBarr;",
        codepoints: &[10512],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "REG",
        codepoints: &[174],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "REG;",
        codepoints: &[174],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Racute;",
        codepoints: &[340],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rang;",
        codepoints: &[10219],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rarr;",
        codepoints: &[8608],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rarrtl;",
        codepoints: &[10518],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rcaron;",
        codepoints: &[344],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rcedil;",
        codepoints: &[342],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rcy;",
        codepoints: &[1056],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Re;",
        codepoints: &[8476],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ReverseElement;",
        codepoints: &[8715],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ReverseEquilibrium;",
        codepoints: &[8651],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ReverseUpEquilibrium;",
        codepoints: &[10607],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rfr;",
        codepoints: &[8476],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rho;",
        codepoints: &[929],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightAngleBracket;",
        codepoints: &[10217],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightArrow;",
        codepoints: &[8594],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightArrowBar;",
        codepoints: &[8677],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightArrowLeftArrow;",
        codepoints: &[8644],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightCeiling;",
        codepoints: &[8969],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightDoubleBracket;",
        codepoints: &[10215],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightDownTeeVector;",
        codepoints: &[10589],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightDownVector;",
        codepoints: &[8642],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightDownVectorBar;",
        codepoints: &[10581],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightFloor;",
        codepoints: &[8971],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightTee;",
        codepoints: &[8866],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightTeeArrow;",
        codepoints: &[8614],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightTeeVector;",
        codepoints: &[10587],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightTriangle;",
        codepoints: &[8883],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightTriangleBar;",
        codepoints: &[10704],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightTriangleEqual;",
        codepoints: &[8885],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightUpDownVector;",
        codepoints: &[10575],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightUpTeeVector;",
        codepoints: &[10588],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightUpVector;",
        codepoints: &[8638],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightUpVectorBar;",
        codepoints: &[10580],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightVector;",
        codepoints: &[8640],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RightVectorBar;",
        codepoints: &[10579],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rightarrow;",
        codepoints: &[8658],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ropf;",
        codepoints: &[8477],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RoundImplies;",
        codepoints: &[10608],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rrightarrow;",
        codepoints: &[8667],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rscr;",
        codepoints: &[8475],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Rsh;",
        codepoints: &[8625],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "RuleDelayed;",
        codepoints: &[10740],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SHCHcy;",
        codepoints: &[1065],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SHcy;",
        codepoints: &[1064],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SOFTcy;",
        codepoints: &[1068],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Sacute;",
        codepoints: &[346],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Sc;",
        codepoints: &[10940],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Scaron;",
        codepoints: &[352],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Scedil;",
        codepoints: &[350],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Scirc;",
        codepoints: &[348],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Scy;",
        codepoints: &[1057],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Sfr;",
        codepoints: &[120086],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ShortDownArrow;",
        codepoints: &[8595],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ShortLeftArrow;",
        codepoints: &[8592],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ShortRightArrow;",
        codepoints: &[8594],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ShortUpArrow;",
        codepoints: &[8593],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Sigma;",
        codepoints: &[931],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SmallCircle;",
        codepoints: &[8728],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Sopf;",
        codepoints: &[120138],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Sqrt;",
        codepoints: &[8730],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Square;",
        codepoints: &[9633],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SquareIntersection;",
        codepoints: &[8851],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SquareSubset;",
        codepoints: &[8847],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SquareSubsetEqual;",
        codepoints: &[8849],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SquareSuperset;",
        codepoints: &[8848],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SquareSupersetEqual;",
        codepoints: &[8850],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SquareUnion;",
        codepoints: &[8852],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Sscr;",
        codepoints: &[119982],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Star;",
        codepoints: &[8902],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Sub;",
        codepoints: &[8912],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Subset;",
        codepoints: &[8912],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SubsetEqual;",
        codepoints: &[8838],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Succeeds;",
        codepoints: &[8827],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SucceedsEqual;",
        codepoints: &[10928],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SucceedsSlantEqual;",
        codepoints: &[8829],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SucceedsTilde;",
        codepoints: &[8831],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SuchThat;",
        codepoints: &[8715],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Sum;",
        codepoints: &[8721],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Sup;",
        codepoints: &[8913],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Superset;",
        codepoints: &[8835],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "SupersetEqual;",
        codepoints: &[8839],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Supset;",
        codepoints: &[8913],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "THORN",
        codepoints: &[222],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "THORN;",
        codepoints: &[222],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "TRADE;",
        codepoints: &[8482],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "TSHcy;",
        codepoints: &[1035],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "TScy;",
        codepoints: &[1062],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Tab;",
        codepoints: &[9],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Tau;",
        codepoints: &[932],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Tcaron;",
        codepoints: &[356],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Tcedil;",
        codepoints: &[354],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Tcy;",
        codepoints: &[1058],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Tfr;",
        codepoints: &[120087],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Therefore;",
        codepoints: &[8756],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Theta;",
        codepoints: &[920],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ThickSpace;",
        codepoints: &[8287, 8202],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ThinSpace;",
        codepoints: &[8201],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Tilde;",
        codepoints: &[8764],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "TildeEqual;",
        codepoints: &[8771],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "TildeFullEqual;",
        codepoints: &[8773],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "TildeTilde;",
        codepoints: &[8776],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Topf;",
        codepoints: &[120139],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "TripleDot;",
        codepoints: &[8411],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Tscr;",
        codepoints: &[119983],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Tstrok;",
        codepoints: &[358],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Uacute",
        codepoints: &[218],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Uacute;",
        codepoints: &[218],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Uarr;",
        codepoints: &[8607],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Uarrocir;",
        codepoints: &[10569],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ubrcy;",
        codepoints: &[1038],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ubreve;",
        codepoints: &[364],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ucirc",
        codepoints: &[219],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Ucirc;",
        codepoints: &[219],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ucy;",
        codepoints: &[1059],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Udblac;",
        codepoints: &[368],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ufr;",
        codepoints: &[120088],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ugrave",
        codepoints: &[217],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Ugrave;",
        codepoints: &[217],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Umacr;",
        codepoints: &[362],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UnderBar;",
        codepoints: &[95],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UnderBrace;",
        codepoints: &[9183],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UnderBracket;",
        codepoints: &[9141],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UnderParenthesis;",
        codepoints: &[9181],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Union;",
        codepoints: &[8899],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UnionPlus;",
        codepoints: &[8846],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Uogon;",
        codepoints: &[370],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Uopf;",
        codepoints: &[120140],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UpArrow;",
        codepoints: &[8593],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UpArrowBar;",
        codepoints: &[10514],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UpArrowDownArrow;",
        codepoints: &[8645],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UpDownArrow;",
        codepoints: &[8597],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UpEquilibrium;",
        codepoints: &[10606],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UpTee;",
        codepoints: &[8869],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UpTeeArrow;",
        codepoints: &[8613],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Uparrow;",
        codepoints: &[8657],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Updownarrow;",
        codepoints: &[8661],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UpperLeftArrow;",
        codepoints: &[8598],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "UpperRightArrow;",
        codepoints: &[8599],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Upsi;",
        codepoints: &[978],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Upsilon;",
        codepoints: &[933],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Uring;",
        codepoints: &[366],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Uscr;",
        codepoints: &[119984],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Utilde;",
        codepoints: &[360],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Uuml",
        codepoints: &[220],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Uuml;",
        codepoints: &[220],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "VDash;",
        codepoints: &[8875],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Vbar;",
        codepoints: &[10987],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Vcy;",
        codepoints: &[1042],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Vdash;",
        codepoints: &[8873],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Vdashl;",
        codepoints: &[10982],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Vee;",
        codepoints: &[8897],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Verbar;",
        codepoints: &[8214],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Vert;",
        codepoints: &[8214],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "VerticalBar;",
        codepoints: &[8739],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "VerticalLine;",
        codepoints: &[124],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "VerticalSeparator;",
        codepoints: &[10072],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "VerticalTilde;",
        codepoints: &[8768],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "VeryThinSpace;",
        codepoints: &[8202],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Vfr;",
        codepoints: &[120089],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Vopf;",
        codepoints: &[120141],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Vscr;",
        codepoints: &[119985],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Vvdash;",
        codepoints: &[8874],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Wcirc;",
        codepoints: &[372],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Wedge;",
        codepoints: &[8896],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Wfr;",
        codepoints: &[120090],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Wopf;",
        codepoints: &[120142],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Wscr;",
        codepoints: &[119986],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Xfr;",
        codepoints: &[120091],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Xi;",
        codepoints: &[926],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Xopf;",
        codepoints: &[120143],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Xscr;",
        codepoints: &[119987],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "YAcy;",
        codepoints: &[1071],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "YIcy;",
        codepoints: &[1031],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "YUcy;",
        codepoints: &[1070],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Yacute",
        codepoints: &[221],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "Yacute;",
        codepoints: &[221],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ycirc;",
        codepoints: &[374],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Ycy;",
        codepoints: &[1067],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Yfr;",
        codepoints: &[120092],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Yopf;",
        codepoints: &[120144],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Yscr;",
        codepoints: &[119988],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Yuml;",
        codepoints: &[376],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ZHcy;",
        codepoints: &[1046],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Zacute;",
        codepoints: &[377],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Zcaron;",
        codepoints: &[381],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Zcy;",
        codepoints: &[1047],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Zdot;",
        codepoints: &[379],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ZeroWidthSpace;",
        codepoints: &[8203],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Zeta;",
        codepoints: &[918],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Zfr;",
        codepoints: &[8488],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Zopf;",
        codepoints: &[8484],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "Zscr;",
        codepoints: &[119989],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "aacute",
        codepoints: &[225],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "aacute;",
        codepoints: &[225],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "abreve;",
        codepoints: &[259],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ac;",
        codepoints: &[8766],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "acE;",
        codepoints: &[8766, 819],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "acd;",
        codepoints: &[8767],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "acirc",
        codepoints: &[226],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "acirc;",
        codepoints: &[226],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "acute",
        codepoints: &[180],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "acute;",
        codepoints: &[180],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "acy;",
        codepoints: &[1072],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "aelig",
        codepoints: &[230],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "aelig;",
        codepoints: &[230],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "af;",
        codepoints: &[8289],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "afr;",
        codepoints: &[120094],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "agrave",
        codepoints: &[224],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "agrave;",
        codepoints: &[224],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "alefsym;",
        codepoints: &[8501],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "aleph;",
        codepoints: &[8501],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "alpha;",
        codepoints: &[945],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "amacr;",
        codepoints: &[257],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "amalg;",
        codepoints: &[10815],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "amp",
        codepoints: &[38],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "amp;",
        codepoints: &[38],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "and;",
        codepoints: &[8743],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "andand;",
        codepoints: &[10837],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "andd;",
        codepoints: &[10844],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "andslope;",
        codepoints: &[10840],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "andv;",
        codepoints: &[10842],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ang;",
        codepoints: &[8736],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ange;",
        codepoints: &[10660],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angle;",
        codepoints: &[8736],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angmsd;",
        codepoints: &[8737],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angmsdaa;",
        codepoints: &[10664],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angmsdab;",
        codepoints: &[10665],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angmsdac;",
        codepoints: &[10666],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angmsdad;",
        codepoints: &[10667],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angmsdae;",
        codepoints: &[10668],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angmsdaf;",
        codepoints: &[10669],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angmsdag;",
        codepoints: &[10670],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angmsdah;",
        codepoints: &[10671],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angrt;",
        codepoints: &[8735],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angrtvb;",
        codepoints: &[8894],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angrtvbd;",
        codepoints: &[10653],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angsph;",
        codepoints: &[8738],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angst;",
        codepoints: &[197],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "angzarr;",
        codepoints: &[9084],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "aogon;",
        codepoints: &[261],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "aopf;",
        codepoints: &[120146],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ap;",
        codepoints: &[8776],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "apE;",
        codepoints: &[10864],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "apacir;",
        codepoints: &[10863],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ape;",
        codepoints: &[8778],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "apid;",
        codepoints: &[8779],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "apos;",
        codepoints: &[39],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "approx;",
        codepoints: &[8776],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "approxeq;",
        codepoints: &[8778],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "aring",
        codepoints: &[229],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "aring;",
        codepoints: &[229],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ascr;",
        codepoints: &[119990],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ast;",
        codepoints: &[42],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "asymp;",
        codepoints: &[8776],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "asympeq;",
        codepoints: &[8781],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "atilde",
        codepoints: &[227],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "atilde;",
        codepoints: &[227],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "auml",
        codepoints: &[228],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "auml;",
        codepoints: &[228],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "awconint;",
        codepoints: &[8755],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "awint;",
        codepoints: &[10769],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bNot;",
        codepoints: &[10989],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "backcong;",
        codepoints: &[8780],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "backepsilon;",
        codepoints: &[1014],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "backprime;",
        codepoints: &[8245],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "backsim;",
        codepoints: &[8765],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "backsimeq;",
        codepoints: &[8909],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "barvee;",
        codepoints: &[8893],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "barwed;",
        codepoints: &[8965],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "barwedge;",
        codepoints: &[8965],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bbrk;",
        codepoints: &[9141],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bbrktbrk;",
        codepoints: &[9142],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bcong;",
        codepoints: &[8780],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bcy;",
        codepoints: &[1073],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bdquo;",
        codepoints: &[8222],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "becaus;",
        codepoints: &[8757],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "because;",
        codepoints: &[8757],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bemptyv;",
        codepoints: &[10672],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bepsi;",
        codepoints: &[1014],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bernou;",
        codepoints: &[8492],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "beta;",
        codepoints: &[946],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "beth;",
        codepoints: &[8502],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "between;",
        codepoints: &[8812],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bfr;",
        codepoints: &[120095],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigcap;",
        codepoints: &[8898],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigcirc;",
        codepoints: &[9711],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigcup;",
        codepoints: &[8899],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigodot;",
        codepoints: &[10752],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigoplus;",
        codepoints: &[10753],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigotimes;",
        codepoints: &[10754],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigsqcup;",
        codepoints: &[10758],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigstar;",
        codepoints: &[9733],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigtriangledown;",
        codepoints: &[9661],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigtriangleup;",
        codepoints: &[9651],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "biguplus;",
        codepoints: &[10756],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigvee;",
        codepoints: &[8897],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bigwedge;",
        codepoints: &[8896],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bkarow;",
        codepoints: &[10509],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "blacklozenge;",
        codepoints: &[10731],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "blacksquare;",
        codepoints: &[9642],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "blacktriangle;",
        codepoints: &[9652],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "blacktriangledown;",
        codepoints: &[9662],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "blacktriangleleft;",
        codepoints: &[9666],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "blacktriangleright;",
        codepoints: &[9656],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "blank;",
        codepoints: &[9251],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "blk12;",
        codepoints: &[9618],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "blk14;",
        codepoints: &[9617],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "blk34;",
        codepoints: &[9619],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "block;",
        codepoints: &[9608],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bne;",
        codepoints: &[61, 8421],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bnequiv;",
        codepoints: &[8801, 8421],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bnot;",
        codepoints: &[8976],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bopf;",
        codepoints: &[120147],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bot;",
        codepoints: &[8869],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bottom;",
        codepoints: &[8869],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bowtie;",
        codepoints: &[8904],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxDL;",
        codepoints: &[9559],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxDR;",
        codepoints: &[9556],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxDl;",
        codepoints: &[9558],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxDr;",
        codepoints: &[9555],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxH;",
        codepoints: &[9552],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxHD;",
        codepoints: &[9574],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxHU;",
        codepoints: &[9577],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxHd;",
        codepoints: &[9572],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxHu;",
        codepoints: &[9575],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxUL;",
        codepoints: &[9565],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxUR;",
        codepoints: &[9562],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxUl;",
        codepoints: &[9564],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxUr;",
        codepoints: &[9561],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxV;",
        codepoints: &[9553],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxVH;",
        codepoints: &[9580],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxVL;",
        codepoints: &[9571],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxVR;",
        codepoints: &[9568],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxVh;",
        codepoints: &[9579],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxVl;",
        codepoints: &[9570],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxVr;",
        codepoints: &[9567],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxbox;",
        codepoints: &[10697],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxdL;",
        codepoints: &[9557],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxdR;",
        codepoints: &[9554],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxdl;",
        codepoints: &[9488],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxdr;",
        codepoints: &[9484],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxh;",
        codepoints: &[9472],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxhD;",
        codepoints: &[9573],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxhU;",
        codepoints: &[9576],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxhd;",
        codepoints: &[9516],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxhu;",
        codepoints: &[9524],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxminus;",
        codepoints: &[8863],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxplus;",
        codepoints: &[8862],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxtimes;",
        codepoints: &[8864],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxuL;",
        codepoints: &[9563],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxuR;",
        codepoints: &[9560],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxul;",
        codepoints: &[9496],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxur;",
        codepoints: &[9492],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxv;",
        codepoints: &[9474],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxvH;",
        codepoints: &[9578],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxvL;",
        codepoints: &[9569],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxvR;",
        codepoints: &[9566],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxvh;",
        codepoints: &[9532],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxvl;",
        codepoints: &[9508],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "boxvr;",
        codepoints: &[9500],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bprime;",
        codepoints: &[8245],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "breve;",
        codepoints: &[728],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "brvbar",
        codepoints: &[166],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "brvbar;",
        codepoints: &[166],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bscr;",
        codepoints: &[119991],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bsemi;",
        codepoints: &[8271],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bsim;",
        codepoints: &[8765],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bsime;",
        codepoints: &[8909],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bsol;",
        codepoints: &[92],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bsolb;",
        codepoints: &[10693],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bsolhsub;",
        codepoints: &[10184],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bull;",
        codepoints: &[8226],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bullet;",
        codepoints: &[8226],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bump;",
        codepoints: &[8782],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bumpE;",
        codepoints: &[10926],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bumpe;",
        codepoints: &[8783],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "bumpeq;",
        codepoints: &[8783],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cacute;",
        codepoints: &[263],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cap;",
        codepoints: &[8745],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "capand;",
        codepoints: &[10820],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "capbrcup;",
        codepoints: &[10825],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "capcap;",
        codepoints: &[10827],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "capcup;",
        codepoints: &[10823],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "capdot;",
        codepoints: &[10816],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "caps;",
        codepoints: &[8745, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "caret;",
        codepoints: &[8257],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "caron;",
        codepoints: &[711],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ccaps;",
        codepoints: &[10829],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ccaron;",
        codepoints: &[269],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ccedil",
        codepoints: &[231],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ccedil;",
        codepoints: &[231],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ccirc;",
        codepoints: &[265],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ccups;",
        codepoints: &[10828],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ccupssm;",
        codepoints: &[10832],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cdot;",
        codepoints: &[267],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cedil",
        codepoints: &[184],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "cedil;",
        codepoints: &[184],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cemptyv;",
        codepoints: &[10674],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cent",
        codepoints: &[162],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "cent;",
        codepoints: &[162],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "centerdot;",
        codepoints: &[183],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cfr;",
        codepoints: &[120096],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "chcy;",
        codepoints: &[1095],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "check;",
        codepoints: &[10003],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "checkmark;",
        codepoints: &[10003],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "chi;",
        codepoints: &[967],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cir;",
        codepoints: &[9675],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cirE;",
        codepoints: &[10691],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "circ;",
        codepoints: &[710],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "circeq;",
        codepoints: &[8791],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "circlearrowleft;",
        codepoints: &[8634],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "circlearrowright;",
        codepoints: &[8635],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "circledR;",
        codepoints: &[174],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "circledS;",
        codepoints: &[9416],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "circledast;",
        codepoints: &[8859],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "circledcirc;",
        codepoints: &[8858],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "circleddash;",
        codepoints: &[8861],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cire;",
        codepoints: &[8791],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cirfnint;",
        codepoints: &[10768],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cirmid;",
        codepoints: &[10991],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cirscir;",
        codepoints: &[10690],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "clubs;",
        codepoints: &[9827],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "clubsuit;",
        codepoints: &[9827],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "colon;",
        codepoints: &[58],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "colone;",
        codepoints: &[8788],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "coloneq;",
        codepoints: &[8788],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "comma;",
        codepoints: &[44],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "commat;",
        codepoints: &[64],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "comp;",
        codepoints: &[8705],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "compfn;",
        codepoints: &[8728],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "complement;",
        codepoints: &[8705],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "complexes;",
        codepoints: &[8450],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cong;",
        codepoints: &[8773],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "congdot;",
        codepoints: &[10861],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "conint;",
        codepoints: &[8750],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "copf;",
        codepoints: &[120148],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "coprod;",
        codepoints: &[8720],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "copy",
        codepoints: &[169],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "copy;",
        codepoints: &[169],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "copysr;",
        codepoints: &[8471],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "crarr;",
        codepoints: &[8629],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cross;",
        codepoints: &[10007],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cscr;",
        codepoints: &[119992],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "csub;",
        codepoints: &[10959],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "csube;",
        codepoints: &[10961],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "csup;",
        codepoints: &[10960],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "csupe;",
        codepoints: &[10962],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ctdot;",
        codepoints: &[8943],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cudarrl;",
        codepoints: &[10552],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cudarrr;",
        codepoints: &[10549],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cuepr;",
        codepoints: &[8926],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cuesc;",
        codepoints: &[8927],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cularr;",
        codepoints: &[8630],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cularrp;",
        codepoints: &[10557],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cup;",
        codepoints: &[8746],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cupbrcap;",
        codepoints: &[10824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cupcap;",
        codepoints: &[10822],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cupcup;",
        codepoints: &[10826],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cupdot;",
        codepoints: &[8845],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cupor;",
        codepoints: &[10821],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cups;",
        codepoints: &[8746, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "curarr;",
        codepoints: &[8631],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "curarrm;",
        codepoints: &[10556],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "curlyeqprec;",
        codepoints: &[8926],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "curlyeqsucc;",
        codepoints: &[8927],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "curlyvee;",
        codepoints: &[8910],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "curlywedge;",
        codepoints: &[8911],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "curren",
        codepoints: &[164],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "curren;",
        codepoints: &[164],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "curvearrowleft;",
        codepoints: &[8630],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "curvearrowright;",
        codepoints: &[8631],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cuvee;",
        codepoints: &[8910],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cuwed;",
        codepoints: &[8911],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cwconint;",
        codepoints: &[8754],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cwint;",
        codepoints: &[8753],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "cylcty;",
        codepoints: &[9005],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dArr;",
        codepoints: &[8659],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dHar;",
        codepoints: &[10597],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dagger;",
        codepoints: &[8224],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "daleth;",
        codepoints: &[8504],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "darr;",
        codepoints: &[8595],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dash;",
        codepoints: &[8208],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dashv;",
        codepoints: &[8867],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dbkarow;",
        codepoints: &[10511],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dblac;",
        codepoints: &[733],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dcaron;",
        codepoints: &[271],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dcy;",
        codepoints: &[1076],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dd;",
        codepoints: &[8518],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ddagger;",
        codepoints: &[8225],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ddarr;",
        codepoints: &[8650],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ddotseq;",
        codepoints: &[10871],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "deg",
        codepoints: &[176],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "deg;",
        codepoints: &[176],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "delta;",
        codepoints: &[948],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "demptyv;",
        codepoints: &[10673],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dfisht;",
        codepoints: &[10623],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dfr;",
        codepoints: &[120097],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dharl;",
        codepoints: &[8643],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dharr;",
        codepoints: &[8642],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "diam;",
        codepoints: &[8900],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "diamond;",
        codepoints: &[8900],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "diamondsuit;",
        codepoints: &[9830],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "diams;",
        codepoints: &[9830],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "die;",
        codepoints: &[168],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "digamma;",
        codepoints: &[989],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "disin;",
        codepoints: &[8946],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "div;",
        codepoints: &[247],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "divide",
        codepoints: &[247],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "divide;",
        codepoints: &[247],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "divideontimes;",
        codepoints: &[8903],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "divonx;",
        codepoints: &[8903],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "djcy;",
        codepoints: &[1106],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dlcorn;",
        codepoints: &[8990],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dlcrop;",
        codepoints: &[8973],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dollar;",
        codepoints: &[36],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dopf;",
        codepoints: &[120149],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dot;",
        codepoints: &[729],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "doteq;",
        codepoints: &[8784],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "doteqdot;",
        codepoints: &[8785],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dotminus;",
        codepoints: &[8760],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dotplus;",
        codepoints: &[8724],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dotsquare;",
        codepoints: &[8865],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "doublebarwedge;",
        codepoints: &[8966],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "downarrow;",
        codepoints: &[8595],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "downdownarrows;",
        codepoints: &[8650],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "downharpoonleft;",
        codepoints: &[8643],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "downharpoonright;",
        codepoints: &[8642],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "drbkarow;",
        codepoints: &[10512],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "drcorn;",
        codepoints: &[8991],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "drcrop;",
        codepoints: &[8972],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dscr;",
        codepoints: &[119993],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dscy;",
        codepoints: &[1109],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dsol;",
        codepoints: &[10742],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dstrok;",
        codepoints: &[273],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dtdot;",
        codepoints: &[8945],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dtri;",
        codepoints: &[9663],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dtrif;",
        codepoints: &[9662],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "duarr;",
        codepoints: &[8693],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "duhar;",
        codepoints: &[10607],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dwangle;",
        codepoints: &[10662],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dzcy;",
        codepoints: &[1119],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "dzigrarr;",
        codepoints: &[10239],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eDDot;",
        codepoints: &[10871],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eDot;",
        codepoints: &[8785],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eacute",
        codepoints: &[233],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "eacute;",
        codepoints: &[233],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "easter;",
        codepoints: &[10862],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ecaron;",
        codepoints: &[283],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ecir;",
        codepoints: &[8790],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ecirc",
        codepoints: &[234],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ecirc;",
        codepoints: &[234],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ecolon;",
        codepoints: &[8789],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ecy;",
        codepoints: &[1101],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "edot;",
        codepoints: &[279],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ee;",
        codepoints: &[8519],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "efDot;",
        codepoints: &[8786],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "efr;",
        codepoints: &[120098],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eg;",
        codepoints: &[10906],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "egrave",
        codepoints: &[232],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "egrave;",
        codepoints: &[232],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "egs;",
        codepoints: &[10902],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "egsdot;",
        codepoints: &[10904],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "el;",
        codepoints: &[10905],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "elinters;",
        codepoints: &[9191],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ell;",
        codepoints: &[8467],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "els;",
        codepoints: &[10901],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "elsdot;",
        codepoints: &[10903],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "emacr;",
        codepoints: &[275],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "empty;",
        codepoints: &[8709],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "emptyset;",
        codepoints: &[8709],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "emptyv;",
        codepoints: &[8709],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "emsp13;",
        codepoints: &[8196],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "emsp14;",
        codepoints: &[8197],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "emsp;",
        codepoints: &[8195],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eng;",
        codepoints: &[331],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ensp;",
        codepoints: &[8194],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eogon;",
        codepoints: &[281],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eopf;",
        codepoints: &[120150],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "epar;",
        codepoints: &[8917],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eparsl;",
        codepoints: &[10723],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eplus;",
        codepoints: &[10865],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "epsi;",
        codepoints: &[949],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "epsilon;",
        codepoints: &[949],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "epsiv;",
        codepoints: &[1013],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eqcirc;",
        codepoints: &[8790],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eqcolon;",
        codepoints: &[8789],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eqsim;",
        codepoints: &[8770],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eqslantgtr;",
        codepoints: &[10902],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eqslantless;",
        codepoints: &[10901],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "equals;",
        codepoints: &[61],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "equest;",
        codepoints: &[8799],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "equiv;",
        codepoints: &[8801],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "equivDD;",
        codepoints: &[10872],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eqvparsl;",
        codepoints: &[10725],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "erDot;",
        codepoints: &[8787],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "erarr;",
        codepoints: &[10609],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "escr;",
        codepoints: &[8495],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "esdot;",
        codepoints: &[8784],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "esim;",
        codepoints: &[8770],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eta;",
        codepoints: &[951],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "eth",
        codepoints: &[240],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "eth;",
        codepoints: &[240],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "euml",
        codepoints: &[235],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "euml;",
        codepoints: &[235],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "euro;",
        codepoints: &[8364],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "excl;",
        codepoints: &[33],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "exist;",
        codepoints: &[8707],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "expectation;",
        codepoints: &[8496],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "exponentiale;",
        codepoints: &[8519],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fallingdotseq;",
        codepoints: &[8786],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fcy;",
        codepoints: &[1092],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "female;",
        codepoints: &[9792],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ffilig;",
        codepoints: &[64259],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fflig;",
        codepoints: &[64256],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ffllig;",
        codepoints: &[64260],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ffr;",
        codepoints: &[120099],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "filig;",
        codepoints: &[64257],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fjlig;",
        codepoints: &[102, 106],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "flat;",
        codepoints: &[9837],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fllig;",
        codepoints: &[64258],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fltns;",
        codepoints: &[9649],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fnof;",
        codepoints: &[402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fopf;",
        codepoints: &[120151],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "forall;",
        codepoints: &[8704],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fork;",
        codepoints: &[8916],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "forkv;",
        codepoints: &[10969],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fpartint;",
        codepoints: &[10765],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac12",
        codepoints: &[189],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "frac12;",
        codepoints: &[189],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac13;",
        codepoints: &[8531],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac14",
        codepoints: &[188],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "frac14;",
        codepoints: &[188],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac15;",
        codepoints: &[8533],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac16;",
        codepoints: &[8537],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac18;",
        codepoints: &[8539],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac23;",
        codepoints: &[8532],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac25;",
        codepoints: &[8534],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac34",
        codepoints: &[190],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "frac34;",
        codepoints: &[190],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac35;",
        codepoints: &[8535],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac38;",
        codepoints: &[8540],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac45;",
        codepoints: &[8536],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac56;",
        codepoints: &[8538],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac58;",
        codepoints: &[8541],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frac78;",
        codepoints: &[8542],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frasl;",
        codepoints: &[8260],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "frown;",
        codepoints: &[8994],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "fscr;",
        codepoints: &[119995],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gE;",
        codepoints: &[8807],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gEl;",
        codepoints: &[10892],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gacute;",
        codepoints: &[501],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gamma;",
        codepoints: &[947],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gammad;",
        codepoints: &[989],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gap;",
        codepoints: &[10886],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gbreve;",
        codepoints: &[287],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gcirc;",
        codepoints: &[285],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gcy;",
        codepoints: &[1075],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gdot;",
        codepoints: &[289],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ge;",
        codepoints: &[8805],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gel;",
        codepoints: &[8923],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "geq;",
        codepoints: &[8805],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "geqq;",
        codepoints: &[8807],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "geqslant;",
        codepoints: &[10878],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ges;",
        codepoints: &[10878],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gescc;",
        codepoints: &[10921],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gesdot;",
        codepoints: &[10880],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gesdoto;",
        codepoints: &[10882],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gesdotol;",
        codepoints: &[10884],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gesl;",
        codepoints: &[8923, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gesles;",
        codepoints: &[10900],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gfr;",
        codepoints: &[120100],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gg;",
        codepoints: &[8811],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ggg;",
        codepoints: &[8921],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gimel;",
        codepoints: &[8503],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gjcy;",
        codepoints: &[1107],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gl;",
        codepoints: &[8823],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "glE;",
        codepoints: &[10898],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gla;",
        codepoints: &[10917],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "glj;",
        codepoints: &[10916],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gnE;",
        codepoints: &[8809],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gnap;",
        codepoints: &[10890],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gnapprox;",
        codepoints: &[10890],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gne;",
        codepoints: &[10888],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gneq;",
        codepoints: &[10888],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gneqq;",
        codepoints: &[8809],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gnsim;",
        codepoints: &[8935],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gopf;",
        codepoints: &[120152],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "grave;",
        codepoints: &[96],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gscr;",
        codepoints: &[8458],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gsim;",
        codepoints: &[8819],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gsime;",
        codepoints: &[10894],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gsiml;",
        codepoints: &[10896],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gt",
        codepoints: &[62],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "gt;",
        codepoints: &[62],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtcc;",
        codepoints: &[10919],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtcir;",
        codepoints: &[10874],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtdot;",
        codepoints: &[8919],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtlPar;",
        codepoints: &[10645],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtquest;",
        codepoints: &[10876],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtrapprox;",
        codepoints: &[10886],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtrarr;",
        codepoints: &[10616],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtrdot;",
        codepoints: &[8919],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtreqless;",
        codepoints: &[8923],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtreqqless;",
        codepoints: &[10892],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtrless;",
        codepoints: &[8823],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gtrsim;",
        codepoints: &[8819],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gvertneqq;",
        codepoints: &[8809, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "gvnE;",
        codepoints: &[8809, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hArr;",
        codepoints: &[8660],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hairsp;",
        codepoints: &[8202],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "half;",
        codepoints: &[189],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hamilt;",
        codepoints: &[8459],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hardcy;",
        codepoints: &[1098],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "harr;",
        codepoints: &[8596],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "harrcir;",
        codepoints: &[10568],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "harrw;",
        codepoints: &[8621],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hbar;",
        codepoints: &[8463],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hcirc;",
        codepoints: &[293],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hearts;",
        codepoints: &[9829],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "heartsuit;",
        codepoints: &[9829],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hellip;",
        codepoints: &[8230],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hercon;",
        codepoints: &[8889],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hfr;",
        codepoints: &[120101],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hksearow;",
        codepoints: &[10533],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hkswarow;",
        codepoints: &[10534],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hoarr;",
        codepoints: &[8703],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "homtht;",
        codepoints: &[8763],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hookleftarrow;",
        codepoints: &[8617],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hookrightarrow;",
        codepoints: &[8618],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hopf;",
        codepoints: &[120153],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "horbar;",
        codepoints: &[8213],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hscr;",
        codepoints: &[119997],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hslash;",
        codepoints: &[8463],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hstrok;",
        codepoints: &[295],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hybull;",
        codepoints: &[8259],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "hyphen;",
        codepoints: &[8208],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iacute",
        codepoints: &[237],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "iacute;",
        codepoints: &[237],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ic;",
        codepoints: &[8291],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "icirc",
        codepoints: &[238],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "icirc;",
        codepoints: &[238],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "icy;",
        codepoints: &[1080],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iecy;",
        codepoints: &[1077],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iexcl",
        codepoints: &[161],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "iexcl;",
        codepoints: &[161],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iff;",
        codepoints: &[8660],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ifr;",
        codepoints: &[120102],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "igrave",
        codepoints: &[236],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "igrave;",
        codepoints: &[236],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ii;",
        codepoints: &[8520],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iiiint;",
        codepoints: &[10764],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iiint;",
        codepoints: &[8749],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iinfin;",
        codepoints: &[10716],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iiota;",
        codepoints: &[8489],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ijlig;",
        codepoints: &[307],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "imacr;",
        codepoints: &[299],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "image;",
        codepoints: &[8465],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "imagline;",
        codepoints: &[8464],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "imagpart;",
        codepoints: &[8465],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "imath;",
        codepoints: &[305],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "imof;",
        codepoints: &[8887],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "imped;",
        codepoints: &[437],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "in;",
        codepoints: &[8712],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "incare;",
        codepoints: &[8453],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "infin;",
        codepoints: &[8734],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "infintie;",
        codepoints: &[10717],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "inodot;",
        codepoints: &[305],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "int;",
        codepoints: &[8747],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "intcal;",
        codepoints: &[8890],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "integers;",
        codepoints: &[8484],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "intercal;",
        codepoints: &[8890],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "intlarhk;",
        codepoints: &[10775],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "intprod;",
        codepoints: &[10812],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iocy;",
        codepoints: &[1105],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iogon;",
        codepoints: &[303],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iopf;",
        codepoints: &[120154],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iota;",
        codepoints: &[953],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iprod;",
        codepoints: &[10812],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iquest",
        codepoints: &[191],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "iquest;",
        codepoints: &[191],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iscr;",
        codepoints: &[119998],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "isin;",
        codepoints: &[8712],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "isinE;",
        codepoints: &[8953],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "isindot;",
        codepoints: &[8949],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "isins;",
        codepoints: &[8948],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "isinsv;",
        codepoints: &[8947],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "isinv;",
        codepoints: &[8712],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "it;",
        codepoints: &[8290],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "itilde;",
        codepoints: &[297],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iukcy;",
        codepoints: &[1110],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "iuml",
        codepoints: &[239],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "iuml;",
        codepoints: &[239],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "jcirc;",
        codepoints: &[309],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "jcy;",
        codepoints: &[1081],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "jfr;",
        codepoints: &[120103],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "jmath;",
        codepoints: &[567],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "jopf;",
        codepoints: &[120155],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "jscr;",
        codepoints: &[119999],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "jsercy;",
        codepoints: &[1112],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "jukcy;",
        codepoints: &[1108],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "kappa;",
        codepoints: &[954],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "kappav;",
        codepoints: &[1008],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "kcedil;",
        codepoints: &[311],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "kcy;",
        codepoints: &[1082],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "kfr;",
        codepoints: &[120104],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "kgreen;",
        codepoints: &[312],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "khcy;",
        codepoints: &[1093],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "kjcy;",
        codepoints: &[1116],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "kopf;",
        codepoints: &[120156],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "kscr;",
        codepoints: &[120000],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lAarr;",
        codepoints: &[8666],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lArr;",
        codepoints: &[8656],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lAtail;",
        codepoints: &[10523],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lBarr;",
        codepoints: &[10510],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lE;",
        codepoints: &[8806],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lEg;",
        codepoints: &[10891],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lHar;",
        codepoints: &[10594],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lacute;",
        codepoints: &[314],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "laemptyv;",
        codepoints: &[10676],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lagran;",
        codepoints: &[8466],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lambda;",
        codepoints: &[955],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lang;",
        codepoints: &[10216],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "langd;",
        codepoints: &[10641],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "langle;",
        codepoints: &[10216],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lap;",
        codepoints: &[10885],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "laquo",
        codepoints: &[171],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "laquo;",
        codepoints: &[171],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "larr;",
        codepoints: &[8592],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "larrb;",
        codepoints: &[8676],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "larrbfs;",
        codepoints: &[10527],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "larrfs;",
        codepoints: &[10525],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "larrhk;",
        codepoints: &[8617],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "larrlp;",
        codepoints: &[8619],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "larrpl;",
        codepoints: &[10553],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "larrsim;",
        codepoints: &[10611],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "larrtl;",
        codepoints: &[8610],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lat;",
        codepoints: &[10923],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "latail;",
        codepoints: &[10521],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "late;",
        codepoints: &[10925],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lates;",
        codepoints: &[10925, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lbarr;",
        codepoints: &[10508],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lbbrk;",
        codepoints: &[10098],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lbrace;",
        codepoints: &[123],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lbrack;",
        codepoints: &[91],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lbrke;",
        codepoints: &[10635],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lbrksld;",
        codepoints: &[10639],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lbrkslu;",
        codepoints: &[10637],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lcaron;",
        codepoints: &[318],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lcedil;",
        codepoints: &[316],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lceil;",
        codepoints: &[8968],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lcub;",
        codepoints: &[123],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lcy;",
        codepoints: &[1083],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ldca;",
        codepoints: &[10550],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ldquo;",
        codepoints: &[8220],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ldquor;",
        codepoints: &[8222],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ldrdhar;",
        codepoints: &[10599],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ldrushar;",
        codepoints: &[10571],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ldsh;",
        codepoints: &[8626],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "le;",
        codepoints: &[8804],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leftarrow;",
        codepoints: &[8592],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leftarrowtail;",
        codepoints: &[8610],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leftharpoondown;",
        codepoints: &[8637],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leftharpoonup;",
        codepoints: &[8636],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leftleftarrows;",
        codepoints: &[8647],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leftrightarrow;",
        codepoints: &[8596],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leftrightarrows;",
        codepoints: &[8646],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leftrightharpoons;",
        codepoints: &[8651],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leftrightsquigarrow;",
        codepoints: &[8621],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leftthreetimes;",
        codepoints: &[8907],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leg;",
        codepoints: &[8922],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leq;",
        codepoints: &[8804],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leqq;",
        codepoints: &[8806],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "leqslant;",
        codepoints: &[10877],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "les;",
        codepoints: &[10877],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lescc;",
        codepoints: &[10920],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lesdot;",
        codepoints: &[10879],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lesdoto;",
        codepoints: &[10881],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lesdotor;",
        codepoints: &[10883],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lesg;",
        codepoints: &[8922, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lesges;",
        codepoints: &[10899],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lessapprox;",
        codepoints: &[10885],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lessdot;",
        codepoints: &[8918],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lesseqgtr;",
        codepoints: &[8922],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lesseqqgtr;",
        codepoints: &[10891],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lessgtr;",
        codepoints: &[8822],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lesssim;",
        codepoints: &[8818],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lfisht;",
        codepoints: &[10620],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lfloor;",
        codepoints: &[8970],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lfr;",
        codepoints: &[120105],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lg;",
        codepoints: &[8822],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lgE;",
        codepoints: &[10897],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lhard;",
        codepoints: &[8637],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lharu;",
        codepoints: &[8636],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lharul;",
        codepoints: &[10602],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lhblk;",
        codepoints: &[9604],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ljcy;",
        codepoints: &[1113],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ll;",
        codepoints: &[8810],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "llarr;",
        codepoints: &[8647],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "llcorner;",
        codepoints: &[8990],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "llhard;",
        codepoints: &[10603],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lltri;",
        codepoints: &[9722],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lmidot;",
        codepoints: &[320],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lmoust;",
        codepoints: &[9136],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lmoustache;",
        codepoints: &[9136],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lnE;",
        codepoints: &[8808],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lnap;",
        codepoints: &[10889],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lnapprox;",
        codepoints: &[10889],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lne;",
        codepoints: &[10887],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lneq;",
        codepoints: &[10887],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lneqq;",
        codepoints: &[8808],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lnsim;",
        codepoints: &[8934],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "loang;",
        codepoints: &[10220],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "loarr;",
        codepoints: &[8701],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lobrk;",
        codepoints: &[10214],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "longleftarrow;",
        codepoints: &[10229],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "longleftrightarrow;",
        codepoints: &[10231],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "longmapsto;",
        codepoints: &[10236],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "longrightarrow;",
        codepoints: &[10230],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "looparrowleft;",
        codepoints: &[8619],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "looparrowright;",
        codepoints: &[8620],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lopar;",
        codepoints: &[10629],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lopf;",
        codepoints: &[120157],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "loplus;",
        codepoints: &[10797],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lotimes;",
        codepoints: &[10804],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lowast;",
        codepoints: &[8727],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lowbar;",
        codepoints: &[95],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "loz;",
        codepoints: &[9674],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lozenge;",
        codepoints: &[9674],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lozf;",
        codepoints: &[10731],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lpar;",
        codepoints: &[40],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lparlt;",
        codepoints: &[10643],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lrarr;",
        codepoints: &[8646],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lrcorner;",
        codepoints: &[8991],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lrhar;",
        codepoints: &[8651],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lrhard;",
        codepoints: &[10605],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lrm;",
        codepoints: &[8206],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lrtri;",
        codepoints: &[8895],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lsaquo;",
        codepoints: &[8249],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lscr;",
        codepoints: &[120001],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lsh;",
        codepoints: &[8624],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lsim;",
        codepoints: &[8818],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lsime;",
        codepoints: &[10893],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lsimg;",
        codepoints: &[10895],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lsqb;",
        codepoints: &[91],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lsquo;",
        codepoints: &[8216],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lsquor;",
        codepoints: &[8218],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lstrok;",
        codepoints: &[322],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lt",
        codepoints: &[60],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "lt;",
        codepoints: &[60],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ltcc;",
        codepoints: &[10918],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ltcir;",
        codepoints: &[10873],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ltdot;",
        codepoints: &[8918],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lthree;",
        codepoints: &[8907],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ltimes;",
        codepoints: &[8905],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ltlarr;",
        codepoints: &[10614],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ltquest;",
        codepoints: &[10875],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ltrPar;",
        codepoints: &[10646],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ltri;",
        codepoints: &[9667],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ltrie;",
        codepoints: &[8884],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ltrif;",
        codepoints: &[9666],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lurdshar;",
        codepoints: &[10570],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "luruhar;",
        codepoints: &[10598],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lvertneqq;",
        codepoints: &[8808, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "lvnE;",
        codepoints: &[8808, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mDDot;",
        codepoints: &[8762],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "macr",
        codepoints: &[175],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "macr;",
        codepoints: &[175],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "male;",
        codepoints: &[9794],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "malt;",
        codepoints: &[10016],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "maltese;",
        codepoints: &[10016],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "map;",
        codepoints: &[8614],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mapsto;",
        codepoints: &[8614],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mapstodown;",
        codepoints: &[8615],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mapstoleft;",
        codepoints: &[8612],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mapstoup;",
        codepoints: &[8613],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "marker;",
        codepoints: &[9646],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mcomma;",
        codepoints: &[10793],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mcy;",
        codepoints: &[1084],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mdash;",
        codepoints: &[8212],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "measuredangle;",
        codepoints: &[8737],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mfr;",
        codepoints: &[120106],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mho;",
        codepoints: &[8487],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "micro",
        codepoints: &[181],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "micro;",
        codepoints: &[181],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mid;",
        codepoints: &[8739],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "midast;",
        codepoints: &[42],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "midcir;",
        codepoints: &[10992],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "middot",
        codepoints: &[183],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "middot;",
        codepoints: &[183],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "minus;",
        codepoints: &[8722],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "minusb;",
        codepoints: &[8863],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "minusd;",
        codepoints: &[8760],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "minusdu;",
        codepoints: &[10794],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mlcp;",
        codepoints: &[10971],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mldr;",
        codepoints: &[8230],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mnplus;",
        codepoints: &[8723],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "models;",
        codepoints: &[8871],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mopf;",
        codepoints: &[120158],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mp;",
        codepoints: &[8723],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mscr;",
        codepoints: &[120002],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mstpos;",
        codepoints: &[8766],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mu;",
        codepoints: &[956],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "multimap;",
        codepoints: &[8888],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "mumap;",
        codepoints: &[8888],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nGg;",
        codepoints: &[8921, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nGt;",
        codepoints: &[8811, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nGtv;",
        codepoints: &[8811, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nLeftarrow;",
        codepoints: &[8653],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nLeftrightarrow;",
        codepoints: &[8654],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nLl;",
        codepoints: &[8920, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nLt;",
        codepoints: &[8810, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nLtv;",
        codepoints: &[8810, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nRightarrow;",
        codepoints: &[8655],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nVDash;",
        codepoints: &[8879],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nVdash;",
        codepoints: &[8878],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nabla;",
        codepoints: &[8711],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nacute;",
        codepoints: &[324],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nang;",
        codepoints: &[8736, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nap;",
        codepoints: &[8777],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "napE;",
        codepoints: &[10864, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "napid;",
        codepoints: &[8779, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "napos;",
        codepoints: &[329],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "napprox;",
        codepoints: &[8777],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "natur;",
        codepoints: &[9838],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "natural;",
        codepoints: &[9838],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "naturals;",
        codepoints: &[8469],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nbsp",
        codepoints: &[160],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "nbsp;",
        codepoints: &[160],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nbump;",
        codepoints: &[8782, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nbumpe;",
        codepoints: &[8783, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ncap;",
        codepoints: &[10819],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ncaron;",
        codepoints: &[328],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ncedil;",
        codepoints: &[326],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ncong;",
        codepoints: &[8775],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ncongdot;",
        codepoints: &[10861, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ncup;",
        codepoints: &[10818],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ncy;",
        codepoints: &[1085],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ndash;",
        codepoints: &[8211],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ne;",
        codepoints: &[8800],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "neArr;",
        codepoints: &[8663],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nearhk;",
        codepoints: &[10532],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nearr;",
        codepoints: &[8599],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nearrow;",
        codepoints: &[8599],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nedot;",
        codepoints: &[8784, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nequiv;",
        codepoints: &[8802],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nesear;",
        codepoints: &[10536],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nesim;",
        codepoints: &[8770, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nexist;",
        codepoints: &[8708],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nexists;",
        codepoints: &[8708],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nfr;",
        codepoints: &[120107],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ngE;",
        codepoints: &[8807, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nge;",
        codepoints: &[8817],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ngeq;",
        codepoints: &[8817],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ngeqq;",
        codepoints: &[8807, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ngeqslant;",
        codepoints: &[10878, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nges;",
        codepoints: &[10878, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ngsim;",
        codepoints: &[8821],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ngt;",
        codepoints: &[8815],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ngtr;",
        codepoints: &[8815],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nhArr;",
        codepoints: &[8654],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nharr;",
        codepoints: &[8622],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nhpar;",
        codepoints: &[10994],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ni;",
        codepoints: &[8715],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nis;",
        codepoints: &[8956],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nisd;",
        codepoints: &[8954],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "niv;",
        codepoints: &[8715],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "njcy;",
        codepoints: &[1114],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nlArr;",
        codepoints: &[8653],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nlE;",
        codepoints: &[8806, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nlarr;",
        codepoints: &[8602],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nldr;",
        codepoints: &[8229],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nle;",
        codepoints: &[8816],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nleftarrow;",
        codepoints: &[8602],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nleftrightarrow;",
        codepoints: &[8622],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nleq;",
        codepoints: &[8816],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nleqq;",
        codepoints: &[8806, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nleqslant;",
        codepoints: &[10877, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nles;",
        codepoints: &[10877, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nless;",
        codepoints: &[8814],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nlsim;",
        codepoints: &[8820],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nlt;",
        codepoints: &[8814],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nltri;",
        codepoints: &[8938],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nltrie;",
        codepoints: &[8940],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nmid;",
        codepoints: &[8740],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nopf;",
        codepoints: &[120159],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "not",
        codepoints: &[172],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "not;",
        codepoints: &[172],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "notin;",
        codepoints: &[8713],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "notinE;",
        codepoints: &[8953, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "notindot;",
        codepoints: &[8949, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "notinva;",
        codepoints: &[8713],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "notinvb;",
        codepoints: &[8951],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "notinvc;",
        codepoints: &[8950],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "notni;",
        codepoints: &[8716],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "notniva;",
        codepoints: &[8716],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "notnivb;",
        codepoints: &[8958],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "notnivc;",
        codepoints: &[8957],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "npar;",
        codepoints: &[8742],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nparallel;",
        codepoints: &[8742],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nparsl;",
        codepoints: &[11005, 8421],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "npart;",
        codepoints: &[8706, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "npolint;",
        codepoints: &[10772],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "npr;",
        codepoints: &[8832],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nprcue;",
        codepoints: &[8928],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "npre;",
        codepoints: &[10927, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nprec;",
        codepoints: &[8832],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "npreceq;",
        codepoints: &[10927, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nrArr;",
        codepoints: &[8655],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nrarr;",
        codepoints: &[8603],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nrarrc;",
        codepoints: &[10547, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nrarrw;",
        codepoints: &[8605, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nrightarrow;",
        codepoints: &[8603],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nrtri;",
        codepoints: &[8939],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nrtrie;",
        codepoints: &[8941],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsc;",
        codepoints: &[8833],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsccue;",
        codepoints: &[8929],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsce;",
        codepoints: &[10928, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nscr;",
        codepoints: &[120003],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nshortmid;",
        codepoints: &[8740],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nshortparallel;",
        codepoints: &[8742],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsim;",
        codepoints: &[8769],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsime;",
        codepoints: &[8772],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsimeq;",
        codepoints: &[8772],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsmid;",
        codepoints: &[8740],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nspar;",
        codepoints: &[8742],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsqsube;",
        codepoints: &[8930],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsqsupe;",
        codepoints: &[8931],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsub;",
        codepoints: &[8836],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsubE;",
        codepoints: &[10949, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsube;",
        codepoints: &[8840],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsubset;",
        codepoints: &[8834, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsubseteq;",
        codepoints: &[8840],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsubseteqq;",
        codepoints: &[10949, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsucc;",
        codepoints: &[8833],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsucceq;",
        codepoints: &[10928, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsup;",
        codepoints: &[8837],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsupE;",
        codepoints: &[10950, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsupe;",
        codepoints: &[8841],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsupset;",
        codepoints: &[8835, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsupseteq;",
        codepoints: &[8841],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nsupseteqq;",
        codepoints: &[10950, 824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ntgl;",
        codepoints: &[8825],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ntilde",
        codepoints: &[241],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ntilde;",
        codepoints: &[241],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ntlg;",
        codepoints: &[8824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ntriangleleft;",
        codepoints: &[8938],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ntrianglelefteq;",
        codepoints: &[8940],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ntriangleright;",
        codepoints: &[8939],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ntrianglerighteq;",
        codepoints: &[8941],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nu;",
        codepoints: &[957],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "num;",
        codepoints: &[35],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "numero;",
        codepoints: &[8470],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "numsp;",
        codepoints: &[8199],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvDash;",
        codepoints: &[8877],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvHarr;",
        codepoints: &[10500],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvap;",
        codepoints: &[8781, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvdash;",
        codepoints: &[8876],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvge;",
        codepoints: &[8805, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvgt;",
        codepoints: &[62, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvinfin;",
        codepoints: &[10718],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvlArr;",
        codepoints: &[10498],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvle;",
        codepoints: &[8804, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvlt;",
        codepoints: &[60, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvltrie;",
        codepoints: &[8884, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvrArr;",
        codepoints: &[10499],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvrtrie;",
        codepoints: &[8885, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nvsim;",
        codepoints: &[8764, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nwArr;",
        codepoints: &[8662],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nwarhk;",
        codepoints: &[10531],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nwarr;",
        codepoints: &[8598],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nwarrow;",
        codepoints: &[8598],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "nwnear;",
        codepoints: &[10535],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oS;",
        codepoints: &[9416],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oacute",
        codepoints: &[243],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "oacute;",
        codepoints: &[243],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oast;",
        codepoints: &[8859],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ocir;",
        codepoints: &[8858],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ocirc",
        codepoints: &[244],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ocirc;",
        codepoints: &[244],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ocy;",
        codepoints: &[1086],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "odash;",
        codepoints: &[8861],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "odblac;",
        codepoints: &[337],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "odiv;",
        codepoints: &[10808],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "odot;",
        codepoints: &[8857],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "odsold;",
        codepoints: &[10684],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oelig;",
        codepoints: &[339],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ofcir;",
        codepoints: &[10687],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ofr;",
        codepoints: &[120108],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ogon;",
        codepoints: &[731],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ograve",
        codepoints: &[242],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ograve;",
        codepoints: &[242],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ogt;",
        codepoints: &[10689],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ohbar;",
        codepoints: &[10677],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ohm;",
        codepoints: &[937],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oint;",
        codepoints: &[8750],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "olarr;",
        codepoints: &[8634],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "olcir;",
        codepoints: &[10686],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "olcross;",
        codepoints: &[10683],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oline;",
        codepoints: &[8254],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "olt;",
        codepoints: &[10688],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "omacr;",
        codepoints: &[333],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "omega;",
        codepoints: &[969],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "omicron;",
        codepoints: &[959],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "omid;",
        codepoints: &[10678],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ominus;",
        codepoints: &[8854],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oopf;",
        codepoints: &[120160],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "opar;",
        codepoints: &[10679],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "operp;",
        codepoints: &[10681],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oplus;",
        codepoints: &[8853],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "or;",
        codepoints: &[8744],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "orarr;",
        codepoints: &[8635],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ord;",
        codepoints: &[10845],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "order;",
        codepoints: &[8500],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "orderof;",
        codepoints: &[8500],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ordf",
        codepoints: &[170],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ordf;",
        codepoints: &[170],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ordm",
        codepoints: &[186],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ordm;",
        codepoints: &[186],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "origof;",
        codepoints: &[8886],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oror;",
        codepoints: &[10838],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "orslope;",
        codepoints: &[10839],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "orv;",
        codepoints: &[10843],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oscr;",
        codepoints: &[8500],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "oslash",
        codepoints: &[248],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "oslash;",
        codepoints: &[248],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "osol;",
        codepoints: &[8856],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "otilde",
        codepoints: &[245],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "otilde;",
        codepoints: &[245],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "otimes;",
        codepoints: &[8855],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "otimesas;",
        codepoints: &[10806],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ouml",
        codepoints: &[246],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ouml;",
        codepoints: &[246],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ovbar;",
        codepoints: &[9021],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "par;",
        codepoints: &[8741],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "para",
        codepoints: &[182],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "para;",
        codepoints: &[182],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "parallel;",
        codepoints: &[8741],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "parsim;",
        codepoints: &[10995],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "parsl;",
        codepoints: &[11005],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "part;",
        codepoints: &[8706],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pcy;",
        codepoints: &[1087],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "percnt;",
        codepoints: &[37],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "period;",
        codepoints: &[46],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "permil;",
        codepoints: &[8240],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "perp;",
        codepoints: &[8869],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pertenk;",
        codepoints: &[8241],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pfr;",
        codepoints: &[120109],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "phi;",
        codepoints: &[966],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "phiv;",
        codepoints: &[981],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "phmmat;",
        codepoints: &[8499],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "phone;",
        codepoints: &[9742],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pi;",
        codepoints: &[960],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pitchfork;",
        codepoints: &[8916],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "piv;",
        codepoints: &[982],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "planck;",
        codepoints: &[8463],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "planckh;",
        codepoints: &[8462],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "plankv;",
        codepoints: &[8463],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "plus;",
        codepoints: &[43],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "plusacir;",
        codepoints: &[10787],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "plusb;",
        codepoints: &[8862],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pluscir;",
        codepoints: &[10786],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "plusdo;",
        codepoints: &[8724],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "plusdu;",
        codepoints: &[10789],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pluse;",
        codepoints: &[10866],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "plusmn",
        codepoints: &[177],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "plusmn;",
        codepoints: &[177],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "plussim;",
        codepoints: &[10790],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "plustwo;",
        codepoints: &[10791],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pm;",
        codepoints: &[177],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pointint;",
        codepoints: &[10773],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "popf;",
        codepoints: &[120161],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pound",
        codepoints: &[163],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "pound;",
        codepoints: &[163],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pr;",
        codepoints: &[8826],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prE;",
        codepoints: &[10931],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prap;",
        codepoints: &[10935],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prcue;",
        codepoints: &[8828],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pre;",
        codepoints: &[10927],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prec;",
        codepoints: &[8826],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "precapprox;",
        codepoints: &[10935],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "preccurlyeq;",
        codepoints: &[8828],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "preceq;",
        codepoints: &[10927],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "precnapprox;",
        codepoints: &[10937],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "precneqq;",
        codepoints: &[10933],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "precnsim;",
        codepoints: &[8936],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "precsim;",
        codepoints: &[8830],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prime;",
        codepoints: &[8242],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "primes;",
        codepoints: &[8473],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prnE;",
        codepoints: &[10933],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prnap;",
        codepoints: &[10937],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prnsim;",
        codepoints: &[8936],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prod;",
        codepoints: &[8719],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "profalar;",
        codepoints: &[9006],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "profline;",
        codepoints: &[8978],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "profsurf;",
        codepoints: &[8979],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prop;",
        codepoints: &[8733],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "propto;",
        codepoints: &[8733],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prsim;",
        codepoints: &[8830],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "prurel;",
        codepoints: &[8880],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "pscr;",
        codepoints: &[120005],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "psi;",
        codepoints: &[968],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "puncsp;",
        codepoints: &[8200],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "qfr;",
        codepoints: &[120110],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "qint;",
        codepoints: &[10764],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "qopf;",
        codepoints: &[120162],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "qprime;",
        codepoints: &[8279],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "qscr;",
        codepoints: &[120006],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "quaternions;",
        codepoints: &[8461],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "quatint;",
        codepoints: &[10774],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "quest;",
        codepoints: &[63],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "questeq;",
        codepoints: &[8799],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "quot",
        codepoints: &[34],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "quot;",
        codepoints: &[34],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rAarr;",
        codepoints: &[8667],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rArr;",
        codepoints: &[8658],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rAtail;",
        codepoints: &[10524],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rBarr;",
        codepoints: &[10511],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rHar;",
        codepoints: &[10596],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "race;",
        codepoints: &[8765, 817],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "racute;",
        codepoints: &[341],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "radic;",
        codepoints: &[8730],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "raemptyv;",
        codepoints: &[10675],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rang;",
        codepoints: &[10217],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rangd;",
        codepoints: &[10642],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "range;",
        codepoints: &[10661],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rangle;",
        codepoints: &[10217],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "raquo",
        codepoints: &[187],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "raquo;",
        codepoints: &[187],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarr;",
        codepoints: &[8594],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrap;",
        codepoints: &[10613],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrb;",
        codepoints: &[8677],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrbfs;",
        codepoints: &[10528],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrc;",
        codepoints: &[10547],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrfs;",
        codepoints: &[10526],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrhk;",
        codepoints: &[8618],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrlp;",
        codepoints: &[8620],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrpl;",
        codepoints: &[10565],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrsim;",
        codepoints: &[10612],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrtl;",
        codepoints: &[8611],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rarrw;",
        codepoints: &[8605],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ratail;",
        codepoints: &[10522],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ratio;",
        codepoints: &[8758],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rationals;",
        codepoints: &[8474],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rbarr;",
        codepoints: &[10509],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rbbrk;",
        codepoints: &[10099],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rbrace;",
        codepoints: &[125],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rbrack;",
        codepoints: &[93],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rbrke;",
        codepoints: &[10636],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rbrksld;",
        codepoints: &[10638],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rbrkslu;",
        codepoints: &[10640],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rcaron;",
        codepoints: &[345],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rcedil;",
        codepoints: &[343],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rceil;",
        codepoints: &[8969],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rcub;",
        codepoints: &[125],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rcy;",
        codepoints: &[1088],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rdca;",
        codepoints: &[10551],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rdldhar;",
        codepoints: &[10601],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rdquo;",
        codepoints: &[8221],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rdquor;",
        codepoints: &[8221],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rdsh;",
        codepoints: &[8627],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "real;",
        codepoints: &[8476],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "realine;",
        codepoints: &[8475],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "realpart;",
        codepoints: &[8476],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "reals;",
        codepoints: &[8477],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rect;",
        codepoints: &[9645],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "reg",
        codepoints: &[174],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "reg;",
        codepoints: &[174],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rfisht;",
        codepoints: &[10621],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rfloor;",
        codepoints: &[8971],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rfr;",
        codepoints: &[120111],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rhard;",
        codepoints: &[8641],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rharu;",
        codepoints: &[8640],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rharul;",
        codepoints: &[10604],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rho;",
        codepoints: &[961],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rhov;",
        codepoints: &[1009],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rightarrow;",
        codepoints: &[8594],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rightarrowtail;",
        codepoints: &[8611],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rightharpoondown;",
        codepoints: &[8641],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rightharpoonup;",
        codepoints: &[8640],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rightleftarrows;",
        codepoints: &[8644],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rightleftharpoons;",
        codepoints: &[8652],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rightrightarrows;",
        codepoints: &[8649],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rightsquigarrow;",
        codepoints: &[8605],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rightthreetimes;",
        codepoints: &[8908],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ring;",
        codepoints: &[730],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "risingdotseq;",
        codepoints: &[8787],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rlarr;",
        codepoints: &[8644],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rlhar;",
        codepoints: &[8652],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rlm;",
        codepoints: &[8207],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rmoust;",
        codepoints: &[9137],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rmoustache;",
        codepoints: &[9137],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rnmid;",
        codepoints: &[10990],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "roang;",
        codepoints: &[10221],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "roarr;",
        codepoints: &[8702],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "robrk;",
        codepoints: &[10215],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ropar;",
        codepoints: &[10630],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ropf;",
        codepoints: &[120163],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "roplus;",
        codepoints: &[10798],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rotimes;",
        codepoints: &[10805],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rpar;",
        codepoints: &[41],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rpargt;",
        codepoints: &[10644],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rppolint;",
        codepoints: &[10770],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rrarr;",
        codepoints: &[8649],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rsaquo;",
        codepoints: &[8250],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rscr;",
        codepoints: &[120007],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rsh;",
        codepoints: &[8625],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rsqb;",
        codepoints: &[93],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rsquo;",
        codepoints: &[8217],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rsquor;",
        codepoints: &[8217],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rthree;",
        codepoints: &[8908],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rtimes;",
        codepoints: &[8906],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rtri;",
        codepoints: &[9657],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rtrie;",
        codepoints: &[8885],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rtrif;",
        codepoints: &[9656],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rtriltri;",
        codepoints: &[10702],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ruluhar;",
        codepoints: &[10600],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "rx;",
        codepoints: &[8478],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sacute;",
        codepoints: &[347],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sbquo;",
        codepoints: &[8218],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sc;",
        codepoints: &[8827],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scE;",
        codepoints: &[10932],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scap;",
        codepoints: &[10936],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scaron;",
        codepoints: &[353],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sccue;",
        codepoints: &[8829],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sce;",
        codepoints: &[10928],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scedil;",
        codepoints: &[351],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scirc;",
        codepoints: &[349],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scnE;",
        codepoints: &[10934],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scnap;",
        codepoints: &[10938],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scnsim;",
        codepoints: &[8937],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scpolint;",
        codepoints: &[10771],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scsim;",
        codepoints: &[8831],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "scy;",
        codepoints: &[1089],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sdot;",
        codepoints: &[8901],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sdotb;",
        codepoints: &[8865],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sdote;",
        codepoints: &[10854],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "seArr;",
        codepoints: &[8664],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "searhk;",
        codepoints: &[10533],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "searr;",
        codepoints: &[8600],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "searrow;",
        codepoints: &[8600],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sect",
        codepoints: &[167],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "sect;",
        codepoints: &[167],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "semi;",
        codepoints: &[59],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "seswar;",
        codepoints: &[10537],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "setminus;",
        codepoints: &[8726],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "setmn;",
        codepoints: &[8726],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sext;",
        codepoints: &[10038],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sfr;",
        codepoints: &[120112],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sfrown;",
        codepoints: &[8994],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sharp;",
        codepoints: &[9839],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "shchcy;",
        codepoints: &[1097],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "shcy;",
        codepoints: &[1096],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "shortmid;",
        codepoints: &[8739],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "shortparallel;",
        codepoints: &[8741],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "shy",
        codepoints: &[173],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "shy;",
        codepoints: &[173],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sigma;",
        codepoints: &[963],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sigmaf;",
        codepoints: &[962],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sigmav;",
        codepoints: &[962],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sim;",
        codepoints: &[8764],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "simdot;",
        codepoints: &[10858],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sime;",
        codepoints: &[8771],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "simeq;",
        codepoints: &[8771],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "simg;",
        codepoints: &[10910],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "simgE;",
        codepoints: &[10912],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "siml;",
        codepoints: &[10909],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "simlE;",
        codepoints: &[10911],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "simne;",
        codepoints: &[8774],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "simplus;",
        codepoints: &[10788],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "simrarr;",
        codepoints: &[10610],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "slarr;",
        codepoints: &[8592],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "smallsetminus;",
        codepoints: &[8726],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "smashp;",
        codepoints: &[10803],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "smeparsl;",
        codepoints: &[10724],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "smid;",
        codepoints: &[8739],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "smile;",
        codepoints: &[8995],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "smt;",
        codepoints: &[10922],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "smte;",
        codepoints: &[10924],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "smtes;",
        codepoints: &[10924, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "softcy;",
        codepoints: &[1100],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sol;",
        codepoints: &[47],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "solb;",
        codepoints: &[10692],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "solbar;",
        codepoints: &[9023],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sopf;",
        codepoints: &[120164],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "spades;",
        codepoints: &[9824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "spadesuit;",
        codepoints: &[9824],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "spar;",
        codepoints: &[8741],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqcap;",
        codepoints: &[8851],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqcaps;",
        codepoints: &[8851, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqcup;",
        codepoints: &[8852],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqcups;",
        codepoints: &[8852, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqsub;",
        codepoints: &[8847],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqsube;",
        codepoints: &[8849],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqsubset;",
        codepoints: &[8847],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqsubseteq;",
        codepoints: &[8849],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqsup;",
        codepoints: &[8848],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqsupe;",
        codepoints: &[8850],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqsupset;",
        codepoints: &[8848],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sqsupseteq;",
        codepoints: &[8850],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "squ;",
        codepoints: &[9633],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "square;",
        codepoints: &[9633],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "squarf;",
        codepoints: &[9642],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "squf;",
        codepoints: &[9642],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "srarr;",
        codepoints: &[8594],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sscr;",
        codepoints: &[120008],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ssetmn;",
        codepoints: &[8726],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ssmile;",
        codepoints: &[8995],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sstarf;",
        codepoints: &[8902],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "star;",
        codepoints: &[9734],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "starf;",
        codepoints: &[9733],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "straightepsilon;",
        codepoints: &[1013],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "straightphi;",
        codepoints: &[981],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "strns;",
        codepoints: &[175],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sub;",
        codepoints: &[8834],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subE;",
        codepoints: &[10949],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subdot;",
        codepoints: &[10941],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sube;",
        codepoints: &[8838],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subedot;",
        codepoints: &[10947],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "submult;",
        codepoints: &[10945],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subnE;",
        codepoints: &[10955],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subne;",
        codepoints: &[8842],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subplus;",
        codepoints: &[10943],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subrarr;",
        codepoints: &[10617],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subset;",
        codepoints: &[8834],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subseteq;",
        codepoints: &[8838],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subseteqq;",
        codepoints: &[10949],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subsetneq;",
        codepoints: &[8842],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subsetneqq;",
        codepoints: &[10955],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subsim;",
        codepoints: &[10951],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subsub;",
        codepoints: &[10965],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "subsup;",
        codepoints: &[10963],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "succ;",
        codepoints: &[8827],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "succapprox;",
        codepoints: &[10936],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "succcurlyeq;",
        codepoints: &[8829],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "succeq;",
        codepoints: &[10928],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "succnapprox;",
        codepoints: &[10938],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "succneqq;",
        codepoints: &[10934],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "succnsim;",
        codepoints: &[8937],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "succsim;",
        codepoints: &[8831],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sum;",
        codepoints: &[8721],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sung;",
        codepoints: &[9834],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sup1",
        codepoints: &[185],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "sup1;",
        codepoints: &[185],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sup2",
        codepoints: &[178],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "sup2;",
        codepoints: &[178],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sup3",
        codepoints: &[179],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "sup3;",
        codepoints: &[179],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "sup;",
        codepoints: &[8835],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supE;",
        codepoints: &[10950],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supdot;",
        codepoints: &[10942],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supdsub;",
        codepoints: &[10968],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supe;",
        codepoints: &[8839],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supedot;",
        codepoints: &[10948],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "suphsol;",
        codepoints: &[10185],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "suphsub;",
        codepoints: &[10967],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "suplarr;",
        codepoints: &[10619],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supmult;",
        codepoints: &[10946],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supnE;",
        codepoints: &[10956],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supne;",
        codepoints: &[8843],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supplus;",
        codepoints: &[10944],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supset;",
        codepoints: &[8835],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supseteq;",
        codepoints: &[8839],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supseteqq;",
        codepoints: &[10950],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supsetneq;",
        codepoints: &[8843],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supsetneqq;",
        codepoints: &[10956],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supsim;",
        codepoints: &[10952],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supsub;",
        codepoints: &[10964],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "supsup;",
        codepoints: &[10966],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "swArr;",
        codepoints: &[8665],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "swarhk;",
        codepoints: &[10534],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "swarr;",
        codepoints: &[8601],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "swarrow;",
        codepoints: &[8601],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "swnwar;",
        codepoints: &[10538],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "szlig",
        codepoints: &[223],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "szlig;",
        codepoints: &[223],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "target;",
        codepoints: &[8982],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tau;",
        codepoints: &[964],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tbrk;",
        codepoints: &[9140],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tcaron;",
        codepoints: &[357],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tcedil;",
        codepoints: &[355],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tcy;",
        codepoints: &[1090],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tdot;",
        codepoints: &[8411],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "telrec;",
        codepoints: &[8981],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tfr;",
        codepoints: &[120113],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "there4;",
        codepoints: &[8756],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "therefore;",
        codepoints: &[8756],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "theta;",
        codepoints: &[952],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "thetasym;",
        codepoints: &[977],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "thetav;",
        codepoints: &[977],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "thickapprox;",
        codepoints: &[8776],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "thicksim;",
        codepoints: &[8764],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "thinsp;",
        codepoints: &[8201],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "thkap;",
        codepoints: &[8776],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "thksim;",
        codepoints: &[8764],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "thorn",
        codepoints: &[254],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "thorn;",
        codepoints: &[254],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tilde;",
        codepoints: &[732],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "times",
        codepoints: &[215],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "times;",
        codepoints: &[215],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "timesb;",
        codepoints: &[8864],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "timesbar;",
        codepoints: &[10801],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "timesd;",
        codepoints: &[10800],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tint;",
        codepoints: &[8749],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "toea;",
        codepoints: &[10536],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "top;",
        codepoints: &[8868],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "topbot;",
        codepoints: &[9014],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "topcir;",
        codepoints: &[10993],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "topf;",
        codepoints: &[120165],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "topfork;",
        codepoints: &[10970],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tosa;",
        codepoints: &[10537],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tprime;",
        codepoints: &[8244],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "trade;",
        codepoints: &[8482],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "triangle;",
        codepoints: &[9653],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "triangledown;",
        codepoints: &[9663],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "triangleleft;",
        codepoints: &[9667],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "trianglelefteq;",
        codepoints: &[8884],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "triangleq;",
        codepoints: &[8796],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "triangleright;",
        codepoints: &[9657],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "trianglerighteq;",
        codepoints: &[8885],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tridot;",
        codepoints: &[9708],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "trie;",
        codepoints: &[8796],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "triminus;",
        codepoints: &[10810],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "triplus;",
        codepoints: &[10809],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "trisb;",
        codepoints: &[10701],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tritime;",
        codepoints: &[10811],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "trpezium;",
        codepoints: &[9186],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tscr;",
        codepoints: &[120009],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tscy;",
        codepoints: &[1094],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tshcy;",
        codepoints: &[1115],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "tstrok;",
        codepoints: &[359],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "twixt;",
        codepoints: &[8812],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "twoheadleftarrow;",
        codepoints: &[8606],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "twoheadrightarrow;",
        codepoints: &[8608],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uArr;",
        codepoints: &[8657],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uHar;",
        codepoints: &[10595],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uacute",
        codepoints: &[250],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "uacute;",
        codepoints: &[250],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uarr;",
        codepoints: &[8593],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ubrcy;",
        codepoints: &[1118],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ubreve;",
        codepoints: &[365],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ucirc",
        codepoints: &[251],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ucirc;",
        codepoints: &[251],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ucy;",
        codepoints: &[1091],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "udarr;",
        codepoints: &[8645],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "udblac;",
        codepoints: &[369],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "udhar;",
        codepoints: &[10606],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ufisht;",
        codepoints: &[10622],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ufr;",
        codepoints: &[120114],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ugrave",
        codepoints: &[249],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "ugrave;",
        codepoints: &[249],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uharl;",
        codepoints: &[8639],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uharr;",
        codepoints: &[8638],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uhblk;",
        codepoints: &[9600],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ulcorn;",
        codepoints: &[8988],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ulcorner;",
        codepoints: &[8988],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ulcrop;",
        codepoints: &[8975],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ultri;",
        codepoints: &[9720],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "umacr;",
        codepoints: &[363],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uml",
        codepoints: &[168],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "uml;",
        codepoints: &[168],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uogon;",
        codepoints: &[371],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uopf;",
        codepoints: &[120166],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uparrow;",
        codepoints: &[8593],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "updownarrow;",
        codepoints: &[8597],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "upharpoonleft;",
        codepoints: &[8639],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "upharpoonright;",
        codepoints: &[8638],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uplus;",
        codepoints: &[8846],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "upsi;",
        codepoints: &[965],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "upsih;",
        codepoints: &[978],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "upsilon;",
        codepoints: &[965],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "upuparrows;",
        codepoints: &[8648],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "urcorn;",
        codepoints: &[8989],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "urcorner;",
        codepoints: &[8989],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "urcrop;",
        codepoints: &[8974],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uring;",
        codepoints: &[367],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "urtri;",
        codepoints: &[9721],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uscr;",
        codepoints: &[120010],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "utdot;",
        codepoints: &[8944],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "utilde;",
        codepoints: &[361],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "utri;",
        codepoints: &[9653],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "utrif;",
        codepoints: &[9652],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uuarr;",
        codepoints: &[8648],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uuml",
        codepoints: &[252],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "uuml;",
        codepoints: &[252],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "uwangle;",
        codepoints: &[10663],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vArr;",
        codepoints: &[8661],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vBar;",
        codepoints: &[10984],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vBarv;",
        codepoints: &[10985],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vDash;",
        codepoints: &[8872],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vangrt;",
        codepoints: &[10652],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varepsilon;",
        codepoints: &[1013],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varkappa;",
        codepoints: &[1008],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varnothing;",
        codepoints: &[8709],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varphi;",
        codepoints: &[981],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varpi;",
        codepoints: &[982],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varpropto;",
        codepoints: &[8733],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varr;",
        codepoints: &[8597],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varrho;",
        codepoints: &[1009],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varsigma;",
        codepoints: &[962],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varsubsetneq;",
        codepoints: &[8842, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varsubsetneqq;",
        codepoints: &[10955, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varsupsetneq;",
        codepoints: &[8843, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "varsupsetneqq;",
        codepoints: &[10956, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vartheta;",
        codepoints: &[977],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vartriangleleft;",
        codepoints: &[8882],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vartriangleright;",
        codepoints: &[8883],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vcy;",
        codepoints: &[1074],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vdash;",
        codepoints: &[8866],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vee;",
        codepoints: &[8744],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "veebar;",
        codepoints: &[8891],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "veeeq;",
        codepoints: &[8794],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vellip;",
        codepoints: &[8942],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "verbar;",
        codepoints: &[124],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vert;",
        codepoints: &[124],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vfr;",
        codepoints: &[120115],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vltri;",
        codepoints: &[8882],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vnsub;",
        codepoints: &[8834, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vnsup;",
        codepoints: &[8835, 8402],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vopf;",
        codepoints: &[120167],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vprop;",
        codepoints: &[8733],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vrtri;",
        codepoints: &[8883],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vscr;",
        codepoints: &[120011],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vsubnE;",
        codepoints: &[10955, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vsubne;",
        codepoints: &[8842, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vsupnE;",
        codepoints: &[10956, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vsupne;",
        codepoints: &[8843, 65024],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "vzigzag;",
        codepoints: &[10650],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "wcirc;",
        codepoints: &[373],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "wedbar;",
        codepoints: &[10847],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "wedge;",
        codepoints: &[8743],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "wedgeq;",
        codepoints: &[8793],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "weierp;",
        codepoints: &[8472],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "wfr;",
        codepoints: &[120116],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "wopf;",
        codepoints: &[120168],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "wp;",
        codepoints: &[8472],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "wr;",
        codepoints: &[8768],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "wreath;",
        codepoints: &[8768],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "wscr;",
        codepoints: &[120012],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xcap;",
        codepoints: &[8898],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xcirc;",
        codepoints: &[9711],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xcup;",
        codepoints: &[8899],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xdtri;",
        codepoints: &[9661],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xfr;",
        codepoints: &[120117],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xhArr;",
        codepoints: &[10234],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xharr;",
        codepoints: &[10231],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xi;",
        codepoints: &[958],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xlArr;",
        codepoints: &[10232],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xlarr;",
        codepoints: &[10229],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xmap;",
        codepoints: &[10236],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xnis;",
        codepoints: &[8955],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xodot;",
        codepoints: &[10752],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xopf;",
        codepoints: &[120169],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xoplus;",
        codepoints: &[10753],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xotime;",
        codepoints: &[10754],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xrArr;",
        codepoints: &[10233],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xrarr;",
        codepoints: &[10230],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xscr;",
        codepoints: &[120013],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xsqcup;",
        codepoints: &[10758],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xuplus;",
        codepoints: &[10756],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xutri;",
        codepoints: &[9651],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xvee;",
        codepoints: &[8897],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "xwedge;",
        codepoints: &[8896],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "yacute",
        codepoints: &[253],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "yacute;",
        codepoints: &[253],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "yacy;",
        codepoints: &[1103],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ycirc;",
        codepoints: &[375],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "ycy;",
        codepoints: &[1099],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "yen",
        codepoints: &[165],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "yen;",
        codepoints: &[165],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "yfr;",
        codepoints: &[120118],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "yicy;",
        codepoints: &[1111],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "yopf;",
        codepoints: &[120170],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "yscr;",
        codepoints: &[120014],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "yucy;",
        codepoints: &[1102],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "yuml",
        codepoints: &[255],
        legacy_no_semicolon: true,
    },
    Entity {
        name: "yuml;",
        codepoints: &[255],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zacute;",
        codepoints: &[378],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zcaron;",
        codepoints: &[382],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zcy;",
        codepoints: &[1079],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zdot;",
        codepoints: &[380],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zeetrf;",
        codepoints: &[8488],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zeta;",
        codepoints: &[950],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zfr;",
        codepoints: &[120119],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zhcy;",
        codepoints: &[1078],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zigrarr;",
        codepoints: &[8669],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zopf;",
        codepoints: &[120171],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zscr;",
        codepoints: &[120015],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zwj;",
        codepoints: &[8205],
        legacy_no_semicolon: false,
    },
    Entity {
        name: "zwnj;",
        codepoints: &[8204],
        legacy_no_semicolon: false,
    },
];

/// Exact lookup of one identifier (the name **without** the leading `&`,
/// including its `;` when the name has one, e.g. `"amp;"` or `"amp"`).
///
/// Returns `None` for unknown identifiers and for names lacking the `;`
/// that the source table requires.
pub fn lookup(name: &str) -> Option<&'static Entity> {
    ENTITIES
        .binary_search_by(|entity| entity.name.cmp(name))
        .ok()
        .map(|index| &ENTITIES[index])
}

/// The longest legacy (no-`;`) entity whose name is a prefix of `word`.
///
/// `word` must be an ASCII alphanumeric run: the part of the input after
/// `&` up to the first non-alphanumeric character. Used for the spec's
/// longest-match rule on legacy named references (e.g. `not` in `&notit;`).
///
/// Entity identifiers are ASCII, so only byte prefixes are candidates. The
/// prefix is taken with [`str::get`] (which refuses a split code point)
/// instead of slicing `&word[..len]`, so calling this with a non-ASCII string
/// cannot panic: such a string simply has no legacy entity prefix.
pub fn lookup_longest_legacy_prefix(word: &str) -> Option<&'static Entity> {
    let mut len = word.len();
    while len > 0 {
        if let Some(prefix) = word.get(..len) {
            if let Some(entity) = lookup(prefix) {
                if entity.legacy_no_semicolon {
                    return Some(entity);
                }
            }
        }
        len -= 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table must match the real counts from `entities.json` and stay
    /// sorted so the binary search in [`lookup`] is valid.
    #[test]
    fn table_is_sorted_and_complete() {
        assert_eq!(ENTITIES.len(), 2231, "entry count of entities.json");
        for pair in ENTITIES.windows(2) {
            assert!(
                pair[0].name < pair[1].name,
                "table not sorted: {:?} before {:?}",
                pair[0].name,
                pair[1].name
            );
        }
        let legacy = ENTITIES.iter().filter(|e| e.legacy_no_semicolon).count();
        assert_eq!(legacy, 106, "legacy count of entities.json");
        let multi = ENTITIES.iter().filter(|e| e.codepoints.len() == 2).count();
        assert_eq!(multi, 93, "two-code-point count of entities.json");
        for entity in ENTITIES {
            assert!(
                (1..=2).contains(&entity.codepoints.len()),
                "{}: expected 1 or 2 code points",
                entity.name
            );
            for &cp in entity.codepoints {
                assert!(
                    char::from_u32(cp).is_some(),
                    "{}: invalid code point {:#x}",
                    entity.name,
                    cp
                );
            }
            assert_eq!(entity.legacy_no_semicolon, !entity.name.ends_with(';'));
        }
    }

    /// Spot checks against values read from the fetched `entities.json`.
    #[test]
    fn spot_checks_from_the_source_table() {
        assert_eq!(lookup("amp;").unwrap().codepoints, &[38u32][..]);
        assert_eq!(lookup("amp").unwrap().codepoints, &[38u32][..]);
        assert!(lookup("amp").unwrap().legacy_no_semicolon);
        assert_eq!(lookup("nbsp;").unwrap().codepoints, &[160u32][..]);
        assert_eq!(lookup("not").unwrap().codepoints, &[172u32][..]);
        // Two-code-point replacements keep both code points.
        assert_eq!(
            lookup("NotEqualTilde;").unwrap().codepoints,
            &[8770u32, 824][..]
        );
        assert_eq!(
            lookup("NotGreaterFullEqual;").unwrap().codepoints,
            &[8807u32, 824][..]
        );
        assert_eq!(lookup("nGt;").unwrap().codepoints, &[8811u32, 8402][..]);
        // Semicolon names are absent without the `;`; unknown names are absent.
        assert!(lookup("notin").is_none());
        assert_eq!(lookup("notin;").unwrap().codepoints, &[8713u32][..]);
        assert!(lookup("bogus;").is_none());
        assert!(lookup("CounterClockwiseContourIntegral").is_none());
        assert_eq!(
            lookup("CounterClockwiseContourIntegral;")
                .unwrap()
                .codepoints,
            &[8755u32][..]
        );
    }

    #[test]
    fn longest_legacy_prefix_matches_the_spec_examples() {
        // `&notit;` decodes as `not` + `it;`.
        let entity = lookup_longest_legacy_prefix("notit").unwrap();
        assert_eq!(entity.name, "not");
        assert_eq!(entity.codepoints, &[172u32][..]);
        // `&ampx` decodes as `amp` + `x`.
        assert_eq!(lookup_longest_legacy_prefix("ampx").unwrap().name, "amp");
        // No legacy entity starts an unknown name.
        assert!(lookup_longest_legacy_prefix("bogus").is_none());
    }
}
