use ratatui::style::{Color, Modifier, Style};

pub(super) const PY_WORDS: &str = "and as assert async await break class continue def del \
elif else except finally for from global if import in is lambda nonlocal not or pass raise \
return try while with yield";

pub(super) const PY_CONSTANTS: &str = "False None True";

pub(super) const PY_BUILTINS: &str =
    "abs aiter all anext any ascii bin bool breakpoint bytearray bytes \
callable chr classmethod compile complex delattr dict dir divmod enumerate eval exec filter \
float format frozenset getattr globals hasattr hash help hex id input int isinstance issubclass \
iter len list locals map max memoryview min next object oct open ord pow print property range \
repr reversed round set setattr slice sorted staticmethod str sum super tuple type vars zip \
BaseException Exception ArithmeticError AttributeError BufferError EOFError FileNotFoundError \
ImportError IndexError KeyError KeyboardInterrupt LookupError MemoryError NameError \
NotImplementedError OSError OverflowError PermissionError RecursionError RuntimeError \
StopIteration SyntaxError SystemExit TimeoutError TypeError UnicodeError ValueError \
ZeroDivisionError";

pub(super) fn fg(c: Color) -> Style {
    Style::default().fg(c)
}

pub(super) fn word_in(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// Matches tree-sitter python's `@type` heuristic: `^[A-Z].*[a-z]`.
pub(super) fn is_type_name(word: &str) -> bool {
    let mut chars = word.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_uppercase())
        && chars.any(|c| c.is_ascii_lowercase())
}

pub(super) fn st(c: Color, bold: bool, italic: bool, strike: bool) -> Style {
    let mut m = Modifier::empty();
    if bold {
        m.insert(Modifier::BOLD);
    }
    if italic {
        m.insert(Modifier::ITALIC);
    }
    if strike {
        m.insert(Modifier::CROSSED_OUT);
    }
    fg(c).add_modifier(m)
}

pub(super) fn heading_style(_level: u8) -> Style {
    st(Color::Cyan, true, false, false)
}

pub(super) fn directive_style() -> Style {
    st(Color::Magenta, true, false, false)
}
