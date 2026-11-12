//! A page's content (its top-level blocks) as the light Markdown the task
//! details read: headings as "# ", list items as "- " and "1. ", to-dos as
//! "[x] " and "[ ] ", quotes as "> ", web links as `[text](https://…)`.
//! What cannot be shown as text is left out, and the text then ends with
//! "More in Notion.", as it does when the page has more blocks than were read.

use serde_json::Value;

pub const MORE: &str = "More in Notion.";
/// Longer than this is cut, and ends with `MORE`.
const MAX_CHARS: usize = 20_000;

/// The text of `blocks`; `has_more` when Notion has more of them. `None`
/// when the page has no content at all.
pub fn text_of(blocks: &[Value], has_more: bool) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut skipped = has_more;
    let mut number = 0;
    for block in blocks {
        let kind = block.get("type").and_then(Value::as_str).unwrap_or_default();
        let content = block.get(kind).unwrap_or(&Value::Null);
        let text = || rich_text(content.get("rich_text"));
        let line = match kind {
            "paragraph" | "callout" | "toggle" => text(),
            "heading_1" | "heading_2" | "heading_3" => format!("# {}", text()),
            "bulleted_list_item" => format!("- {}", text()),
            "numbered_list_item" => format!("{}. {}", number + 1, text()),
            "to_do" => {
                let checked = content.get("checked").and_then(Value::as_bool).unwrap_or(false);
                format!("[{}] {}", if checked { "x" } else { " " }, text())
            }
            "quote" => format!("> {}", text()),
            // Code as it is written: no links made of it.
            "code" => plain(content.get("rich_text")),
            // A line across the page holds nothing to read.
            "divider" => continue,
            _ => {
                skipped = true;
                continue;
            }
        };
        number = if kind == "numbered_list_item" { number + 1 } else { 0 };
        // What is inside a block (a toggle's content, a nested list) is not read.
        skipped |= block.get("has_children").and_then(Value::as_bool).unwrap_or(false);
        lines.push(line.trim_end().to_string());
    }

    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let start = lines.iter().position(|line| !line.is_empty()).unwrap_or(lines.len());
    let mut text = lines[start..].join("\n");
    if text.chars().count() > MAX_CHARS {
        text = text.chars().take(MAX_CHARS).collect::<String>().trim_end().to_string() + "…";
        skipped = true;
    }
    if skipped {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(MORE);
    }
    (!text.is_empty()).then_some(text)
}

/// Rich text as it reads, with web links as `[text](address)`.
fn rich_text(items: Option<&Value>) -> String {
    let Some(items) = items.and_then(Value::as_array) else {
        return String::new();
    };
    let mut out = String::new();
    for item in items {
        let text = plain_of(item);
        let href = item.get("href").and_then(Value::as_str).map(str::trim).filter(|href| is_web(href));
        match href {
            Some(href) if !text.trim().is_empty() => {
                // The label may hold neither brackets nor line breaks, which would end the link early.
                let label: String = text.chars().map(|character| match character {
                    '[' => '(',
                    ']' => ')',
                    '\n' | '\r' => ' ',
                    other => other,
                }).collect();
                out.push_str(&format!("[{label}]({href})"));
            }
            _ => out.push_str(&text),
        }
    }
    out
}

/// Only an address the page would open, and one that a Markdown link can hold.
fn is_web(href: &str) -> bool {
    let lower = href.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")) && !href.chars().any(|character| character.is_whitespace() || "()<>".contains(character))
}

fn plain(items: Option<&Value>) -> String {
    items.and_then(Value::as_array).map(|items| items.iter().map(plain_of).collect()).unwrap_or_default()
}

/// One rich text item's text: `plain_text`, or what it was written with.
pub fn plain_of(item: &Value) -> String {
    item.get("plain_text")
        .and_then(Value::as_str)
        .or_else(|| item.pointer("/text/content").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn text(content: &str) -> Value {
        json!({ "type": "text", "text": { "content": content, "link": null }, "plain_text": content, "href": null })
    }

    fn link(content: &str, href: &str) -> Value {
        json!({ "type": "text", "text": { "content": content, "link": { "url": href } }, "plain_text": content, "href": href })
    }

    fn block(kind: &str, rich: Vec<Value>) -> Value {
        json!({ "object": "block", "type": kind, "has_children": false, kind: { "rich_text": rich, "color": "default" } })
    }

    #[test]
    fn a_pages_blocks_read_as_light_markdown() {
        let mut checked = block("to_do", vec![text("Scan the contract")]);
        checked["to_do"]["checked"] = json!(true);
        let blocks = vec![
            block("heading_2", vec![text("Before replying")]),
            block("paragraph", vec![text("Check the "), text("press kit"), text(" and the "), link("brief", "https://example.com/brief"), text(".")]),
            block("bulleted_list_item", vec![text("Photos")]),
            block("bulleted_list_item", vec![text("Slides: "), link("https://example.com/slides", "https://example.com/slides")]),
            block("numbered_list_item", vec![text("Send the draft")]),
            block("numbered_list_item", vec![text("Wait")]),
            block("to_do", vec![text("Sign the contract")]),
            checked,
            block("quote", vec![text("Measure twice, cut once.")]),
            block("callout", vec![text("By Friday.")]),
            block("code", vec![link("npm run build", "https://example.com/not-a-link")]),
            json!({ "object": "block", "type": "divider", "divider": {}, "has_children": false }),
            block("paragraph", vec![]),
            block("heading_1", vec![text("Unicode: Bucureşti, 日本語")]),
        ];
        assert_eq!(
            text_of(&blocks, false).unwrap(),
            "# Before replying\n\
             Check the press kit and the [brief](https://example.com/brief).\n\
             - Photos\n\
             - Slides: [https://example.com/slides](https://example.com/slides)\n\
             1. Send the draft\n\
             2. Wait\n\
             [ ] Sign the contract\n\
             [x] Scan the contract\n\
             > Measure twice, cut once.\n\
             By Friday.\n\
             npm run build\n\
             \n\
             # Unicode: Bucureşti, 日本語"
        );
    }

    #[test]
    fn what_cannot_be_shown_sends_the_reader_to_notion() {
        let image = json!({ "object": "block", "type": "image", "image": { "type": "external", "external": { "url": "https://example.com/a.png" } }, "has_children": false });
        assert_eq!(text_of(&[block("paragraph", vec![text("Hello")]), image.clone()], false).unwrap(), "Hello\n\nMore in Notion.");
        assert_eq!(text_of(&[image], false).unwrap(), "More in Notion.");
        let mut toggle = block("toggle", vec![text("Details")]);
        toggle["has_children"] = json!(true);
        assert_eq!(text_of(&[toggle], false).unwrap(), "Details\n\nMore in Notion.");
        assert_eq!(text_of(&[block("paragraph", vec![text("First 100")])], true).unwrap(), "First 100\n\nMore in Notion.");
        // No content at all.
        assert_eq!(text_of(&[], false), None);
        assert_eq!(text_of(&[block("paragraph", vec![])], false), None);
    }

    #[test]
    fn links_that_could_not_be_opened_or_written_stay_text() {
        let blocks = vec![block(
            "paragraph",
            vec![link("internal", "/1429989fe8ac4effbc8f57f56486db54"), text(" "), link("odd [one]", "https://example.com/a"), text(" "), link("x", "https://example.com/a b"), link("mail", "mailto:a@example.com")],
        )];
        assert_eq!(text_of(&blocks, false).unwrap(), "internal [odd (one)](https://example.com/a) xmail");
    }

    #[test]
    fn a_very_long_page_is_cut() {
        let long = "a".repeat(30_000);
        let text = text_of(&[block("paragraph", vec![text(&long)])], false).unwrap();
        assert!(text.ends_with("…\n\nMore in Notion."));
        assert_eq!(text.chars().count(), MAX_CHARS + "…\n\nMore in Notion.".chars().count());
    }
}
