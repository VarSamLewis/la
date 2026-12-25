//! Lossless lexical slices for source tooling. Trivia is kept out of the AST.

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Space,
    Comment,
    String,
    Word,
    Symbol,
}

pub(crate) struct Token<'a> {
    pub text: &'a str,
    pub kind: Kind,
}

pub(crate) fn tokens(source: &str) -> Result<Vec<Token<'_>>, String> {
    let mut result = Vec::new();
    let mut offset = 0;
    while offset < source.len() {
        let rest = &source[offset..];
        let first = rest.chars().next().expect("nonempty source");
        let (kind, len) = if first.is_whitespace() {
            (
                Kind::Space,
                rest.chars()
                    .take_while(|c| c.is_whitespace())
                    .map(char::len_utf8)
                    .sum(),
            )
        } else if rest.starts_with("--") || rest.starts_with("//") {
            (Kind::Comment, rest.find('\n').unwrap_or(rest.len()))
        } else if rest.starts_with("/*") {
            (
                Kind::Comment,
                rest.find("*/")
                    .map(|end| end + 2)
                    .ok_or_else(|| location(source, offset, "unterminated block comment"))?,
            )
        } else if first == '"' {
            let (_, len) =
                crate::strings::decode(rest).map_err(|error| location(source, offset, &error))?;
            (Kind::String, len)
        } else if first.is_ascii_alphanumeric() || first == '_' {
            (
                Kind::Word,
                rest.chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .map(char::len_utf8)
                    .sum(),
            )
        } else if rest.starts_with("|>") {
            (Kind::Symbol, 2)
        } else {
            (Kind::Symbol, first.len_utf8())
        };
        result.push(Token {
            text: &rest[..len],
            kind,
        });
        offset += len;
    }
    Ok(result)
}

fn location(source: &str, offset: usize, error: &str) -> String {
    let prefix = &source[..offset];
    let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
    let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    format!("syntax error at line {line}, column {column}: {error}")
}
