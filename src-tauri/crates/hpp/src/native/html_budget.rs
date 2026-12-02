//! A tighter estimate for unambiguous, balanced HTML. The caller retains the
//! conservative estimate for HTML5 recovery, tables, foreign content, etc.
use super::{
    HTML_ATTRIBUTE_CHARGE, HTML_CLONED_ATTRIBUTE_CHARGE, HTML_DOCUMENT_BASE_CHARGE,
    HTML_MARKUP_CHARGE, HTML_NATIVE_MEMORY_LIMIT, HTML_SOURCE_BYTE_CHARGE,
};
use once_cell::sync::Lazy;
use regex::Regex;

// Only recognise complete attributes. Quotes, spacing and boolean attributes
// must agree with HTML tokenization before we count a name/value pair once.
static ATTRIBUTE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"^[\t\n\x0C\r ]+[a-zA-Z_:][a-zA-Z0-9_:.-]*(?:[\t\n\x0C\r ]*=[\t\n\x0C\r ]*(?:"[^"<>]*"|'[^'<>]*'|[^\s"'=<>`]+))?"#)
        .expect("valid attribute syntax")
});

pub(super) fn balanced_charge(html: &str) -> Option<usize> {
    // Input is limited to 8 MiB before this check. Store borrowed names only.
    let mut open = Vec::new();
    let mut starts = 0usize;
    let mut ends = 0usize;
    let mut attrs = 0usize;
    let mut max_attrs = 0usize;
    let mut in_formatting = false;

    for part in html.split('<').skip(1) {
        let (tag, _) = part.split_once('>')?;
        if let Some(name) = tag.strip_prefix('/') {
            let name =
                name.trim_end_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c'));
            if open.pop() != Some(name) {
                return None;
            }
            if formatting(name) {
                in_formatting = false;
            }
            ends += 1;
            continue;
        }
        if matches!(open.last(), Some(&"script" | &"style" | &"title")) {
            return None;
        }
        if tag.eq_ignore_ascii_case("!doctype html") && starts == 0 {
            starts += 1;
            continue;
        }
        if tag.starts_with("!--") && tag.ends_with("--") {
            starts += 1;
            continue;
        }
        let end = tag
            .find(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c') || c == '/')
            .unwrap_or(tag.len());
        let (name, mut rest) = tag.split_at(end);
        let void = match name {
            "br" | "hr" | "img" | "input" | "link" | "meta" | "source" | "wbr" => true,
            "html" | "head" | "body" | "title" | "script" | "style" | "main" | "nav"
            | "section" | "article" | "aside" | "header" | "footer" | "div" | "ul" | "ol"
            | "li" | "p" | "span" | "a" | "b" | "i" | "em" | "strong" | "small" | "time" | "h1"
            | "h2" | "h3" | "h4" | "h5" | "h6" | "figure" | "figcaption" => false,
            _ => return None,
        };
        // Block elements or nested formatting can trigger HTML5 reconstruction.
        if in_formatting && !matches!(name, "span" | "img" | "br" | "wbr" | "time") {
            return None;
        }
        if !void {
            if open.len() >= 128 {
                return None;
            }
            open.push(name);
            in_formatting |= formatting(name);
        }
        let mut count = 0;
        while let Some(attr) = ATTRIBUTE.find(rest) {
            rest = &rest[attr.end()..];
            count += 1;
            if attrs + count > HTML_NATIVE_MEMORY_LIMIT / HTML_ATTRIBUTE_CHARGE {
                return None;
            }
        }
        let tail = rest.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c'));
        if !(tail.is_empty() || void && tail == "/") {
            return None;
        }
        starts += 1;
        attrs += count;
        max_attrs = max_attrs.max(count);
    }
    if !open.is_empty() {
        return None;
    }
    // Reserve space for text/implicit nodes at closing tags as well. Keep a
    // per-token attribute reconstruction allowance, even on this simpler path.
    HTML_DOCUMENT_BASE_CHARGE
        .checked_add(html.len().checked_mul(HTML_SOURCE_BYTE_CHARGE)?)?
        .checked_add(starts.checked_mul(HTML_MARKUP_CHARGE)?)?
        .checked_add(ends.checked_mul(HTML_MARKUP_CHARGE / 2)?)?
        .checked_add(attrs.checked_mul(HTML_ATTRIBUTE_CHARGE)?)?
        .checked_add(
            (starts + ends)
                .checked_mul(max_attrs)?
                .checked_mul(HTML_CLONED_ATTRIBUTE_CHARGE)?,
        )
}

fn formatting(name: &str) -> bool {
    matches!(name, "a" | "b" | "i" | "em" | "strong" | "small")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_values_and_boolean_attributes_are_counted_once() {
        let html = r#"<!DOCTYPE html><div hidden class="tile large" data-id='1'><img src="cover.jpg" /></div>"#;
        let expected = HTML_DOCUMENT_BASE_CHARGE
            + html.len() * HTML_SOURCE_BYTE_CHARGE
            + 3 * HTML_MARKUP_CHARGE
            + HTML_MARKUP_CHARGE / 2
            + 4 * HTML_ATTRIBUTE_CHARGE
            + 4 * 3 * HTML_CLONED_ATTRIBUTE_CHARGE;
        assert_eq!(balanced_charge(html), Some(expected));
    }

    #[test]
    fn complex_or_ambiguous_markup_uses_conservative_accounting() {
        for html in [
            "<ul><li>One<li>Two</ul>",
            "<table><tr><td>Title</td></tr></table>",
            "<a><div>Title</div></a>",
            r#"<div title="unclosed>text</div>"#,
            "<script>const title = '<span>title</span>';</script>",
        ] {
            assert_eq!(balanced_charge(html), None, "{html}");
        }
    }
}
