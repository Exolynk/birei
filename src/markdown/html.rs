//! Finds the HTML tags in Markdown that may be rendered.

/// Tags which are rendered without their attributes.
///
/// The editor stores `br`, `sub` and `sup` itself, because Markdown has no syntax for them. The
/// others are part of content from earlier editors and become Markdown when it is edited.
const RENDERED_TAGS: &[&str] = &[
    "br", "sub", "sup", "b", "strong", "i", "em", "u", "s", "del", "ul", "ol", "li",
];

/// Tags which only carried styling in older content; they are dropped and their text is kept.
const DROPPED_TAGS: &[&str] = &["span", "font"];

/// A part of a text with HTML tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HtmlPart<'a> {
    /// Text between the tags, and everything that only looks like a tag.
    Text(&'a str),
    /// A tag that is not allowed and has to be shown as text.
    Unknown(&'a str),
    /// A tag that may be rendered or dropped.
    Known(KnownTag),
}

/// A tag that may be rendered or dropped. It has no attributes, so no styles, event handlers or
/// URLs get through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KnownTag {
    /// Name of the tag, or `None` when the tag is dropped.
    name: Option<&'static str>,
    /// Whether this is a closing tag.
    closing: bool,
}

impl KnownTag {
    /// Returns the HTML to render, which is empty for dropped tags.
    pub(crate) fn html(self) -> String {
        match self.name {
            None => String::new(),
            // browsers also treat `</br>` as a break
            Some("br") => "<br />".to_owned(),
            Some(name) if self.closing => format!("</{name}>"),
            Some(name) => format!("<{name}>"),
        }
    }

    /// Returns whether the tag starts a new line, so that it separates words.
    pub(crate) fn breaks_line(self) -> bool {
        matches!(self.name, Some("br" | "ul" | "ol" | "li"))
    }
}

/// Splits `text` at its HTML tags.
pub(crate) fn html_parts(text: &str) -> Vec<HtmlPart<'_>> {
    let mut parts = Vec::new();
    let mut text_start = 0;
    let mut position = 0;
    while let Some(offset) = text[position..].find('<') {
        let start = position + offset;
        let Some((length, tag)) = parse_tag(&text[start..]) else {
            position = start + 1;
            continue;
        };
        if text_start < start {
            parts.push(HtmlPart::Text(&text[text_start..start]));
        }
        position = start + length;
        text_start = position;
        parts.push(tag.map_or(HtmlPart::Unknown(&text[start..position]), HtmlPart::Known));
    }
    if text_start < text.len() {
        parts.push(HtmlPart::Text(&text[text_start..]));
    }
    parts
}

/// Parses the tag at the start of `text` and returns its length, and the tag when it is known.
fn parse_tag(text: &str) -> Option<(usize, Option<KnownTag>)> {
    let closing = text.starts_with("</");
    let name_start = if closing { 2 } else { 1 };
    let rest = &text[name_start..];
    let name_length = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let (name, attributes) = rest.split_at(name_length);
    let is_complete = attributes.starts_with(|c: char| c.is_whitespace() || c == '/' || c == '>');
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) || !is_complete {
        return None;
    }

    // a `>` inside of a quoted attribute does not end the tag
    let mut quote = None;
    let end = attributes.char_indices().find_map(|(index, c)| {
        match (quote, c) {
            (None, '>') => return Some(index),
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if open == c => quote = None,
            _ => {}
        }
        None
    })?;

    let find = |tags: &[&'static str]| tags.iter().copied().find(|t| t.eq_ignore_ascii_case(name));
    let tag = match find(RENDERED_TAGS) {
        Some(name) => Some(KnownTag {
            name: Some(name),
            closing,
        }),
        None => find(DROPPED_TAGS).map(|_| KnownTag {
            name: None,
            closing,
        }),
    };
    Some((name_start + name_length + end + 1, tag))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders the known tags of `text` and marks unknown ones.
    fn show(text: &str) -> String {
        html_parts(text)
            .into_iter()
            .map(|part| match part {
                HtmlPart::Text(text) => text.to_owned(),
                HtmlPart::Unknown(tag) => format!("[{tag}]"),
                HtmlPart::Known(tag) => tag.html(),
            })
            .collect()
    }

    /// Known tags lose their attributes and get one spelling.
    #[test]
    fn normalizes_known_tags() {
        assert_eq!(show("<BR><br/><br class=x></br>"), "<br />".repeat(4));
        assert_eq!(show("<LI onclick=\"x\">a</LI >"), "<li>a</li>");
        assert_eq!(show("<span title=\"a > b\">x</span><font>y</font>"), "xy");
    }

    /// Everything else is kept apart, so that it can be escaped.
    #[test]
    fn finds_unknown_tags() {
        assert_eq!(show("<script>x</script>"), "[<script>]x[</script>]");
        assert_eq!(show("<spanx><img src=x>"), "[<spanx>][<img src=x>]");
        assert_eq!(show("1 < 2 <b"), "1 < 2 <b");
        assert_eq!(show("<"), "<");
        assert_eq!(show("ü<ü>"), "ü<ü>");
    }
}
