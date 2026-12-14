//! Converts untrusted Markdown to HTML without raw HTML or unsafe link and image targets.

use pulldown_cmark::{html, Event, Options, Parser, Tag, TagEnd};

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

/// Formatting tags from earlier editors that are kept when they have no attributes.
///
/// Table cells cannot hold Markdown line breaks or lists, so the editor itself stores `<br/>`
/// there (see `html2md`), and older content uses these tags throughout.
const LEGACY_TAGS: &[&str] = &[
    "br", "b", "strong", "i", "em", "u", "s", "del", "sub", "sup", "ul", "ol", "li",
];

/// Tags that only carried styling in older content; they are dropped and their text is kept.
const STYLE_ONLY_TAGS: &[&str] = &["span", "font"];

/// Maps one inline HTML tag to the HTML that may be rendered for it.
///
/// Returns the normalized tag for attribute-free [`LEGACY_TAGS`], an empty string for
/// [`STYLE_ONLY_TAGS`] (with any attributes) and `None` for everything else, which is then
/// shown as text. Kept tags never carry attributes, so no styles, handlers or URLs get through.
pub(crate) fn legacy_inline_html(tag: &str) -> Option<String> {
    let inner = tag.trim().strip_prefix('<')?.strip_suffix('>')?;
    let (closing, inner) = match inner.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, inner),
    };
    let name_end = inner
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(inner.len());
    let (name, rest) = inner.split_at(name_end);
    let name = name.to_ascii_lowercase();
    if STYLE_ONLY_TAGS.contains(&name.as_str()) {
        return Some(String::new());
    }
    let rest = rest.trim();
    let self_closing = rest == "/";
    if !LEGACY_TAGS.contains(&name.as_str()) || !(rest.is_empty() || self_closing) {
        return None;
    }
    match (name.as_str(), closing, self_closing) {
        ("br", false, _) => Some("<br />".to_owned()),
        (_, _, true) | ("br", true, _) => None,
        (_, true, false) => Some(format!("</{name}>")),
        (_, false, false) => Some(format!("<{name}>")),
    }
}

/// Renders Markdown with tables and strikethrough, escaping raw HTML and dropping unsafe targets.
///
/// Only the attribute-free formatting tags of [`legacy_inline_html`] are kept, so line breaks
/// and lists in table cells still render.
pub(crate) fn safe_markdown_html(value: &str, images: Images) -> String {
    let mut links = Vec::new();
    let mut kept_images = Vec::new();
    let events = Parser::new_ext(
        value,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    )
    .filter_map(|event| match event {
        Event::InlineHtml(text) => Some(match legacy_inline_html(&text) {
            Some(html) => Event::InlineHtml(html.into()),
            None => Event::Text(text),
        }),
        Event::Html(text) => Some(Event::Text(text)),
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

    /// Attribute-free legacy formatting is kept, styling wrappers are dropped with their text kept.
    #[test]
    fn keeps_legacy_formatting_only() {
        let html = safe_markdown_html(
            "| a |\n|---|\n| 03.08.:<ul><li>kühl</li></ul><span style=\"color: red; font-size: 13px\">AZ: g</span><B>fett</B> |",
            Images::Remove,
        );
        assert!(html.contains("03.08.:<ul><li>kühl</li></ul>AZ: g<b>fett</b>"));
        assert!(!html.contains("span"));
        assert!(!html.contains("style"));
    }

    /// Tags with attributes or outside the list stay visible text.
    #[test]
    fn escapes_other_inline_html() {
        let html = safe_markdown_html(
            "a <b onclick=\"alert(1)\">x</b> <li class=\"y\">z</li> <a href=\"javascript:alert(1)\">l</a> <br onmouseover=alert(1)> </br>",
            Images::Remove,
        );
        assert!(html.contains("&lt;b onclick="));
        assert!(html.contains("&lt;li class="));
        assert!(html.contains("&lt;a href="));
        assert!(html.contains("&lt;br onmouseover=alert(1)&gt;"));
        assert!(html.contains("&lt;/br&gt;"));
        assert!(!html.contains("<b "));
        assert!(!html.contains("<a "));
    }

    /// The tag mapping normalizes kept tags and rejects anything with attributes.
    #[test]
    fn maps_legacy_tags() {
        assert_eq!(legacy_inline_html("<BR>").as_deref(), Some("<br />"));
        assert_eq!(legacy_inline_html("<br/>").as_deref(), Some("<br />"));
        assert_eq!(legacy_inline_html("</LI>").as_deref(), Some("</li>"));
        assert_eq!(
            legacy_inline_html("<span style=\"x\">").as_deref(),
            Some("")
        );
        assert_eq!(legacy_inline_html("</span>").as_deref(), Some(""));
        assert_eq!(legacy_inline_html("<spanx>"), None);
        assert_eq!(legacy_inline_html("<ul/>"), None);
        assert_eq!(legacy_inline_html("<img src=x>"), None);
        assert_eq!(legacy_inline_html("<script>"), None);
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
