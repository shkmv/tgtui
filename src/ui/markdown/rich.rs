//! Formatting that arrives from Telegram as data: message entities and rich messages.
use super::{Renderer, lines};
use crate::{i18n::t, ui::pal};
use grammers_client::tl::{
    enums::{
        Chat, MessageEntity as E, PageBlock as B, PageButton, PageCaption, PageListItem,
        PageListOrderedItem, PageRelatedArticle, PageTableCell, PageTableRow, RichMessage,
        RichText as T,
    },
    types,
};
use pulldown_cmark::{Event, TagEnd};
use ratatui::prelude::*;

/// How Telegram formats a message. `Plain` text may still hold raw Markdown.
#[derive(Clone, Default)]
pub enum Format {
    #[default]
    Plain,
    Entities(Vec<E>),
    Rich(Box<types::RichMessage>),
}

impl Format {
    pub fn new(entities: Option<&Vec<E>>, rich: Option<&RichMessage>) -> Self {
        if let Some(RichMessage::Message(rich)) = rich {
            return Self::Rich(Box::new(rich.clone()));
        }
        // Links, mentions and hashtags found by the server do not count as formatting.
        let formatted: Vec<_> = (entities.into_iter().flatten())
            .filter(|e| {
                matches!(
                    e,
                    E::Bold(_)
                        | E::Italic(_)
                        | E::Underline(_)
                        | E::Strike(_)
                        | E::Spoiler(_)
                        | E::Code(_)
                        | E::Pre(_)
                        | E::TextUrl(_)
                        | E::Blockquote(_)
                )
            })
            .cloned()
            .collect();
        if formatted.is_empty() {
            Self::Plain
        } else {
            Self::Entities(formatted)
        }
    }

    /// Display lines. `text` is the original message text, a rich message has its own.
    pub fn lines(&self, text: &str) -> Vec<Line<'static>> {
        let mut r = Renderer::default();
        match self {
            Self::Plain => return lines(text),
            Self::Entities(entities) => r.entities(text, entities),
            Self::Rich(rich) => {
                r.blocks(&rich.blocks, true);
                if rich.part {
                    r.blank();
                    r.label(t().rich_part)
                }
            }
        }
        r.flush();
        r.lines
    }
}

fn link() -> Style {
    Style::new().fg(pal().blue).underlined()
}
fn code() -> Style {
    Style::new().fg(pal().amber).bg(pal().active)
}
fn marked() -> Style {
    Style::new().bg(pal().active)
}
fn heading() -> Style {
    Style::new().fg(pal().blue).bold()
}

impl Renderer {
    fn entities(&mut self, text: &str, entities: &[E]) {
        // Telegram counts offsets in UTF-16 code units.
        let units: Vec<u16> = text.encode_utf16().collect();
        let at = |n: i32| usize::try_from(n).unwrap_or(0).min(units.len());
        let spans: Vec<_> = entities
            .iter()
            .map(|e| (at(e.offset()), at(e.offset().saturating_add(e.length())), e))
            .filter(|(start, end, _)| start < end)
            .collect();
        let mut cuts: Vec<_> = spans.iter().flat_map(|s| [s.0, s.1]).collect();
        cuts.extend([0, units.len()]);
        cuts.sort_unstable();
        cuts.dedup();
        let mut skip = false;
        for cut in cuts.windows(2) {
            let (from, to) = (cut[0], cut[1]);
            let active = || spans.iter().filter(|s| s.0 <= from && to <= s.1);
            let quotes = active().any(|s| matches!(s.2, E::Blockquote(_))) as usize;
            let pre = active().any(|s| matches!(s.2, E::Pre(_)));
            if (quotes, pre) != (self.quotes, self.code) {
                // The line break around a block is the one that separates it.
                skip = self.started;
                self.flush();
                (self.quotes, self.code) = (quotes, pre);
            }
            let part = String::from_utf16_lossy(&units[from..to]);
            let part = part.strip_prefix('\n').filter(|_| skip).unwrap_or(&part);
            skip = false;
            let style = active().fold(Style::new(), |all, s| {
                all.patch(match s.2 {
                    E::Bold(_) => Style::new().bold(),
                    E::Italic(_) => Style::new().italic(),
                    E::Underline(_) => Style::new().underlined(),
                    E::Strike(_) => Style::new().crossed_out(),
                    E::Spoiler(_) => marked(),
                    E::Code(_) => code(),
                    E::Pre(_) => Style::new().fg(pal().amber),
                    E::TextUrl(_) => link(),
                    _ => Style::new(),
                })
            });
            self.text(part, style);
            for (start, end, e) in &spans {
                if let E::TextUrl(e) = e
                    && *end == to
                {
                    let label = String::from_utf16_lossy(&units[*start..*end]);
                    self.styles.push(link());
                    self.links.push((e.url.clone(), label));
                    self.end(TagEnd::Link)
                }
            }
        }
    }

    fn label(&mut self, text: &str) {
        self.text(text, Style::new().fg(pal().dim))
    }

    fn styled(&mut self, style: Style, text: &T) {
        self.open(style);
        self.inline(text);
        self.styles.pop();
    }

    /// `text` followed by `url`, unless they are the same.
    fn linked(&mut self, url: &str, text: &T) {
        self.open(link());
        self.links.push((url.into(), String::new()));
        self.inline(text);
        self.end(TagEnd::Link)
    }

    fn inline(&mut self, text: &T) {
        match text {
            T::TextEmpty => {}
            T::TextPlain(x) => self.text(&x.text, self.style()),
            T::TextConcat(x) => x.texts.iter().for_each(|t| self.inline(t)),
            T::TextBold(x) => self.styled(Style::new().bold(), &x.text),
            T::TextItalic(x) => self.styled(Style::new().italic(), &x.text),
            T::TextUnderline(x) => self.styled(Style::new().underlined(), &x.text),
            T::TextStrike(x) => self.styled(Style::new().crossed_out(), &x.text),
            T::TextFixed(x) => self.styled(code(), &x.text),
            T::TextMarked(x) => self.styled(marked(), &x.text),
            T::TextSpoiler(x) => self.styled(marked(), &x.text),
            T::TextUrl(x) => self.linked(&x.url, &x.text),
            T::TextEmail(x) => self.linked(&format!("mailto:{}", x.email), &x.text),
            T::TextPhone(x) => self.linked(&x.phone, &x.text),
            T::TextSubscript(x) => {
                self.text("_", self.style());
                self.inline(&x.text)
            }
            T::TextSuperscript(x) => {
                self.text("^", self.style());
                self.inline(&x.text)
            }
            T::TextMath(x) => self.text(&x.source, self.style().patch(code())),
            T::TextCustomEmoji(x) => self.text(&x.alt, self.style()),
            T::TextImage(_) => self.text("▧", self.style()),
            T::TextDiff(x) => {
                self.styled(Style::new().crossed_out(), &x.old_text);
                self.text(" ", self.style());
                self.inline(&x.text)
            }
            T::TextButton(x) => self.button(&x.text),
            T::TextAnchor(x) => self.inline(&x.text),
            T::TextMention(x) => self.inline(&x.text),
            T::TextMentionName(x) => self.inline(&x.text),
            T::TextHashtag(x) => self.inline(&x.text),
            T::TextBotCommand(x) => self.inline(&x.text),
            T::TextCashtag(x) => self.inline(&x.text),
            T::TextAutoUrl(x) => self.inline(&x.text),
            T::TextAutoEmail(x) => self.inline(&x.text),
            T::TextAutoPhone(x) => self.inline(&x.text),
            T::TextBankCard(x) => self.inline(&x.text),
            T::TextDate(x) => self.inline(&x.text),
            T::TextTonAddress(x) => self.inline(&x.text),
        }
    }

    fn button(&mut self, text: &T) {
        self.text("[", self.style());
        self.inline(text);
        self.text("]", self.style())
    }

    fn line(&mut self, style: Style, text: &T) {
        self.flush();
        self.styled(style, text);
        self.flush()
    }

    fn media(&mut self, label: &str, caption: &PageCaption) {
        self.flush();
        self.label(label);
        self.caption(caption)
    }

    fn caption(&mut self, caption: &PageCaption) {
        let PageCaption::Caption(caption) = caption;
        self.line(Style::new(), &caption.text);
        self.line(Style::new().fg(pal().dim), &caption.credit)
    }

    /// Top-level blocks are `spaced` with one blank line.
    fn blocks(&mut self, blocks: &[B], spaced: bool) {
        for block in blocks {
            if spaced {
                self.blank()
            }
            self.block(block);
            self.flush()
        }
    }

    fn quote(&mut self, caption: &T, content: impl FnOnce(&mut Self)) {
        self.flush();
        self.quotes += 1;
        content(self);
        self.line(Style::new().fg(pal().dim), caption);
        self.quotes -= 1
    }

    /// One list item. The marker shows even when the item is empty.
    fn item(&mut self, marker: &str, check: Option<bool>, content: impl FnOnce(&mut Self)) {
        self.flush();
        let check = check.map_or("", |done| if done { "☑ " } else { "☐ " });
        self.marker = Some(format!("{marker} {check}"));
        content(self);
        if self.marker.is_some() {
            self.begin()
        }
        self.flush()
    }

    fn block(&mut self, block: &B) {
        let plain = Style::new();
        let dim = Style::new().fg(pal().dim);
        match block {
            B::Unsupported => self.label(t().unavailable),
            B::Anchor(_) => {}
            B::Title(x) => self.line(heading(), &x.text),
            B::Subtitle(x) => self.line(heading(), &x.text),
            B::Header(x) => self.line(heading(), &x.text),
            B::Subheader(x) => self.line(heading(), &x.text),
            B::Kicker(x) => self.line(heading(), &x.text),
            B::Heading1(x) => self.line(heading(), &x.text),
            B::Heading2(x) => self.line(heading(), &x.text),
            B::Heading3(x) => self.line(heading(), &x.text),
            B::Heading4(x) => self.line(heading(), &x.text),
            B::Heading5(x) => self.line(heading(), &x.text),
            B::Heading6(x) => self.line(heading(), &x.text),
            B::Paragraph(x) => self.line(plain, &x.text),
            B::AuthorDate(x) => self.line(dim, &x.author),
            B::Footer(x) => self.line(dim, &x.text),
            B::Thinking(x) => self.line(dim.italic(), &x.text),
            B::Math(x) => self.text(&x.source, code()),
            B::Divider => self.event(Event::Rule, ""),
            B::Preformatted(x) => {
                self.flush();
                self.code = true;
                self.line(Style::new().fg(pal().amber), &x.text);
                self.code = false
            }
            B::Blockquote(x) => self.quote(&x.caption, |r| r.line(plain, &x.text)),
            B::Pullquote(x) => self.quote(&x.caption, |r| r.line(plain, &x.text)),
            B::BlockquoteBlocks(x) => self.quote(&x.caption, |r| r.blocks(&x.blocks, false)),
            B::List(x) => {
                self.flush();
                self.lists.push(false);
                for item in &x.items {
                    match item {
                        PageListItem::Text(i) => {
                            self.item("•", i.checkbox.then_some(i.checked), |r| {
                                r.inline(&i.text)
                            })
                        }
                        PageListItem::Blocks(i) => {
                            self.item("•", i.checkbox.then_some(i.checked), |r| {
                                r.blocks(&i.blocks, false)
                            })
                        }
                    }
                }
                self.lists.pop();
            }
            B::OrderedList(x) => {
                self.flush();
                self.lists.push(true);
                let last = i32::try_from(x.items.len()).unwrap_or(i32::MAX);
                let mut next = x.start.unwrap_or(if x.reversed { last } else { 1 });
                for item in &x.items {
                    let (num, value) = match item {
                        PageListOrderedItem::Text(i) => (&i.num, i.value),
                        PageListOrderedItem::Blocks(i) => (&i.num, i.value),
                    };
                    let value = value.unwrap_or(next);
                    next = value.saturating_add(if x.reversed { -1 } else { 1 });
                    let marker = match num {
                        Some(num) => super::safe(num.trim_end_matches('.')),
                        None => value.to_string(),
                    } + ".";
                    match item {
                        PageListOrderedItem::Text(i) => {
                            self.item(&marker, i.checkbox.then_some(i.checked), |r| {
                                r.inline(&i.text)
                            })
                        }
                        PageListOrderedItem::Blocks(i) => {
                            self.item(&marker, i.checkbox.then_some(i.checked), |r| {
                                r.blocks(&i.blocks, false)
                            })
                        }
                    }
                }
                self.lists.pop();
            }
            B::Table(x) => {
                self.line(Style::new().bold(), &x.title);
                self.table(&x.rows)
            }
            B::Details(x) => {
                self.flush();
                self.text("▾ ", dim);
                self.styled(Style::new().bold(), &x.title);
                self.blocks(&x.blocks, false)
            }
            B::Photo(x) => self.media(t().photo, &x.caption),
            B::Video(x) => self.media(t().attachment, &x.caption),
            B::Audio(x) => self.media(t().attachment, &x.caption),
            B::Map(x) => self.media(t().attachment, &x.caption),
            B::InputPageBlockMap(x) => self.media(t().attachment, &x.caption),
            B::Document(x) => self.media(t().file, &x.caption),
            B::Embed(x) => {
                let url = x.url.as_deref().unwrap_or_default();
                self.media(&format!("{} {url}", t().attachment), &x.caption)
            }
            B::EmbedPost(x) => {
                self.label(&format!("{} {}", x.author, x.url));
                self.blocks(&x.blocks, false);
                self.caption(&x.caption)
            }
            B::Cover(x) => self.block(&x.cover),
            B::Collage(x) => {
                self.blocks(&x.items, false);
                self.caption(&x.caption)
            }
            B::Slideshow(x) => {
                self.blocks(&x.items, false);
                self.caption(&x.caption)
            }
            B::Channel(x) => self.label(match &x.channel {
                Chat::Channel(c) => &c.title,
                Chat::ChannelForbidden(c) => &c.title,
                _ => t().unavailable,
            }),
            B::RelatedArticles(x) => {
                self.line(heading(), &x.title);
                for PageRelatedArticle::Article(a) in &x.articles {
                    let title = a.title.clone().unwrap_or_else(|| a.url.clone());
                    self.linked(&a.url, &types::TextPlain { text: title }.into());
                    self.flush()
                }
            }
            B::ButtonRow(x) => {
                for PageButton::Button(b) in &x.buttons {
                    self.button(&b.text);
                    self.text(" ", plain)
                }
            }
        }
    }

    // shortcut: row spans leave later cells unshifted and wide tables wrap, until layout knows the width.
    fn table(&mut self, rows: &[PageTableRow]) {
        let rows: Vec<Vec<Line>> = rows
            .iter()
            .map(|PageTableRow::Row(row)| {
                let mut cells = Vec::new();
                for PageTableCell::Cell(cell) in &row.cells {
                    let mut r = Self::default();
                    if cell.header {
                        r.open(Style::new().bold())
                    }
                    if let Some(text) = &cell.text {
                        r.inline(text)
                    }
                    r.flush();
                    let mut spans = Vec::new();
                    for line in r.lines {
                        if !spans.is_empty() {
                            spans.push(" ".into())
                        }
                        spans.extend(line.spans)
                    }
                    cells.push(Line::from(spans));
                    // A real table fits far fewer columns, a hostile span must not fill memory.
                    let extra = cell.colspan.unwrap_or(1).clamp(1, 20) - 1;
                    cells.extend((0..extra).map(|_| Line::default()))
                }
                cells
            })
            .collect();
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let widths: Vec<_> = (0..columns)
            .map(|c| {
                let cells = rows.iter().filter_map(|row| row.get(c));
                cells.map(Line::width).max().unwrap_or(0)
            })
            .collect();
        for row in rows {
            self.begin();
            let last = row.len().saturating_sub(1);
            for (c, cell) in row.into_iter().enumerate() {
                let gap = widths[c] - cell.width();
                self.line.extend(cell.spans);
                if c < last {
                    self.line.push(" ".repeat(gap).into());
                    self.line.push(" │ ".fg(pal().dim))
                }
            }
            self.flush()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> T {
        types::TextPlain { text: text.into() }.into()
    }
    fn shown(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn entities_use_utf16_offsets() {
        let text = "🦀 При*вет сайт\nцитата\nfn a()\n\nконец";
        let entities: Vec<E> = vec![
            types::MessageEntityBold {
                offset: 3,
                length: 3,
            }
            .into(),
            types::MessageEntityTextUrl {
                offset: 11,
                length: 4,
                url: "https://e.com".into(),
            }
            .into(),
            types::MessageEntityBlockquote {
                collapsed: false,
                offset: 16,
                length: 6,
            }
            .into(),
            types::MessageEntityPre {
                offset: 23,
                length: 6,
                language: "rust".into(),
            }
            .into(),
            // Out of range values from the network must not panic.
            types::MessageEntityItalic {
                offset: 900,
                length: i32::MAX,
            }
            .into(),
            types::MessageEntityItalic {
                offset: -5,
                length: 2,
            }
            .into(),
        ];
        let lines = Format::new(Some(&entities), None).lines(text);
        assert_eq!(
            shown(&lines),
            [
                "🦀 При*вет сайт (https://e.com)",
                "▎ цитата",
                "  fn a()",
                "",
                "конец"
            ]
        );
        let bold = &lines[0].spans[1];
        assert_eq!(bold.content, "При");
        assert!(bold.style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn automatic_links_keep_raw_markdown() {
        let url = types::MessageEntityUrl {
            offset: 0,
            length: 3,
        }
        .into();
        let lines = Format::new(Some(&vec![url]), None).lines("e.c **жирный**");
        assert_eq!(shown(&lines), ["e.c жирный"]);
    }

    #[test]
    fn rich_blocks_are_shown() {
        let cell = |text: &str| -> PageTableCell {
            types::PageTableCell {
                header: false,
                align_center: false,
                align_right: false,
                valign_middle: false,
                valign_bottom: false,
                text: Some(plain(text)),
                colspan: None,
                rowspan: None,
            }
            .into()
        };
        let row = |a, b| {
            types::PageTableRow {
                cells: vec![cell(a), cell(b)],
            }
            .into()
        };
        let item = |checkbox, text: &str| -> PageListItem {
            types::PageListItemText {
                checkbox,
                checked: true,
                text: plain(text),
            }
            .into()
        };
        let paragraph = |text| -> B { types::PageBlockParagraph { text: plain(text) }.into() };
        let ordered = types::PageListOrderedItemBlocks {
            checkbox: false,
            checked: false,
            num: None,
            blocks: vec![paragraph("раз"), paragraph("два")],
            value: None,
            r#type: None,
        };
        let rich = types::RichMessage {
            rtl: false,
            part: true,
            blocks: vec![
                types::PageBlockHeading1 {
                    text: plain("План"),
                }
                .into(),
                types::PageBlockList {
                    items: vec![item(false, "один"), item(true, "готово"), item(false, "")],
                }
                .into(),
                types::PageBlockOrderedList {
                    reversed: false,
                    items: vec![ordered.into()],
                    start: Some(3),
                    r#type: None,
                }
                .into(),
                types::PageBlockTable {
                    bordered: true,
                    striped: false,
                    compact: false,
                    title: T::TextEmpty,
                    rows: vec![row("a", "b"), row("длинно", "c")],
                }
                .into(),
            ],
            photos: vec![],
            documents: vec![],
        };
        let lines = Format::new(None, Some(&rich.into())).lines("");
        assert_eq!(
            shown(&lines),
            [
                "План",
                "",
                "• один",
                "• ☑ готово",
                "• ",
                "",
                "3. раз",
                "  два",
                "",
                "a      │ b",
                "длинно │ c",
                "",
                t().rich_part,
            ]
        );
    }
}
