//! Compact display of raw Markdown in message text, and its conversion for sending.
mod rich;
mod send;

use super::pal;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use ratatui::prelude::*;
pub use rich::Format;
pub use send::outgoing;

/// Display lines of `text`. Text without Markdown, with intraword emphasis or empty
/// blocks, or whose letters and digits the rendering would drop, is shown line by line as is.
pub fn lines(text: &str) -> Vec<Line<'static>> {
    render(text).unwrap_or_else(|| text.split('\n').map(|l| Line::from(safe(l))).collect())
}

/// Text with control characters and bidi overrides removed, tabs as spaces.
fn safe(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            '\t' => Some(' '),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => None,
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

fn render(text: &str) -> Option<Vec<Line<'static>>> {
    let mut r = Renderer::default();
    for (event, range) in Parser::new_ext(text, Options::ENABLE_STRIKETHROUGH).into_offset_iter() {
        // Top-level blocks keep at most one blank line between them, as in the source.
        if r.depth == 0
            && matches!(event, Event::Start(_) | Event::Rule)
            && after_blank(&text[..range.start])
        {
            r.blank()
        }
        // `2*3 или 3*4` and `a*b + c*d` are arithmetic, not emphasis.
        if let Event::Start(Tag::Emphasis | Tag::Strong | Tag::Strikethrough) = event {
            let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            if word(text[..range.start].chars().next_back())
                || word(text[range.end..].chars().next())
            {
                return None;
            }
        }
        r.event(event, &text[range]);
    }
    r.flush();
    if r.empty || !r.formatted || !kept(text, &r.seen) {
        return None;
    }
    while r.lines.last().is_some_and(|l| l.width() == 0) {
        r.lines.pop();
    }
    Some(r.lines)
}

/// Whether `before` ends with a blank line, ignoring the indentation of the next one.
fn after_blank(before: &str) -> bool {
    before
        .trim_end_matches([' ', '\t'])
        .strip_suffix('\n')
        .and_then(|b| b.rsplit('\n').next())
        .is_some_and(|line| line.trim().is_empty())
}

/// Whether the letters and digits of `source` all appear, in order, in `shown`.
fn kept(source: &str, shown: &str) -> bool {
    let mut shown = shown.chars().filter(|c| c.is_alphanumeric());
    source
        .chars()
        .filter(|c| c.is_alphanumeric())
        .all(|c| shown.any(|s| s == c))
}

#[derive(Default)]
struct Renderer {
    lines: Vec<Line<'static>>,
    line: Vec<Span<'static>>,
    /// The current line has its prefix and counts even when empty.
    started: bool,
    styles: Vec<Style>,
    /// Open blocks, zero at the top level.
    depth: usize,
    quotes: usize,
    /// Open lists, `true` for numbered ones.
    lists: Vec<bool>,
    marker: Option<String>,
    code: bool,
    /// Destination and collected text of each open link or image.
    links: Vec<(String, String)>,
    formatted: bool,
    /// Text pieces shown so far, and their count at the start of each open block.
    shown: usize,
    blocks: Vec<usize>,
    /// A heading, quote, code block or list item shows nothing, as for a lone `#` or `-`.
    empty: bool,
    /// Everything shown plus hidden source text, for the content check.
    seen: String,
}

impl Renderer {
    fn style(&self) -> Style {
        self.styles
            .iter()
            .fold(Style::new(), |all, s| all.patch(*s))
    }
    fn begin(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        for _ in 0..self.quotes {
            self.line.push("▎ ".fg(pal().dim))
        }
        if !self.lists.is_empty() {
            self.line.push(Span::raw("  ".repeat(self.lists.len() - 1)));
            let marker = self.marker.take().unwrap_or_else(|| "  ".into());
            self.seen.push_str(&marker);
            self.line.push(marker.fg(pal().blue))
        }
        if self.code {
            self.line.push("  ".into())
        }
    }
    fn flush(&mut self) {
        if self.started {
            self.lines.push(Line::from(std::mem::take(&mut self.line)));
            self.started = false;
        }
    }
    fn blank(&mut self) {
        self.flush();
        if self.lines.last().is_some_and(|l| l.width() > 0) {
            self.lines.push(Line::default())
        }
    }
    fn text(&mut self, text: &str, style: Style) {
        for (k, part) in text.split('\n').enumerate() {
            if k > 0 {
                self.begin();
                self.flush();
            }
            if part.is_empty() {
                continue;
            }
            self.begin();
            let part = safe(part);
            if part.is_empty() {
                continue;
            }
            self.shown += 1;
            self.seen.push_str(&part);
            self.seen.push(' ');
            if let Some((_, label)) = self.links.last_mut() {
                label.push_str(&part)
            }
            self.line.push(Span::styled(part, style));
        }
    }
    fn open(&mut self, style: Style) {
        self.formatted = true;
        self.styles.push(style)
    }
    /// Handles `event` parsed from `source`.
    fn event(&mut self, event: Event, source: &str) {
        match event {
            Event::Start(tag) => {
                self.depth += 1;
                self.start(tag, source)
            }
            Event::End(tag) => {
                self.depth = self.depth.saturating_sub(1);
                self.end(tag)
            }
            Event::Text(t) if self.code => {
                // The last line break of a code block ends it, not an empty line.
                let t = t.strip_suffix('\n').unwrap_or(&t);
                self.text(t, Style::new().fg(pal().amber));
                self.begin();
                self.flush()
            }
            Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => self.text(&t, self.style()),
            Event::Code(t) => {
                self.formatted = true;
                self.text(&t, self.style().fg(pal().amber).bg(pal().active))
            }
            Event::SoftBreak | Event::HardBreak => {
                self.begin();
                self.flush()
            }
            Event::Rule => {
                self.flush();
                self.begin();
                self.line.push("────────".fg(pal().dim));
                self.flush()
            }
            _ => {}
        }
    }
    fn start(&mut self, tag: Tag, source: &str) {
        if matches!(
            tag,
            Tag::Heading { .. } | Tag::BlockQuote(_) | Tag::CodeBlock(_) | Tag::Item
        ) {
            self.blocks.push(self.shown)
        }
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.flush(),
            Tag::Heading { .. } => {
                self.flush();
                self.open(Style::new().fg(pal().blue).bold())
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.formatted = true;
                self.quotes += 1
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                self.formatted = true;
                if let pulldown_cmark::CodeBlockKind::Fenced(info) = kind {
                    self.seen.push_str(&info)
                }
                self.code = true
            }
            Tag::List(start) => {
                self.flush();
                self.formatted = true;
                self.lists.push(start.is_some())
            }
            Tag::Item => {
                self.flush();
                // Signs like `+ за` / `- против` and numbers with `.` or `)` stay as written.
                let source = source.trim_start();
                let digits = source.len()
                    - source
                        .trim_start_matches(|c: char| c.is_ascii_digit())
                        .len();
                self.marker = Some(format!("{} ", source.get(..digits + 1).unwrap_or("-")))
            }
            Tag::Emphasis => self.open(Style::new().italic()),
            Tag::Strong => self.open(Style::new().bold()),
            Tag::Strikethrough => self.open(Style::new().crossed_out()),
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.open(Style::new().fg(pal().blue).underlined());
                self.links.push((dest_url.into_string(), String::new()))
            }
            _ => {}
        }
    }
    fn end(&mut self, tag: TagEnd) {
        if matches!(
            tag,
            TagEnd::Heading(_) | TagEnd::BlockQuote(_) | TagEnd::CodeBlock | TagEnd::Item
        ) && self.blocks.pop() == Some(self.shown)
        {
            self.empty = true
        }
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.flush(),
            TagEnd::Heading(_) => {
                self.styles.pop();
                self.flush()
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quotes = self.quotes.saturating_sub(1)
            }
            TagEnd::CodeBlock => {
                self.flush();
                self.code = false
            }
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
            }
            TagEnd::Item => self.flush(),
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.styles.pop();
            }
            TagEnd::Link | TagEnd::Image => {
                self.styles.pop();
                if let Some((url, label)) = self.links.pop() {
                    let url = safe(&url);
                    if !url.is_empty() && url != label && format!("mailto:{label}") != url {
                        self.begin();
                        self.seen.push_str(&url);
                        self.line.push(format!(" ({url})").fg(pal().dim))
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn plain_text_is_kept_as_is() {
        for text in [
            "Привет!\n\n\nКак дела?  \n   отступ",
            "5 * 3 = 15, a_b_c и 2 > 1",
            "**a** [x]\n\n[x]: http://e.com",
            "См. [1] и &amp; &copy;",
            "[ссылка]: http://example.com",
        ] {
            let shown = plain(&lines(text));
            let expected: Vec<_> = text.split('\n').collect();
            assert_eq!(shown, expected, "{text:?}");
        }
    }

    #[test]
    fn markdown_is_compact() {
        let text = "# Заголовок\n\n**жирный** *курсив* ~~зачёркнутый~~ `код`\n\n\n\
                    > цитата\n> вторая\n\n- один\n- два\n  3) вложенный\n\n\
                    ```rust\nfn main() {\n\n}\n```\n[сайт](https://example.com) и <https://a.b>";
        let shown = lines(text);
        assert_eq!(
            plain(&shown),
            [
                "Заголовок",
                "",
                "жирный курсив зачёркнутый код",
                "",
                "▎ цитата",
                "▎ вторая",
                "",
                "- один",
                "- два",
                "  3) вложенный",
                "",
                "  fn main() {",
                "  ",
                "  }",
                "сайт (https://example.com) и https://a.b",
            ]
        );
        let styles: Vec<_> = shown[2].spans.iter().map(|s| s.style).collect();
        assert!(styles[0].add_modifier.contains(Modifier::BOLD));
        assert!(styles[2].add_modifier.contains(Modifier::ITALIC));
        assert!(styles[4].add_modifier.contains(Modifier::CROSSED_OUT));
        assert_eq!(styles[6].bg, Some(pal().active));
        assert!(
            shown[0].spans[0]
                .style
                .add_modifier
                .contains(Modifier::BOLD)
        );
    }

    #[test]
    fn intraword_markers_and_empty_blocks_stay_raw() {
        for text in [
            "2*3 или 3*4",
            "a*b + c*d",
            "x**y** и z~~w~~",
            "**a**b",
            "+",
            "-",
            ">",
            "#",
            "```",
            "- a\n-\n- b",
            "> **a**\n>\n\n#",
            "# **a**\n\n```\n```",
        ] {
            let expected: Vec<_> = text.split('\n').collect();
            assert_eq!(plain(&lines(text)), expected, "{text:?}");
        }
    }

    #[test]
    fn list_signs_stay_as_written() {
        assert_eq!(
            plain(&lines("**Голосование**\n\n+ за\n- против\n* воздержался")),
            ["Голосование", "", "+ за", "- против", "* воздержался"]
        );
    }

    #[test]
    fn untrusted_controls_are_dropped() {
        let shown = plain(&lines(
            "**a\u{1b}[31mb**\t[x](http://e\u{202e}vil.com)\n```\n\u{1b}]0;t\u{7}\n```",
        ));
        assert_eq!(shown, ["a[31mb x (http://evil.com)", "  ]0;t"]);
        assert_eq!(plain(&lines("a\u{1b}b\u{202e}c")), ["abc"]);
        assert_eq!(plain(&lines("# \u{1b}")), ["# "]);
    }
}
