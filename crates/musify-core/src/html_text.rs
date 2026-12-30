//! Plain text from server-provided biography HTML.
//!
//! Gives the text a browser's HTML parser would give for such snippets: tags and comments vanish
//! (without leaving spaces behind) and character references are decoded.

/// The names of U+00A0..=U+00FF, in order.
const LATIN1: &str = "\
    nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr \
    deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest \
    Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml \
    ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig \
    agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml \
    eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml";

/// Other names that show up in biographies; unlike the old ones they need their ";".
const NAMED: [(&str, char); 41] = [
    ("apos", '\''),
    ("OElig", '\u{152}'),
    ("oelig", '\u{153}'),
    ("Scaron", '\u{160}'),
    ("scaron", '\u{161}'),
    ("Yuml", '\u{178}'),
    ("Zcaron", '\u{17d}'),
    ("zcaron", '\u{17e}'),
    ("fnof", '\u{192}'),
    ("circ", '\u{2c6}'),
    ("tilde", '\u{2dc}'),
    ("ensp", '\u{2002}'),
    ("emsp", '\u{2003}'),
    ("thinsp", '\u{2009}'),
    ("zwnj", '\u{200c}'),
    ("zwj", '\u{200d}'),
    ("lrm", '\u{200e}'),
    ("rlm", '\u{200f}'),
    ("ndash", '\u{2013}'),
    ("mdash", '\u{2014}'),
    ("lsquo", '\u{2018}'),
    ("rsquo", '\u{2019}'),
    ("sbquo", '\u{201a}'),
    ("ldquo", '\u{201c}'),
    ("rdquo", '\u{201d}'),
    ("bdquo", '\u{201e}'),
    ("dagger", '\u{2020}'),
    ("Dagger", '\u{2021}'),
    ("bull", '\u{2022}'),
    ("hellip", '\u{2026}'),
    ("permil", '\u{2030}'),
    ("prime", '\u{2032}'),
    ("Prime", '\u{2033}'),
    ("lsaquo", '\u{2039}'),
    ("rsaquo", '\u{203a}'),
    ("euro", '\u{20ac}'),
    ("trade", '\u{2122}'),
    ("larr", '\u{2190}'),
    ("rarr", '\u{2192}'),
    ("harr", '\u{2194}'),
    ("minus", '\u{2212}'),
];

/// Numbers 0x80..=0x9F mean their Windows-1252 characters in HTML.
const WINDOWS_1252: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
];

/// The text of an HTML snippet, trimmed.
pub fn strip_html(html: &str) -> String {
    let html = html.replace("\r\n", "\n").replace('\r', "\n");
    let mut text = String::with_capacity(html.len());
    let mut rest = html.as_str();
    while let Some(start) = rest.find('<') {
        decode_into(&rest[..start], &mut text);
        rest = skip_markup(&rest[start..], &mut text);
    }
    decode_into(rest, &mut text);
    text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .to_owned()
}

/// `input` starts with "<". Returns what follows the markup; a "<" that opens nothing is text.
fn skip_markup<'a>(input: &'a str, text: &mut String) -> &'a str {
    let after = &input[1..];
    let bytes = after.as_bytes();
    match bytes.first() {
        Some(b'!') => match after.strip_prefix("!--") {
            // "<!-->" and "<!--->" are complete (empty) comments.
            Some(body) => body
                .strip_prefix('>')
                .or_else(|| body.strip_prefix("->"))
                .unwrap_or_else(|| body.split_once("-->").map_or("", |(_, rest)| rest)),
            None => after_close(after),
        },
        Some(b'?') => after_close(after),
        Some(b'/') => match bytes.get(1) {
            Some(c) if c.is_ascii_alphabetic() => skip_tag(&after[1..]).1,
            Some(_) => after_close(after),
            None => {
                text.push_str("</");
                ""
            }
        },
        Some(c) if c.is_ascii_alphabetic() => {
            let (name, rest) = skip_tag(after);
            if name.eq_ignore_ascii_case("script") || name.eq_ignore_ascii_case("style") {
                skip_raw_text(rest, name)
            } else {
                rest
            }
        }
        _ => {
            text.push('<');
            after
        }
    }
}

fn after_close(input: &str) -> &str {
    input.split_once('>').map_or("", |(_, rest)| rest)
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r')
}

/// The position of the first byte from `from` on that `keep` rejects.
fn skip_while(bytes: &[u8], from: usize, keep: impl Fn(u8) -> bool) -> usize {
    bytes[from..]
        .iter()
        .position(|&b| !keep(b))
        .map_or(bytes.len(), |n| from + n)
}

/// `input` starts with a tag name. Returns the name and what follows the tag's ">". Attribute values
/// in quotes may contain ">"; a tag that never ends takes the rest with it.
fn skip_tag(input: &str) -> (&str, &str) {
    let bytes = input.as_bytes();
    let name_end = skip_while(bytes, 0, |b| !is_space(b) && b != b'/' && b != b'>');
    let name = &input[..name_end];
    let mut i = name_end;
    loop {
        i = skip_while(bytes, i, |b| is_space(b) || b == b'/');
        match bytes.get(i) {
            None => return (name, ""),
            Some(b'>') => return (name, &input[i + 1..]),
            Some(_) => {}
        }
        // The attribute name; its first character may even be "=".
        i = skip_while(bytes, i + 1, |b| {
            !is_space(b) && !matches!(b, b'/' | b'>' | b'=')
        });
        i = skip_while(bytes, i, is_space);
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i = skip_while(bytes, i + 1, is_space);
        match bytes.get(i) {
            Some(&quote @ (b'"' | b'\'')) => {
                let end = skip_while(bytes, i + 1, |b| b != quote);
                if end == bytes.len() {
                    return (name, "");
                }
                i = end + 1;
            }
            _ => i = skip_while(bytes, i, |b| !is_space(b) && b != b'>'),
        }
    }
}

/// Skips the content of a script or style element, which is not text for the reader.
fn skip_raw_text<'a>(input: &'a str, name: &str) -> &'a str {
    for (start, _) in input.match_indices("</") {
        let tail = &input[start + 2..];
        let bytes = tail.as_bytes();
        let closes = bytes.len() > name.len()
            && bytes[..name.len()].eq_ignore_ascii_case(name.as_bytes())
            && (is_space(bytes[name.len()]) || matches!(bytes[name.len()], b'/' | b'>'));
        if closes {
            return skip_tag(tail).1;
        }
    }
    ""
}

/// Appends `text` with its character references decoded.
fn decode_into(mut text: &str, out: &mut String) {
    while let Some((before, rest)) = text.split_once('&') {
        out.push_str(before);
        text = rest;
        match character_reference(rest) {
            Some((c, len)) => {
                out.push(c);
                text = &rest[len..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(text);
}

/// `input` follows a "&". Returns the character and how many bytes the reference takes.
fn character_reference(input: &str) -> Option<(char, usize)> {
    if let Some(number) = input.strip_prefix('#') {
        return numeric_reference(number).map(|(c, len)| (c, len + 1));
    }
    let end = skip_while(input.as_bytes(), 0, |b| b.is_ascii_alphanumeric());
    let name = &input[..end];
    if input[end..].starts_with(';') {
        let named = NAMED.iter().find(|(n, _)| *n == name).map(|&(_, c)| c);
        if let Some(c) = named.or_else(|| old_reference(name)) {
            return Some((c, end + 1));
        }
    }
    // The old references also work without ";", even with letters right behind them.
    (1..=end)
        .rev()
        .find_map(|len| old_reference(&name[..len]).map(|c| (c, len)))
}

fn old_reference(name: &str) -> Option<char> {
    match name {
        "amp" | "AMP" => Some('&'),
        "lt" | "LT" => Some('<'),
        "gt" | "GT" => Some('>'),
        "quot" | "QUOT" => Some('"'),
        "COPY" => Some('©'),
        "REG" => Some('®'),
        _ => (0xa0..)
            .zip(LATIN1.split_ascii_whitespace())
            .find(|&(_, n)| n == name)
            .and_then(|(code, _)| char::from_u32(code)),
    }
}

/// `input` follows "&#".
fn numeric_reference(input: &str) -> Option<(char, usize)> {
    let (radix, prefix) = match input.as_bytes().first() {
        Some(b'x' | b'X') => (16, 1),
        _ => (10, 0),
    };
    let mut code = 0u32;
    let mut len = prefix;
    for c in input[prefix..].chars() {
        let Some(digit) = c.to_digit(radix) else {
            break;
        };
        code = code.saturating_mul(radix).saturating_add(digit);
        len += 1;
    }
    if len == prefix {
        return None;
    }
    if input[len..].starts_with(';') {
        len += 1;
    }
    let c = match code {
        0 => '\u{fffd}',
        0x80..=0x9f => WINDOWS_1252[(code - 0x80) as usize],
        _ => char::from_u32(code).unwrap_or('\u{fffd}'),
    };
    Some((c, len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_html_from_biographies() {
        assert_eq!(
            strip_html("<p>Hello <a href='x'>world</a></p>"),
            "Hello world"
        );
        assert_eq!(strip_html("  <p>one</p><br/><p>two</P >  "), "onetwo");
        assert_eq!(strip_html("a <!-- <b> --> b<!---->c"), "a  bc");
        assert_eq!(strip_html("<a title=\"1 > 0\" data-x = '>'>x</a>"), "x");
        assert_eq!(strip_html("<!DOCTYPE html><?xml ?>y</ 2>"), "y");
        assert_eq!(strip_html("line\r\nbreak"), "line\nbreak");
    }

    #[test]
    fn keeps_what_is_not_markup() {
        assert_eq!(strip_html("1 < 2 and 3 > 2 <3"), "1 < 2 and 3 > 2 <3");
        assert_eq!(strip_html("AT&T &unknown; & done"), "AT&T &unknown; & done");
    }

    #[test]
    fn decodes_character_references() {
        assert_eq!(
            strip_html("Tom &amp; Jerry &lt;b&gt; &quot;x&quot; &#39;y&#x27; &nbsp;"),
            "Tom & Jerry <b> \"x\" 'y'"
        );
        assert_eq!(
            strip_html("caf&eacute; &auml;&Ouml;&szlig; &hellip;&ndash;"),
            "café äÖß …–"
        );
        assert_eq!(strip_html("&#150; &#xE9; &#0;"), "– é \u{fffd}");
        assert_eq!(strip_html("&amp&copy 2026"), "&© 2026");
        assert_eq!(strip_html("&#; &#x; &"), "&#; &#x; &");
    }

    #[test]
    fn drops_scripts_styles_and_unfinished_tags() {
        assert_eq!(
            strip_html("<style>p{}</style><SCRIPT>if (a</b) {}</script >text"),
            "text"
        );
        assert_eq!(strip_html("text <a href=\"x"), "text");
        assert_eq!(strip_html(""), "");
    }
}
