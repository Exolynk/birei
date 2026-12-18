//! Markdown reduced to its readable text for compact, single-line displays.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, TextMergeStream};

use super::html::{html_parts, HtmlPart};

/// Returns the text of `markdown` without syntax, with blocks and line breaks as single spaces.
///
/// Used where Markdown is shown like any other short text, for example in table cells.
pub fn markdown_plain_text(markdown: &str) -> String {
    let mut text = String::with_capacity(markdown.len());
    let mut in_code_block = false;
    // escaped characters split the text, so it is merged to find escaped tags
    let parser = TextMergeStream::new(Parser::new_ext(
        markdown,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    ));
    for event in parser {
        match event {
            Event::Start(Tag::CodeBlock(_)) => in_code_block = true,
            Event::Text(part) if in_code_block => text.push_str(&part),
            Event::Text(part) | Event::Html(part) | Event::InlineHtml(part) => {
                for part in html_parts(&part) {
                    match part {
                        HtmlPart::Text(part) | HtmlPart::Unknown(part) => text.push_str(part),
                        HtmlPart::Known(tag) if tag.breaks_line() => text.push(' '),
                        // Other tags, such as subscript, stay part of the surrounding word.
                        HtmlPart::Known(_) => {}
                    }
                }
            }
            Event::Code(part) => text.push_str(&part),
            Event::End(TagEnd::CodeBlock) => {
                in_code_block = false;
                text.push(' ');
            }
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::Item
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

    /// Breaks and lists separate words, while other tags do not.
    #[test]
    fn handles_inline_tags() {
        assert_eq!(
            markdown_plain_text("one<br>two H<sub>2</sub>O <script>"),
            "one two H2O <script>"
        );
        assert_eq!(markdown_plain_text("one\n\n<br>\n\ntwo"), "one two");
        assert_eq!(
            markdown_plain_text("a<ul><li>b</li></ul>\\<br\\>f<b>e</b>tt <span class=x>c</span>"),
            "a b fett c"
        );
        assert_eq!(markdown_plain_text("```\n<br>\n```"), "<br>");
    }
}
