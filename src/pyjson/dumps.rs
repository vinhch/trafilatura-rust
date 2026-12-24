//! The string part of Python's `json.dumps`.

/// `s` as one JSON string, as `json.dumps(s, ensure_ascii=False)` writes it: `"`, `\`, `\n`, `\r`,
/// `\t`, `\b` and `\f` escaped, other code points below U+0020 as `\u00XX`, the rest raw.
// upstream: json.dumps (CPython)
pub fn dumps_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        let short = match c {
            '"' => '"',
            '\\' => '\\',
            '\n' => 'n',
            '\r' => 'r',
            '\t' => 't',
            '\u{8}' => 'b',
            '\u{c}' => 'f',
            c if c < ' ' => {
                out.push('\\');
                out.push('u');
                out.push_str("00");
                let code = u32::from(c);
                out.extend(
                    [code >> 4, code & 15]
                        .map(|nibble| char::from_digit(nibble, 16).unwrap_or('0')),
                );
                continue;
            }
            c => {
                out.push(c);
                continue;
            }
        };
        out.push('\\');
        out.push(short);
    }
    out.push('"');
    out
}
