//! Подсветка синтаксиса: язык по расширению файла, однострочный токенайзер.
//!
//! Токенайзер односторонний: блочные комментарии (`/* */`) и многострочные
//! строки между строками не отслеживаются — для терминального редактора это
//! разумный компромисс между простотой и скоростью. Цвета задаёт ui.rs.

use std::path::Path;

/// Тип токена.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Comment,
    String,
    Keyword,
    Number,
    /// Заголовок markdown (строка с #)
    Heading,
}

/// Язык по расширению файла.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Rust,
    Python,
    Lua,
    JavaScript,
    C,
    Go,
    Shell,
    /// Конфиги: toml, yaml, ini, json и прочие
    Config,
    Markdown,
    Plain,
}

/// Описание языка: префиксы комментариев, ключевые слова, правила строк.
struct LangDef {
    comments: &'static [&'static str],
    keywords: &'static [&'static str],
    /// Подсвечивать ли "..." и '...'
    quotes: bool,
    /// Подсвечивать ли `...` (шаблонные строки JS, код в markdown)
    backticks: bool,
    /// Подсвечивать ли числа
    numbers: bool,
}

const RUST_KW: &[&str] = &[
    "fn", "let", "mut", "pub", "crate", "self", "Self", "super", "use", "mod", "struct", "enum",
    "impl", "trait", "for", "while", "loop", "match", "if", "else", "return", "break", "continue",
    "const", "static", "ref", "type", "as", "in", "move", "async", "await", "dyn", "where",
    "unsafe", "extern", "macro_rules", "true", "false", "bool", "char", "str", "u8", "u16", "u32",
    "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32", "f64", "String",
    "Vec", "Option", "Result", "Box", "Rc", "Arc", "HashMap", "Some", "None", "Ok", "Err",
];

const PYTHON_KW: &[&str] = &[
    "def", "class", "return", "if", "elif", "else", "for", "while", "in", "not", "and", "or",
    "is", "import", "from", "as", "with", "try", "except", "finally", "raise", "lambda", "pass",
    "break", "continue", "global", "nonlocal", "yield", "assert", "del", "True", "False", "None",
    "self", "cls", "async", "await", "match", "case",
];

const LUA_KW: &[&str] = &[
    "local", "function", "end", "if", "then", "else", "elseif", "for", "while", "do", "return",
    "break", "goto", "nil", "true", "false", "and", "or", "not", "in", "repeat", "until", "self",
];

const JS_KW: &[&str] = &[
    "function", "const", "let", "var", "return", "if", "else", "for", "while", "do", "switch",
    "case", "default", "break", "continue", "new", "delete", "typeof", "instanceof", "in", "of",
    "class", "extends", "super", "this", "null", "undefined", "true", "false", "async", "await",
    "try", "catch", "finally", "throw", "import", "export", "from", "as", "yield", "static",
    "get", "set", "void",
];

const C_KW: &[&str] = &[
    "int", "char", "float", "double", "void", "long", "short", "unsigned", "signed", "struct",
    "union", "enum", "typedef", "sizeof", "if", "else", "for", "while", "do", "switch", "case",
    "default", "break", "continue", "return", "const", "static", "extern", "auto", "volatile",
    "include", "define", "ifdef", "ifndef", "endif", "pragma", "class", "public", "private",
    "protected", "virtual", "override", "final", "template", "typename", "namespace", "using",
    "new", "delete", "this", "nullptr", "true", "false", "NULL", "inline", "constexpr",
];

const GO_KW: &[&str] = &[
    "func", "package", "import", "type", "struct", "interface", "map", "chan", "go", "defer",
    "if", "else", "for", "range", "return", "var", "const", "switch", "case", "default", "break",
    "continue", "goto", "fallthrough", "select", "nil", "true", "false", "int", "string", "bool",
    "byte", "rune", "float32", "float64", "error", "make", "len", "cap", "append", "panic",
    "recover", "close", "new",
];

const SHELL_KW: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case",
    "esac", "function", "return", "exit", "local", "export", "readonly", "set", "unset", "shift",
    "source", "echo", "cd", "printf", "read", "declare", "alias",
];

const CONFIG_KW: &[&str] = &["true", "false", "null"];

fn def(lang: Lang) -> LangDef {
    match lang {
        Lang::Rust => LangDef { comments: &["//"], keywords: RUST_KW, quotes: true, backticks: false, numbers: true },
        Lang::Python => LangDef { comments: &["#"], keywords: PYTHON_KW, quotes: true, backticks: false, numbers: true },
        Lang::Lua => LangDef { comments: &["--"], keywords: LUA_KW, quotes: true, backticks: false, numbers: true },
        Lang::JavaScript => LangDef { comments: &["//"], keywords: JS_KW, quotes: true, backticks: true, numbers: true },
        Lang::C => LangDef { comments: &["//"], keywords: C_KW, quotes: true, backticks: false, numbers: true },
        Lang::Go => LangDef { comments: &["//"], keywords: GO_KW, quotes: true, backticks: true, numbers: true },
        Lang::Shell => LangDef { comments: &["#"], keywords: SHELL_KW, quotes: true, backticks: true, numbers: true },
        Lang::Config => LangDef { comments: &["#", ";"], keywords: CONFIG_KW, quotes: true, backticks: false, numbers: true },
        Lang::Markdown => LangDef { comments: &[], keywords: &[], quotes: false, backticks: true, numbers: false },
        Lang::Plain => LangDef { comments: &[], keywords: &[], quotes: false, backticks: false, numbers: false },
    }
}

/// Язык файла по расширению (без учёта регистра).
pub fn detect(path: Option<&Path>) -> Lang {
    let ext = path
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("rs") => Lang::Rust,
        Some("py") => Lang::Python,
        Some("lua") => Lang::Lua,
        Some("js") | Some("jsx") | Some("ts") | Some("tsx") | Some("mjs") | Some("cjs") => {
            Lang::JavaScript
        }
        Some("c") | Some("h") | Some("cpp") | Some("cc") | Some("cxx") | Some("hpp") => Lang::C,
        Some("go") => Lang::Go,
        Some("sh") | Some("bash") | Some("zsh") | Some("ksh") | Some("fish") => Lang::Shell,
        Some("md") | Some("markdown") | Some("mdown") | Some("mkd") => Lang::Markdown,
        Some("toml") | Some("yaml") | Some("yml") | Some("ini") | Some("conf") | Some("cfg")
        | Some("properties") | Some("json") | Some("jsonc") | Some("env") => Lang::Config,
        _ => Lang::Plain,
    }
}

/// Положить токен в результат, склеивая с предыдущим того же типа.
fn push_tok(out: &mut Vec<(Kind, usize, usize)>, kind: Kind, start: usize, end: usize) {
    if end <= start {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.0 == kind && last.2 == start {
            last.2 = end;
            return;
        }
    }
    out.push((kind, start, end));
}

/// Токенизировать строку: (тип, байтовый нач., байтовый конец).
/// Интервалы отсортированы и не пересекаются; Plain- пропуски допустимы.
pub fn tokenize(lang: Lang, line: &str) -> Vec<(Kind, usize, usize)> {
    let mut out: Vec<(Kind, usize, usize)> = Vec::new();
    if matches!(lang, Lang::Plain) || line.is_empty() {
        return out;
    }
    let d = def(lang);

    // Markdown: заголовок — вся строка
    if lang == Lang::Markdown && is_heading(line) {
        out.push((Kind::Heading, 0, line.len()));
        return out;
    }

    let bytes = line.as_bytes();
    let mut i = 0;
    let mut plain_start = 0; // начало необработанного участка (будущий Plain)
    while i < line.len() {
        let b = bytes[i];
        let rest = &line[i..];

        // Комментарий до конца строки
        if d.comments.iter().any(|c| rest.starts_with(c)) {
            push_tok(&mut out, Kind::Plain, plain_start, i);
            out.push((Kind::Comment, i, line.len()));
            return out;
        }

        // Строка в кавычках (или backtick): до закрывающей кавычки на той же строке
        let q = if d.quotes && (b == b'"' || b == b'\'') {
            Some(b)
        } else if d.backticks && b == b'`' {
            Some(b'`')
        } else {
            None
        };
        if let Some(q) = q {
            push_tok(&mut out, Kind::Plain, plain_start, i);
            let mut j = i + 1;
            let mut end = line.len(); // незакрытая строка — до конца
            while j < line.len() {
                if bytes[j] == b'\\' {
                    j += 2; // пропустить экранированный символ
                    continue;
                }
                if bytes[j] == q {
                    end = j + 1;
                    break;
                }
                j += 1;
            }
            out.push((Kind::String, i, end));
            i = end;
            plain_start = i;
            continue;
        }

        // Слово: ключевое слово или обычный текст
        if b.is_ascii_alphabetic() || b == b'_' {
            let mut j = i;
            while j < line.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if d.keywords.contains(&&line[i..j]) {
                push_tok(&mut out, Kind::Plain, plain_start, i);
                out.push((Kind::Keyword, i, j));
            }
            // Обычные слова не дробим — склеятся в общий Plain-участок
            i = j;
            continue;
        }

        // Число: начинается с цифры, дальше цифры/буквы/./_
        if d.numbers && b.is_ascii_digit() {
            let mut j = i;
            while j < line.len() {
                let c = bytes[j];
                if c.is_ascii_alphanumeric() || c == b'.' || c == b'_' {
                    j += 1;
                } else {
                    break;
                }
            }
            push_tok(&mut out, Kind::Plain, plain_start, i);
            out.push((Kind::Number, i, j));
            i = j;
            plain_start = i;
            continue;
        }

        // Прочее: сдвинуться на целый символ — многобайтовые (кириллица,
        // emoji) не рвём, иначе срез `&line[i..]` запаникует
        i += line[i..].chars().next().map_or(1, |c| c.len_utf8());
    }
    push_tok(&mut out, Kind::Plain, plain_start, line.len());
    out
}

/// Markdown-заголовок: 1–6 # в начале строки, затем пробел или конец строки.
fn is_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if hashes == 0 || hashes > 6 {
        return false;
    }
    let rest = &line[hashes..];
    rest.is_empty() || rest.starts_with(' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_by_extension() {
        assert_eq!(detect(Some(Path::new("a.rs"))), Lang::Rust);
        assert_eq!(detect(Some(Path::new("a.PY"))), Lang::Python); // без учёта регистра
        assert_eq!(detect(Some(Path::new("config.toml"))), Lang::Config);
        assert_eq!(detect(Some(Path::new("README.md"))), Lang::Markdown);
        assert_eq!(detect(Some(Path::new("a.txt"))), Lang::Plain);
        assert_eq!(detect(None), Lang::Plain);
        assert_eq!(detect(Some(Path::new("Makefile"))), Lang::Plain);
    }

    #[test]
    fn rust_tokens() {
        let line = "let x = 42; // foo";
        let toks = tokenize(Lang::Rust, line);
        assert!(toks.contains(&(Kind::Keyword, 0, 3)), "let: {toks:?}");
        assert!(toks.contains(&(Kind::Number, 8, 10)), "42: {toks:?}");
        assert!(toks.contains(&(Kind::Comment, 12, 18)), "// foo: {toks:?}");
    }

    #[test]
    fn string_with_escape() {
        let line = r#"let s = "a\"b";"#;
        let toks = tokenize(Lang::Rust, line);
        let strings: Vec<_> = toks.iter().filter(|t| t.0 == Kind::String).collect();
        assert_eq!(strings.len(), 1);
        assert_eq!(&line[strings[0].1..strings[0].2], "\"a\\\"b\"");
    }

    #[test]
    fn unterminated_string_to_eol() {
        let toks = tokenize(Lang::Python, "x = 'oops");
        let strings: Vec<_> = toks.iter().filter(|t| t.0 == Kind::String).collect();
        assert_eq!(strings.len(), 1);
        assert_eq!((strings[0].1, strings[0].2), (4, 9));
    }

    #[test]
    fn python_comment_and_number() {
        let toks = tokenize(Lang::Python, "x = 1.5  # comment");
        assert!(toks.contains(&(Kind::Number, 4, 7)), "{toks:?}");
        assert!(toks.contains(&(Kind::Comment, 9, 18)), "{toks:?}");
    }

    #[test]
    fn lua_double_dash_comment() {
        let toks = tokenize(Lang::Lua, "-- comment");
        assert_eq!(toks, vec![(Kind::Comment, 0, 10)]);
    }

    #[test]
    fn markdown_heading_and_code() {
        let toks = tokenize(Lang::Markdown, "# Заголовок");
        assert_eq!(toks, vec![(Kind::Heading, 0, "# Заголовок".len())]);
        let toks = tokenize(Lang::Markdown, "text `code` more");
        assert!(toks.contains(&(Kind::String, 5, 11)), "{toks:?}");
        // «#хэштег» — не заголовок
        let toks = tokenize(Lang::Markdown, "#hashtag");
        assert!(!toks.iter().any(|t| t.0 == Kind::Heading));
    }

    #[test]
    fn plain_language_no_tokens() {
        assert!(tokenize(Lang::Plain, "any text").is_empty());
    }

    #[test]
    fn multibyte_text_does_not_break() {
        // Кириллица: токенайзер не паникует и не рвёт символы
        let toks = tokenize(Lang::Rust, "let х = 42;");
        assert!(toks.contains(&(Kind::Keyword, 0, 3)), "{toks:?}");
        assert!(toks.contains(&(Kind::Number, 9, 11)), "{toks:?}");
        // Словарные комментарии с кириллицей тоже
        let toks = tokenize(Lang::Python, "x = 1  # комментарий");
        assert!(toks.iter().any(|t| t.0 == Kind::Comment), "{toks:?}");
    }

    #[test]
    fn keywords_not_inside_words() {
        // «letter» содержит «let», но подсвечиваться не должен
        let toks = tokenize(Lang::Rust, "letter");
        assert!(!toks.iter().any(|t| t.0 == Kind::Keyword));
    }

    #[test]
    fn comment_inside_string_not_a_comment() {
        // // внутри строки — часть строки, а не комментарий
        let toks = tokenize(Lang::Rust, r#"let u = "http://x";"#);
        assert!(!toks.iter().any(|t| t.0 == Kind::Comment));
        let strings: Vec<_> = toks.iter().filter(|t| t.0 == Kind::String).collect();
        assert_eq!(strings.len(), 1);
    }
}