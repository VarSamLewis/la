//! Source string decoding shared by parsing and source formatting.

/// Decode one double-quoted string, returning its value and consumed byte count.
pub fn decode(source: &str) -> Result<(String, usize), String> {
    if !source.starts_with('"') {
        return Err("expected a double-quoted string".into());
    }
    let mut chars = source.char_indices().skip(1);
    let mut value = String::new();
    while let Some((offset, ch)) = chars.next() {
        match ch {
            '"' => return Ok((value, offset + 1)),
            '\n' | '\r' => {
                return Err("raw newlines are not allowed in strings; use \\n or \\r".into());
            }
            '\\' => {
                let Some((_, escape)) = chars.next() else {
                    return Err("unterminated string escape".into());
                };
                value.push(match escape {
                    '"' => '"',
                    '\\' => '\\',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'u' => {
                        if chars.next().map(|(_, c)| c) != Some('{') {
                            return Err("Unicode escapes require \\u{hex_digits}".into());
                        }
                        let mut digits = String::new();
                        loop {
                            match chars.next() {
                                Some((_, '}')) => break,
                                Some((_, c)) if c.is_ascii_hexdigit() && digits.len() < 6 => digits.push(c),
                                _ => return Err("invalid Unicode escape; expected 1–6 hexadecimal digits and `}`".into()),
                            }
                        }
                        u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32)
                            .ok_or("Unicode escape must denote a Unicode scalar value")?
                    }
                    _ => return Err(format!("unknown string escape `\\{escape}`")),
                });
            }
            _ => value.push(ch),
        }
    }
    Err("unterminated string literal".into())
}
