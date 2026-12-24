//! Converts the HTML of the Markdown editor back into Markdown.
//!
//! The format stays the same between saves, so that opening content does not change it.

use web_sys::Node;

use super::dom::markdown_image_source;

/// Line break in a table cell, where Markdown allows no new lines.
const CELL_BREAK: &str = "  <br/>";

/// Two hard line breaks, which start a new paragraph.
const EMPTY_LINE: &str = "  \n  \n";

/// Attributes which matter for the Markdown.
const ATTRIBUTES: &[&str] = &["href", "title", "src", "alt", "class", "start"];

/// Tags which start on a new line and contain other blocks or text.
const CONTAINERS: &[&str] = &[
    "address",
    "article",
    "aside",
    "body",
    "caption",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "header",
    "html",
    "li",
    "main",
    "nav",
    "p",
    "section",
    "summary",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
];

/// Tags whose content is not part of the text.
const IGNORED: &[&str] = &["head", "script", "style", "template", "title"];

/// Part of an HTML document, independent of the browser.
#[derive(Clone, Debug)]
pub(super) enum HtmlNode {
    /// Text without entities.
    Text(String),
    /// An element with its content.
    Element(HtmlElement),
}

/// An HTML element with the parts needed for Markdown.
#[derive(Clone, Debug)]
pub(super) struct HtmlElement {
    /// Name of the tag in lower case.
    pub(super) tag: String,
    /// Names and values of the attributes.
    pub(super) attributes: Vec<(String, String)>,
    /// Content of the element.
    pub(super) children: Vec<HtmlNode>,
}

impl HtmlNode {
    /// Reads the content of a node in the browser.
    pub(super) fn children_of(node: &Node) -> Vec<Self> {
        let nodes = node.child_nodes();
        (0..nodes.length())
            .filter_map(|index| Self::from_dom(&nodes.item(index)?))
            .collect()
    }

    /// Reads a text or an element in the browser. Images get the source from the Markdown.
    fn from_dom(node: &Node) -> Option<Self> {
        use wasm_bindgen::JsCast;

        if node.node_type() == Node::TEXT_NODE {
            return node.text_content().map(Self::Text);
        }
        let element = node.dyn_ref::<web_sys::Element>()?;
        let tag = element.tag_name().to_ascii_lowercase();
        let attributes = ATTRIBUTES
            .iter()
            .filter_map(|name| {
                let value = match *name {
                    "src" if tag == "img" => markdown_image_source(element),
                    name => element.get_attribute(name),
                };
                Some(((*name).to_owned(), value?))
            })
            .collect();
        Some(Self::Element(HtmlElement {
            tag,
            attributes,
            children: Self::children_of(node),
        }))
    }

    /// Returns the element unless this is a text.
    fn element(&self) -> Option<&HtmlElement> {
        match self {
            Self::Element(element) => Some(element),
            Self::Text(_) => None,
        }
    }

    /// Returns whether the node starts on a new line, by itself or because of its content.
    fn is_block(&self) -> bool {
        self.element().is_some_and(|element| {
            let tag = element.tag.as_str();
            CONTAINERS.contains(&tag)
                || matches!(tag, "blockquote" | "hr" | "ol" | "pre" | "table" | "ul")
                || heading_level(tag).is_some()
                || element.children.iter().any(Self::is_block)
        })
    }

    /// Appends the text without formatting, with breaks as new lines.
    fn push_text(&self, text: &mut String) {
        match self {
            Self::Text(part) => text.push_str(part),
            Self::Element(element) if element.tag == "br" => text.push('\n'),
            Self::Element(element) => element.children.iter().for_each(|c| c.push_text(text)),
        }
    }
}

impl HtmlElement {
    /// Returns the value of an attribute unless it is empty.
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, value)| key == name && !value.is_empty())
            .map(|(_, value)| value.as_str())
    }

    /// Returns the text without formatting, with breaks as new lines.
    fn text(&self) -> String {
        let mut text = String::new();
        self.children.iter().for_each(|c| c.push_text(&mut text));
        text
    }
}

/// Converts the content of a document into Markdown.
pub(super) fn markdown_from_nodes(nodes: &[HtmlNode]) -> String {
    blocks(nodes).join("\n\n")
}

/// Converts content into the Markdown of its blocks, such as paragraphs and lists.
fn blocks(nodes: &[HtmlNode]) -> Vec<String> {
    let mut blocks = Vec::new();
    for group in nodes.chunk_by(|a, b| !a.is_block() && !b.is_block()) {
        match group {
            [HtmlNode::Element(element)] if group[0].is_block() => {
                push_block(element, &mut blocks);
            }
            _ => blocks.extend(paragraphs(&inline(group))),
        }
    }
    blocks
}

/// Appends the Markdown of a block element.
fn push_block(element: &HtmlElement, blocks: &mut Vec<String>) {
    let tag = element.tag.as_str();
    if let Some(level) = heading_level(tag) {
        blocks.extend(heading(element, level));
        return;
    }
    match tag {
        "hr" => blocks.push("---".to_owned()),
        "ul" | "ol" => blocks.extend(list(element)),
        "table" => blocks.extend(table(element)),
        "pre" => blocks.push(code_block(element)),
        "blockquote" => {
            let content = markdown_from_nodes(&element.children);
            if !content.is_empty() {
                blocks.push(prefix_lines(&content, "> ", "> "));
            }
        }
        _ => blocks.extend(self::blocks(&element.children)),
    }
}

/// Returns the level of a heading tag.
fn heading_level(tag: &str) -> Option<usize> {
    let level = tag.strip_prefix('h')?.parse().ok()?;
    (1..=6).contains(&level).then_some(level)
}

/// Converts a heading, which has to stay on one line.
fn heading(element: &HtmlElement, level: usize) -> Option<String> {
    let content = single_line(&element.children, " ");
    if content.is_empty() {
        return None;
    }
    Some(match level {
        1 => format!("{}\n==========", escape_line_start(&content, true)),
        2 => format!("{}\n----------", escape_line_start(&content, true)),
        _ => {
            let marker = "#".repeat(level);
            format!("{marker} {content} {marker}")
        }
    })
}

/// Splits finished text at empty lines and escapes what Markdown would read as other blocks.
fn paragraphs(text: &str) -> Vec<String> {
    let mut paragraphs = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    for line in text.split('\n').chain([""]) {
        if !line.trim_matches(' ').is_empty() {
            lines.push(escape_line_start(
                line.trim_start_matches(' '),
                lines.is_empty(),
            ));
        } else if !lines.is_empty() {
            paragraphs.push(lines.join("\n").trim_end_matches(' ').to_owned());
            lines.clear();
        }
    }
    paragraphs
}

/// Escapes the start of a line, so that it is not read as heading, list or line.
///
/// Within a paragraph, only the number one starts a list.
fn escape_line_start(line: &str, is_first: bool) -> String {
    if line.starts_with(['#', '-', '+', '=']) {
        return format!("\\{line}");
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let (number, rest) = line.split_at(digits);
    let is_item =
        rest.starts_with(['.', ')']) && matches!(rest.as_bytes().get(1), None | Some(b' '));
    if is_item && (1..=9).contains(&digits) && (is_first || number == "1") {
        return format!("{number}\\{rest}");
    }
    line.to_owned()
}

/// Puts `first` before the first line and `next` before the others.
fn prefix_lines(text: &str, first: &str, next: &str) -> String {
    let mut output = String::new();
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            output.push('\n');
        }
        let prefix = if index == 0 { first } else { next };
        output.push_str(if line.is_empty() {
            prefix.trim_end()
        } else {
            prefix
        });
        output.push_str(line);
    }
    output
}

/// Converts a list with its nested lists.
fn list(element: &HtmlElement) -> Option<String> {
    let mut number: u32 = match element.tag.as_str() {
        "ol" => element
            .attribute("start")
            .and_then(|start| start.parse().ok())
            .unwrap_or(1),
        _ => 0,
    };
    let mut items: Vec<Vec<&HtmlNode>> = Vec::new();
    for child in &element.children {
        match child {
            HtmlNode::Text(text) if text.trim().is_empty() => {}
            HtmlNode::Element(item) if item.tag == "li" => {
                items.push(item.children.iter().collect());
            }
            // browsers also put nested lists next to the item instead of into it
            _ => match items.last_mut() {
                Some(item) => item.push(child),
                None => items.push(vec![child]),
            },
        }
    }
    if items.is_empty() {
        return None;
    }

    let is_loose = items
        .iter()
        .flatten()
        .any(|node| node.element().is_some_and(|element| element.tag == "p"));
    let mut lines = Vec::new();
    for item in items {
        let marker = if element.tag == "ol" {
            format!("{number}. ")
        } else {
            "* ".to_owned()
        };
        number = number.saturating_add(1);

        let nodes = item.into_iter().cloned().collect::<Vec<_>>();
        let mut content = String::new();
        for group in nodes.chunk_by(|a, b| is_list(a) == is_list(b)) {
            let markdown = markdown_from_nodes(group);
            if !content.is_empty() && !markdown.is_empty() {
                content.push_str(if is_loose { "\n\n" } else { "\n" });
            }
            content.push_str(&markdown);
        }
        lines.push(prefix_lines(&content, &marker, &" ".repeat(marker.len())));
    }
    Some(lines.join(if is_loose { "\n\n" } else { "\n" }))
}

/// Returns whether the node is a list.
fn is_list(node: &HtmlNode) -> bool {
    node.element()
        .is_some_and(|element| matches!(element.tag.as_str(), "ul" | "ol"))
}

/// Converts a table. The first row is the header, because Markdown needs one.
fn table(element: &HtmlElement) -> Option<String> {
    let mut rows = Vec::new();
    collect_rows(element, &mut rows);
    let columns = rows.iter().map(Vec::len).max().filter(|count| *count > 0)?;
    for row in &mut rows {
        row.resize(columns, String::new());
    }
    let widths = (0..columns)
        .map(|column| {
            let widths = rows.iter().map(|row| row[column].chars().count());
            widths.max().unwrap_or(0).max(3)
        })
        .collect::<Vec<_>>();

    let mut lines = Vec::with_capacity(rows.len() + 1);
    for row in rows {
        let cells = row.iter().zip(&widths);
        lines.push(table_line(
            cells.map(|(cell, width)| format!("{cell:^width$}")),
        ));
        if lines.len() == 1 {
            lines.push(table_line(widths.iter().map(|width| "-".repeat(*width))));
        }
    }
    Some(lines.join("\n"))
}

/// Joins the cells of a table row.
fn table_line(cells: impl Iterator<Item = String>) -> String {
    format!("|{}|", cells.collect::<Vec<_>>().join("|"))
}

/// Collects the cells of a table without those of nested tables.
fn collect_rows(element: &HtmlElement, rows: &mut Vec<Vec<String>>) {
    for child in element.children.iter().filter_map(HtmlNode::element) {
        match child.tag.as_str() {
            "thead" | "tbody" | "tfoot" => collect_rows(child, rows),
            "tr" => rows.push(
                child
                    .children
                    .iter()
                    .filter_map(HtmlNode::element)
                    .filter(|cell| matches!(cell.tag.as_str(), "td" | "th"))
                    .map(cell_text)
                    .collect(),
            ),
            _ => {}
        }
    }
}

/// Converts the content of a table cell.
fn cell_text(cell: &HtmlElement) -> String {
    let mut text = single_line(&cell.children, CELL_BREAK).replace('|', "\\|");
    if text.ends_with('\\') {
        // would escape the end of the cell
        text.push(' ');
    }
    text
}

/// Converts content for places without new lines, such as table cells.
fn single_line(nodes: &[HtmlNode], line_break: &str) -> String {
    let mut lines = Vec::new();
    push_single_lines(nodes, "", &mut lines);
    lines.join(line_break)
}

/// Appends the lines of `nodes`. The first one starts with `marker`, which is the one of a list.
fn push_single_lines(nodes: &[HtmlNode], marker: &str, lines: &mut Vec<String>) {
    let mut marker = marker;
    for group in nodes.chunk_by(|a, b| !a.is_block() && !b.is_block()) {
        let element = group[0].element().filter(|_| group[0].is_block());
        let Some(element) = element else {
            // hard breaks end with two spaces, all other new lines are only spaces
            let text = inline(group).replace("  \n", "\r").replace('\n', " ");
            for line in text.split('\r') {
                let line = line.trim_matches(' ');
                if line.is_empty() {
                    continue;
                }
                let is_escaped = marker.is_empty() && line.starts_with(['#', '-', '+', '=']);
                let escape = if is_escaped { "\\" } else { "" };
                lines.push(format!("{marker}{escape}{line}"));
                marker = "";
            }
            continue;
        };
        match element.tag.as_str() {
            "hr" => {}
            "pre" => lines.extend(
                element
                    .text()
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .map(code),
            ),
            "ul" | "ol" => {
                for item in &element.children {
                    push_single_lines(std::slice::from_ref(item), "* ", lines);
                }
            }
            _ => {
                push_single_lines(&element.children, marker, lines);
                marker = "";
            }
        }
    }
}

/// Converts a code block, whose text stays as it is.
fn code_block(element: &HtmlElement) -> String {
    let language = element
        .children
        .iter()
        .filter_map(|child| child.element()?.attribute("class"))
        .flat_map(str::split_whitespace)
        .find_map(|class| class.strip_prefix("language-"))
        .unwrap_or_default();
    let text = element.text();
    let text = text.trim_end_matches('\n');
    let fence = "`".repeat(longest_backticks(text).max(2) + 1);
    format!("{fence}{language}\n{text}\n{fence}")
}

/// Converts the text of inline code.
fn code(text: &str) -> String {
    if text.trim().is_empty() {
        return text.to_owned();
    }
    let text = text.replace('\n', " ");
    let fence = "`".repeat(longest_backticks(&text) + 1);
    let space = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{space}{text}{space}{fence}")
}

/// Returns the length of the longest sequence of backticks.
fn longest_backticks(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}

/// Converts text with formatting. New lines are kept, hard ones follow two spaces.
fn inline(nodes: &[HtmlNode]) -> String {
    inline_in(nodes, false)
}

/// Converts text with formatting. All brackets in the text of a link are escaped.
fn inline_in(nodes: &[HtmlNode], in_link: bool) -> String {
    let mut output = String::new();
    for node in nodes {
        let element = match node {
            HtmlNode::Text(text) => {
                push_escaped(text, in_link, &mut output);
                continue;
            }
            HtmlNode::Element(element) => element,
        };
        let content = || inline_in(&element.children, in_link);
        match element.tag.as_str() {
            "br" => {
                output.truncate(output.trim_end_matches(' ').len());
                output.push_str("  \n");
            }
            "b" | "strong" => push_wrapped(&content(), "**", "**", &mut output),
            "i" | "em" => push_wrapped(&content(), "*", "*", &mut output),
            "del" | "s" | "strike" => push_wrapped(&content(), "~~", "~~", &mut output),
            "sub" => push_wrapped(&content(), "<sub>", "</sub>", &mut output),
            "sup" => push_wrapped(&content(), "<sup>", "</sup>", &mut output),
            "code" => output.push_str(&code(&element.text())),
            "a" => match element.attribute("href") {
                Some(href) => {
                    if output.ends_with('!') {
                        // would turn the link into an image
                        output.insert(output.len() - 1, '\\');
                    }
                    let end = format!("]({})", target(href, element.attribute("title")));
                    push_wrapped(&inline_in(&element.children, true), "[", &end, &mut output);
                }
                None => output.push_str(&content()),
            },
            "img" => {
                if let Some(source) = element.attribute("src") {
                    let mut alt = String::new();
                    push_escaped(element.attribute("alt").unwrap_or_default(), true, &mut alt);
                    let target = target(source, element.attribute("title"));
                    output.push_str(&format!("![{alt}]({target})"));
                }
            }
            tag if IGNORED.contains(&tag) => {}
            _ => output.push_str(&content()),
        }
    }
    output
}

/// Appends formatted text. Spaces around it stay outside and empty lines split it, because
/// Markdown needs that.
fn push_wrapped(content: &str, start: &str, end: &str, output: &mut String) {
    let text = content.trim();
    if text.is_empty() {
        output.push_str(content);
        return;
    }
    let length = content.len() - content.trim_start().len();
    let (before, after) = (&content[..length], &content[length + text.len()..]);
    if before != " " || !output.ends_with([' ', '\n']) {
        output.push_str(before);
    }
    match text.split_once(EMPTY_LINE) {
        Some((first, rest)) => {
            push_wrapped(first, start, end, output);
            output.push_str(EMPTY_LINE);
            push_wrapped(rest, start, end, output);
        }
        None => {
            output.push_str(start);
            output.push_str(text);
            output.push_str(end);
        }
    }
    output.push_str(after);
}

/// Formats the target of a link or an image.
fn target(url: &str, title: Option<&str>) -> String {
    let url = url.replace(['\n', '\r'], "");
    let url = if url.contains([' ', '(', ')', '<', '>']) {
        format!("<{}>", url.replace('<', "%3C").replace('>', "%3E"))
    } else {
        url
    };
    match title {
        Some(title) => {
            let title = title.replace('\\', "\\\\").replace('"', "\\\"");
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{url} \"{title}\"")
        }
        None => url,
    }
}

/// Appends text with single spaces and new lines, and escapes Markdown syntax.
fn push_escaped(text: &str, in_link: bool, output: &mut String) {
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_whitespace() {
            let next = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
            let space = &rest[..rest.len() - next.len()];
            if !output.ends_with([' ', '\n']) {
                output.push(if space.contains('\n') { '\n' } else { ' ' });
            }
            rest = next;
            continue;
        }
        let is_syntax = match c {
            '\\' | '*' | '_' | '~' | '<' | '>' | '`' => true,
            '[' | ']' if in_link => true,
            // would turn the text before it into a link or a link definition
            ']' => rest[1..].starts_with(['(', ':']),
            '&' => is_entity(rest),
            _ => false,
        };
        if is_syntax {
            output.push('\\');
        }
        output.push(c);
        rest = &rest[c.len_utf8()..];
    }
}

/// Returns whether `rest` starts with an entity such as `&amp;`, which has to stay text.
fn is_entity(rest: &str) -> bool {
    rest[1..].split_once(';').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '#')
    })
}

#[cfg(test)]
pub(super) mod tests {
    use html5ever::driver::ParseOpts;
    use html5ever::tendril::TendrilSink;
    use html5ever::{local_name, parse_fragment, QualName};
    use markup5ever_rcdom::{Handle, NodeData, RcDom};

    use super::super::safe::{safe_markdown_html, Images};
    use super::*;

    /// Converts HTML into Markdown like the editor does with its content.
    pub(crate) fn markdown_from_html(html: &str) -> String {
        let name = QualName::new(None, html5ever::ns!(html), local_name!("div"));
        let dom = parse_fragment(RcDom::default(), ParseOpts::default(), name, vec![], false)
            .one(html.to_owned());
        // the parser puts the content into an `html` element
        markdown_from_nodes(&children(&dom.document))
    }

    /// Reads the content of a parsed node.
    fn children(node: &Handle) -> Vec<HtmlNode> {
        let content = node.children.borrow();
        let nodes = content.iter().filter_map(|child| match &child.data {
            NodeData::Text { contents } => Some(HtmlNode::Text(contents.borrow().to_string())),
            NodeData::Element { name, attrs, .. } => Some(HtmlNode::Element(HtmlElement {
                tag: name.local.to_string(),
                attributes: attrs
                    .borrow()
                    .iter()
                    .map(|attr| (attr.name.local.to_string(), attr.value.to_string()))
                    .collect(),
                children: children(child),
            })),
            _ => None,
        });
        nodes.collect()
    }

    /// Renders Markdown for the editor and converts it back.
    fn edit(markdown: &str) -> String {
        markdown_from_html(&safe_markdown_html(markdown, Images::SafeSources))
    }

    /// Content saved by the editor stays the same when it is opened and saved again.
    #[test]
    fn keeps_saved_content() {
        for markdown in [
            "Title\n==========\n\nPart\n----------\n\n### Small ###",
            "**b** *i* ~~d~~ ***x*** H<sub>2</sub>O m<sup>2</sup>",
            "a  \nb\nc\n\nd",
            "* a\n  * n\n  * m\n* c",
            "* a\n\n* b\n\n  c",
            "1. a\n   1. b\n2. c",
            "*\n* x",
            "|      a      |  b  |\n|-------------|-----|\n|one  <br/>two|größe|\n|             |**z**|",
            "|\\- a|1. c|\n|----|----|\n|only|    |",
            "[l\\_i](https://e.com/a_b?a=1&b=2) ![up](/api/file/1) [y](</a%20b(c)>)",
            "`a*b_c`\n\n```rust\nfn x() {\n  1\n}\n```\n\ny",
            "> q\n>\n> r",
            "a\n\n---\n\nb",
            "1 \\* 2 \\_x\\_ # y [z] \\<k\\> \\\\ \\~ snake\\_case R&D $5 a^b (x)",
            "\\- a  \n\\# d  \n\\+e\n\n\\-5\n\n\\===",
        ] {
            assert_eq!(edit(markdown), markdown);
        }
    }

    /// Text which looks like Markdown stays text.
    #[test]
    fn escapes_text() {
        for (html, markdown) in [
            ("<p>24. Dezember</p>", "24\\. Dezember"),
            (
                "<p>am<br>24. Dezember<br>1. x</p>",
                "am  \n24. Dezember  \n1\\. x",
            ),
            ("<p>&amp;amp; [a](b) `c`</p>", "\\&amp; [a\\](b) \\`c\\`"),
            ("<h1>- a</h1>", "\\- a\n=========="),
            ("<p><a href=\"/b\">[c] d]</a></p>", "[\\[c\\] d\\]](/b)"),
            ("<p>a!<a href=\"/b\">c</a></p>", "a\\![c](/b)"),
            ("<p><code>a`b</code></p>", "``a`b``"),
        ] {
            assert_eq!(markdown_from_html(html), markdown);
            assert_eq!(edit(markdown), markdown);
        }
    }

    /// Bars in table cells do not add columns.
    #[test]
    fn escapes_bars_in_tables() {
        let markdown = markdown_from_html(
            "<table><tr><td>x | y</td><td><code>a|b</code></td></tr></table><p>x | y</p>",
        );
        assert_eq!(markdown, "|x \\| y|`a\\|b`|\n|------|------|\n\nx | y");
        assert_eq!(edit(&markdown), markdown);
    }

    /// Elements as browsers create them while typing.
    #[test]
    fn converts_browser_html() {
        for (html, markdown) in [
            ("a<div>b</div><div><br></div><div>c</div>", "a\n\nb\n\nc"),
            (
                "<ul><li>a</li><ul><li>n</li></ul><li>b</li></ul>",
                "* a\n  * n\n* b",
            ),
            ("<ol start=\"3\"><li>a</li><li>b</li></ol>", "3. a\n4. b"),
            ("<p>a <b> b </b> c</p>", "a **b** c"),
            ("<p><b>a<br><br>b</b></p>", "**a**\n\n**b**"),
            ("<b style=\"x\"><p>x</p><p>y</p></b>", "x\n\ny"),
            (
                "<p><font color=\"red\">f</font><span>s</span><u>u</u></p>",
                "fsu",
            ),
            (
                "<table><tr><td><div>q</div><div>r</div></td></tr></table>",
                "|q  <br/>r|\n|---------|",
            ),
            (
                "<table><tr><td><ul><li>k</li><li>l</li></ul></td></tr></table>",
                "|* k  <br/>* l|\n|-------------|",
            ),
            ("<style>p {}</style><!-- c --><p></p>", ""),
        ] {
            assert_eq!(markdown_from_html(html), markdown);
        }
    }
}
