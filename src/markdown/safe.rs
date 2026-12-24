//! Converts untrusted Markdown to HTML without raw HTML or unsafe link and image targets.

use pulldown_cmark::{html, Event, Options, Parser, Tag, TagEnd, TextMergeStream};

use super::dom::escape_html_text;
use super::html::{html_parts, HtmlPart};

/// How images in the Markdown are rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Images {
    /// Images are left out and only their alt text is shown, so nothing is fetched.
    Remove,
    /// Images with web or root-relative sources are kept; others show their alt text.
    SafeSources,
}

/// Allows explicit web, email, root-relative and fragment links only.
pub(crate) fn safe_url(url: &str) -> bool {
    if url.chars().any(|c| c.is_control() || c == '\\') {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
        || lower.starts_with('#')
        || (lower.starts_with('/') && !lower.starts_with("//"))
}

/// Allows web and root-relative image sources, such as uploaded `/api/file/…` images.
fn safe_image_url(url: &str) -> bool {
    safe_url(url) && !url.to_ascii_lowercase().starts_with("mailto:") && !url.starts_with('#')
}

/// Renders the known HTML tags in `text` and escapes everything else.
///
/// Returns `None` when `text` has no known tags. `keep_entities` is set for text from HTML, where
/// entities such as `&amp;` are not resolved yet.
fn render_known_tags(text: &str, keep_entities: bool) -> Option<String> {
    let parts = html_parts(text);
    if !parts.iter().any(|part| matches!(part, HtmlPart::Known(_))) {
        return None;
    }
    let html = parts
        .into_iter()
        .map(|part| match part {
            HtmlPart::Known(tag) => tag.html(),
            HtmlPart::Text(text) if keep_entities => text.replace('<', "&lt;").replace('>', "&gt;"),
            HtmlPart::Text(text) | HtmlPart::Unknown(text) => escape_html_text(text),
        })
        .collect();
    Some(html)
}

/// Renders Markdown with tables and strikethrough, escaping raw HTML and dropping unsafe targets.
///
/// Only a few formatting tags are kept, without their attributes: those the editor stores itself
/// and those of older content. They also count when they are escaped, as in `\<br\>`, because the
/// editor escaped them for a while with every save.
pub(crate) fn safe_markdown_html(value: &str, images: Images) -> String {
    let mut links = Vec::new();
    let mut kept_images = Vec::new();
    let mut in_code_block = false;
    // escaped characters split the text, so it is merged to find escaped tags
    let events = TextMergeStream::new(Parser::new_ext(
        value,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    ))
    .filter_map(|event| match event {
        // without an own element, the text of a block after a table would be saved as a table row
        Event::Start(Tag::HtmlBlock) => Some(Event::InlineHtml("<div>".into())),
        Event::End(TagEnd::HtmlBlock) => Some(Event::InlineHtml("</div>\n".into())),
        Event::Html(text) | Event::InlineHtml(text) => Some(match render_known_tags(&text, true) {
            Some(html) => Event::InlineHtml(html.into()),
            None => Event::Text(text),
        }),
        Event::Text(text) if !in_code_block => Some(match render_known_tags(&text, false) {
            Some(html) => Event::InlineHtml(html.into()),
            None => Event::Text(text),
        }),
        Event::Start(Tag::CodeBlock(_)) => {
            in_code_block = true;
            Some(event)
        }
        Event::End(TagEnd::CodeBlock) => {
            in_code_block = false;
            Some(event)
        }
        Event::Start(Tag::Image { ref dest_url, .. }) => {
            let allowed = images == Images::SafeSources && safe_image_url(dest_url);
            kept_images.push(allowed);
            allowed.then_some(event)
        }
        Event::End(TagEnd::Image) => kept_images.pop().unwrap_or(false).then_some(event),
        Event::Start(Tag::Link { ref dest_url, .. }) => {
            let allowed = safe_url(dest_url);
            links.push(allowed);
            allowed.then_some(event)
        }
        Event::End(TagEnd::Link) => links.pop().unwrap_or(false).then_some(event),
        event => Some(event),
    });
    let mut output = String::new();
    html::push_html(&mut output, events);
    output
}

#[cfg(test)]
mod tests {
    use super::super::from_html::tests::markdown_from_html;
    use super::*;

    /// Keeps standard Markdown formatting and safe links.
    #[test]
    fn renders_formatting() {
        let html = safe_markdown_html(
            "**Bold** and `code`\n\n- item\n\n[web](https://example.com)",
            Images::Remove,
        );
        assert!(html.contains("<strong>Bold</strong>"));
        assert!(html.contains("<code>code</code>"));
        assert!(html.contains("<li>item</li>"));
        assert!(html.contains("href=\"https://example.com\""));
    }

    /// Untrusted markup and images cannot execute code or load remote assets.
    #[test]
    fn blocks_active_content() {
        let html = safe_markdown_html("<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>\n\n![alt](https://example.com/pixel)\n\n[bad](javascript:alert%281%29)", Images::Remove);
        assert!(!html.contains("<script>"));
        assert!(!html.contains("<img"));
        assert!(!html.contains("href="));
        assert!(html.contains("alt"));
        assert!(html.contains("&lt;script&gt;"));
    }

    /// Editor content keeps safe images, while raw HTML, script URLs and event handlers stay text.
    #[test]
    fn editor_html_keeps_safe_images_only() {
        let html = safe_markdown_html(
            "Hi <img src=x onerror=alert(1)>\n\n<iframe src=\"javascript:alert(1)\"></iframe>\n\n[klick](javascript:alert(1))\n\n![upload](/api/file/1)\n\n![web](https://example.com/a.png)\n\n![bad](javascript:alert(1))\n\n![data](data:image/svg+xml,x)",
            Images::SafeSources,
        );
        assert!(!html.contains("<iframe"));
        // The script URL survives only inside the escaped iframe text, never as a link.
        assert!(!html.contains("<a "));
        assert!(!html.contains("src=\"data:"));
        assert!(html.contains("&lt;iframe"));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(html.contains("<img src=\"/api/file/1\" alt=\"upload\" />"));
        assert!(html.contains("<img src=\"https://example.com/a.png\" alt=\"web\" />"));
        assert!(html.contains("bad"));
        assert_eq!(html.matches("<img").count(), 2);
    }

    /// Line breaks in table cells, as the editor stores them, render as breaks.
    #[test]
    fn renders_breaks_in_table_cells() {
        let html = safe_markdown_html(
            "| a | b |\n|---|---|\n| Anamnese:<br>Zeile 2<br/>Zeile 3<br />Ende | x |",
            Images::Remove,
        );
        assert!(html.contains("<td>Anamnese:<br />Zeile 2<br />Zeile 3<br />Ende</td>"));
        assert!(!html.contains("&lt;br"));
    }

    /// A break on its own line renders as a break instead of visible text.
    #[test]
    fn renders_standalone_breaks() {
        let html = safe_markdown_html("text\n\n<br>\n\nmore", Images::Remove);
        assert!(html.contains("<br />"));
        assert!(!html.contains("&lt;br"));
    }

    /// Subscript and superscript, as the editor stores them, are kept.
    #[test]
    fn keeps_subscript_and_superscript() {
        let html = safe_markdown_html("H<sub>2</sub>O and m<SUP>2</SUP>", Images::Remove);
        assert!(html.contains("H<sub>2</sub>O and m<sup>2</sup>"));
    }

    /// Formatting of older content is kept, while styling wrappers only leave their text.
    #[test]
    fn keeps_older_formatting() {
        let html = safe_markdown_html(
            "| a |\n|---|\n| 03.08.:<ul><li class=\"x\">kühl</li></ul><span style=\"color: red\">AZ: g</span><B>fett</B> |",
            Images::Remove,
        );
        assert!(html.contains("<td>03.08.:<ul><li>kühl</li></ul>AZ: g<b>fett</b></td>"));
    }

    /// Lists on their own lines are HTML blocks, whose text may contain entities.
    #[test]
    fn keeps_older_blocks() {
        let html = safe_markdown_html(
            "<ul>\n  <li>a &amp; b</li>\n  <li><script>x</script></li>\n</ul>",
            Images::Remove,
        );
        assert!(html.contains("<li>a &amp; b</li>"));
        assert!(html.contains("<li>&lt;script&gt;x&lt;/script&gt;</li>"));
        assert!(html.contains("</ul>"));
    }

    /// Tags which the editor escaped are rendered again, with the Markdown around them.
    #[test]
    fn renders_escaped_tags() {
        let html = safe_markdown_html(
            "| a |\n|---|\n| one\\<br\\>**two**\\<span style=\"font: my\\_font\"\\>a\\_b\\</span\\> |\n\n\\<ul\\>\\<li\\>x\\_y\\</li\\>\\</ul\\>",
            Images::Remove,
        );
        assert!(html.contains("<td>one<br /><strong>two</strong>a_b</td>"));
        assert!(html.contains("<ul><li>x_y</li></ul>"));

        let html = safe_markdown_html("\\<script\\>\\<br\\> 1 \\< 2 &amp; 3", Images::Remove);
        assert!(html.contains("&lt;script&gt;<br /> 1 &lt; 2 &amp; 3"));
    }

    /// Code shows tags on purpose.
    #[test]
    fn keeps_tags_in_code() {
        let html = safe_markdown_html("`<br>`\n\n```\n<b>x</b>\n```", Images::Remove);
        assert!(html.contains("<code>&lt;br&gt;</code>"));
        assert!(html.contains("&lt;b&gt;x&lt;/b&gt;"));
    }

    /// Attributes are dropped and tags outside of the list stay visible text.
    #[test]
    fn escapes_other_html() {
        let html = safe_markdown_html(
            "a <b onclick=\"alert(1)\">x</b> <a href=\"javascript:alert(1)\">l</a> <br onmouseover=alert(1)>\n\n<ul onclick=\"alert(1)\"><img src=x onerror=alert(1)>\n\n\\<img src=x onerror=alert(1)\\>\\<i onclick=alert(1)\\>",
            Images::SafeSources,
        );
        assert!(html.contains("a <b>x</b> &lt;a href="));
        assert!(html.contains("<ul>&lt;img src=x onerror=alert(1)&gt;"));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;<i>"));
        for unsafe_html in ["<a ", "<img", "<b ", "<br on", "<ul ", "<i "] {
            assert!(!html.contains(unsafe_html));
        }
    }

    /// Editing older content stores Markdown without escaped tags.
    #[test]
    fn edits_older_content() {
        let edit = |markdown| markdown_from_html(&safe_markdown_html(markdown, Images::Remove));
        assert_eq!(edit("<ul><li>a</li><li><b>b</b></li></ul>"), "* a\n* **b**");
        let table = edit("| a |\n|---|\n| one\\<br\\><span style=\"x\">two</span> |");
        assert!(table.ends_with("|one  <br/>two|"));
    }

    /// HTML blocks after a table stay below it when the content is edited.
    #[test]
    fn keeps_blocks_below_tables() {
        let edit =
            |markdown: &str| markdown_from_html(&safe_markdown_html(markdown, Images::SafeSources));
        let table = "|a|\n|---|\n|1|";
        for (block, saved) in [
            ("<div>x</div>", "\\<div\\>x\\</div\\>"),
            ("<p>x</p>\n\ny", "\\<p\\>x\\</p\\>\n\ny"),
            ("<ul><li>x</li></ul>", "* x"),
            ("<ul>\n<li>x</li>\n</ul>\n\ny", "* x\n\ny"),
        ] {
            let markdown = edit(&format!("{table}\n\n{block}"));
            assert!(markdown.starts_with('|'));
            assert!(markdown.ends_with(&format!("|\n\n{saved}")), "{markdown:?}");
            // saving again changes nothing
            assert_eq!(edit(&markdown), markdown);
        }
    }

    /// Rejects browser URL normalization tricks and non-web schemes.
    #[test]
    fn validates_urls() {
        for url in [
            "javascript:alert(1)",
            "data:text/html,x",
            "//evil.com",
            "/\\evil.com",
            "https://good.com\n",
        ] {
            assert!(!safe_url(url));
        }
        for url in [
            "HTTPS://example.com",
            "mailto:a@example.com",
            "/record",
            "#name",
        ] {
            assert!(safe_url(url));
        }
        assert!(!safe_image_url("mailto:a@example.com"));
        assert!(!safe_image_url("#name"));
        assert!(safe_image_url("/api/file/1"));
    }
}
