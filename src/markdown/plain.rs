//! Markdown reduced to its readable text for compact, single-line displays.

use pulldown_cmark::{Event, Options, Parser, TagEnd};

use super::safe::legacy_inline_html;

/// Returns the text of `markdown` without syntax, with blocks and line breaks as single spaces.
///
/// Used where Markdown is shown like any other short text, for example in table cells.
pub fn markdown_plain_text(markdown: &str) -> String {
    let mut text = String::with_capacity(markdown.len());
    let parser = Parser::new_ext(
        markdown,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    );
    for event in parser {
        match event {
            Event::InlineHtml(part) => match legacy_inline_html(&part) {
                // Kept formatting tags such as `<br>` separate words, styling wrappers vanish.
                Some(html) if html.is_empty() => {}
                Some(_) => text.push(' '),
                None => text.push_str(&part),
            },
            Event::Text(part) | Event::Code(part) | Event::Html(part) => {
                text.push_str(&part);
            }
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::Item
                | TagEnd::CodeBlock
                | TagEnd::TableCell
                | TagEnd::TableRow,
            ) => text.push(' '),
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::markdown_plain_text;

    /// Syntax is dropped and blocks become single spaces.
    #[test]
    fn strips_markdown_syntax() {
        let markdown =
            "Title\n=====\n\nSome **bold** and *italic* text.\n\n* One\n* Two\n\n> Quote\n\n`code`";
        assert_eq!(
            markdown_plain_text(markdown),
            "Title Some bold and italic text. One Two Quote code"
        );
    }

    /// Legacy line breaks separate words and styling wrappers leave only their text.
    #[test]
    fn drops_legacy_tags() {
        assert_eq!(
            markdown_plain_text("AZ: g<br>NZ: <span style=\"color: red\">m</span> <script>"),
            "AZ: g NZ: m <script>"
        );
    }
}
