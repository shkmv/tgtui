use super::{
    App, Chat, Draft, Focus, Post, REACTIONS, clean,
    folders::{ATTENTION, Kind, Level, numbered},
    i18n::t,
    photo,
    picker::Search,
    quote,
    theme::Palette,
};
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Clear, Paragraph, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;

pub mod markdown;

pub const SPLIT: u16 = 78;
/// Width from which the folders get a column of their own.
const RAIL: u16 = 120;
/// Colors of the current Omarchy theme, or the original palette without one.
fn pal() -> Palette {
    crate::theme::current()
}

fn fill(f: &mut Frame, r: Rect, bg: Color) {
    f.render_widget(Block::new().fg(pal().text).bg(bg), r)
}
fn pad(r: Rect, n: u16) -> Rect {
    r.inner(Margin::new(n, 0))
}
fn row(r: Rect, y: u16) -> Rect {
    Rect::new(r.x, r.y + y, r.width, 1)
}
fn center(f: &mut Frame, r: Rect, s: &str) {
    if !r.is_empty() {
        f.render_widget(Line::from(s).centered().fg(pal().dim), row(r, r.height / 2))
    }
}

/// Time for today, otherwise the `older` format.
fn date(t: jiff::Timestamp, today: jiff::civil::Date, older: &str) -> String {
    let local = t.to_zoned(jiff::tz::TimeZone::system());
    local
        .strftime(if local.date() == today {
            "%H:%M"
        } else {
            older
        })
        .to_string()
}

/// Saved summary with highlighted markers. The markers and the header come from the
/// prompt and saved files, which stay Russian, so only the shown labels are translated.
pub fn summary_text(content: &str) -> Text<'_> {
    let mut lines = Vec::new();
    for (i, raw) in content.lines().enumerate() {
        if i == 0 && raw.contains("  ·  сообщений ") {
            let line = summary_header(raw).map_or_else(|| Line::from(raw), Line::from);
            lines.push(line.fg(pal().dim));
            continue;
        }
        let trimmed = raw.trim_start();
        let item = trimmed.strip_prefix("- ").unwrap_or(trimmed);
        let Some((tag, body)) = item.strip_prefix('[').and_then(|s| s.split_once(']')) else {
            lines.push(Line::from(raw));
            continue;
        };
        let (label, color) = match tag {
            "Риск" => (t().risk, pal().warning),
            "Важно" => (t().important, pal().amber),
            "Решение" => (t().decision, pal().mint),
            "Вопрос" => (t().question, pal().blue),
            "Инфо" => ("•", pal().dim),
            _ => {
                lines.push(Line::from(raw));
                continue;
            }
        };
        if lines.last().is_some_and(|l| l.width() > 0) {
            lines.push(Line::default())
        }
        let mut spans = vec![label.fg(color).bold(), "  ".into()];
        let mut rest = body.trim_start();
        while let Some((start, mark)) = ["**", "__"]
            .into_iter()
            .filter_map(|m| rest.find(m).map(|i| (i, m)))
            .min_by_key(|&(i, _)| i)
        {
            let after = &rest[start + mark.len()..];
            let Some((phrase, tail)) = after.split_once(mark) else {
                break;
            };
            if phrase.is_empty() {
                break;
            }
            spans.push(rest[..start].into());
            spans.push(if mark == "**" {
                phrase.bold()
            } else {
                phrase.underlined().fg(pal().blue)
            });
            rest = tail;
        }
        spans.push(rest.into());
        lines.push(Line::from(spans));
    }
    Text::from(lines)
}

/// The saved Russian header in the interface language, or `None` if it is not one
/// written by `summary::generate`, so unknown text is shown as is.
fn summary_header(raw: &str) -> Option<String> {
    let (rest, count) = raw.rsplit_once("  ·  сообщений ")?;
    let count = count.parse().ok()?;
    let (head, scope) = rest.rsplit_once("  ·  ")?;
    let unread = match scope {
        "Непрочитанные" => true,
        "Последние" => false,
        _ => return None,
    };
    Some((t().summary_header)(head, unread, count))
}

pub fn summary(f: &mut Frame, title: &str, content: Text<'_>, help: &str, scroll: &mut u16) {
    let area = f.area();
    fill(f, area, pal().base);
    let panel = pad(area, area.width.saturating_sub(84) / 2);
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(panel);
    f.render_widget(
        Line::from(vec![
            t().summary_title.fg(pal().base).bg(pal().mint).bold(),
            format!("  {title}").bold(),
        ]),
        header,
    );
    let body = pad(body, 1);
    let paragraph = Paragraph::new(content).wrap(Wrap { trim: false });
    *scroll = (*scroll).min(
        paragraph
            .line_count(body.width)
            .saturating_sub(body.height as usize) as u16,
    );
    f.render_widget(paragraph.scroll((*scroll, 0)), body);
    f.render_widget(help.fg(pal().blue), pad(footer, 1));
}

/// The settings with row `selected`, whose value is typed in `edit`. The `notice` takes the
/// place of the row's description.
pub fn settings(
    f: &mut Frame,
    values: &[String],
    selected: usize,
    edit: Option<&Draft>,
    notice: &str,
) {
    let area = f.area();
    fill(f, area, pal().base);
    let panel = pad(area, area.width.saturating_sub(84) / 2);
    let [header, body, about, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(3),
        Constraint::Length(1),
    ])
    .areas(panel);
    f.render_widget(
        t().settings_title.fg(pal().base).bg(pal().mint).bold(),
        header,
    );
    let body = pad(body, 1);
    const LABEL: usize = 20;
    let room = usize::from(body.width).saturating_sub(LABEL + 2);
    let mut lines = Vec::new();
    let mut y = 0;
    for (i, ((label, _), value)) in t().settings_rows.iter().zip(values).enumerate() {
        // The interface rows come first, the AI provider starts the second part.
        if let Some(head) = [0, 3].iter().position(|&first| first == i) {
            if i > 0 {
                lines.push(Line::default())
            }
            lines.push(Line::from(t().settings_heads[head].fg(pal().dim)));
        }
        let line = Line::from(vec![
            if i == selected { "› " } else { "  " }.fg(pal().mint),
            format!("{label:<LABEL$}").into(),
            cut(value, room).fg(pal().blue),
        ]);
        if i == selected {
            y = lines.len() as u16;
            lines.push(line.bold().bg(pal().active))
        } else {
            lines.push(line)
        }
    }
    let scroll = (y + 1).saturating_sub(body.height);
    f.render_widget(Paragraph::new(lines).scroll((scroll, 0)), body);
    if let Some(draft) = edit
        && room > 0
        && !body.is_empty()
    {
        let mut field = row(body, y - scroll);
        field.x += LABEL as u16 + 2;
        field.width = room as u16;
        f.render_widget(Clear, field);
        fill(f, field, pal().active);
        one_line(f, field, draft);
    }
    let about_text = if notice.is_empty() {
        t().settings_rows[selected].1.fg(pal().dim)
    } else {
        notice.fg(pal().amber)
    };
    f.render_widget(
        Paragraph::new(about_text).wrap(Wrap { trim: false }),
        pad(about, 1),
    );
    let help = if edit.is_some() {
        t().hint_settings_edit
    } else {
        t().hint_settings
    };
    f.render_widget(help.fg(pal().blue), pad(footer, 1));
}

impl App {
    pub fn draw(&mut self, f: &mut Frame) {
        self.draw_frame(f, false)
    }
    pub fn draw_frame(&mut self, f: &mut Frame, native: bool) {
        self.receipt = None;
        let area = f.area();
        fill(f, area, pal().base);
        if area.height < 5 || area.width < 16 {
            return center(f, area, t().enlarge);
        }
        let [main, footer] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
        self.column = area.width >= RAIL;
        if self.focus == Focus::Folders && !self.column {
            self.focus = Focus::Chats
        }
        let list = self.focus == Focus::Chats;
        let wide = area.width >= SPLIT;
        if let Some(image) = &self.image {
            if !native {
                photo::draw(f, main, image);
            }
        } else if self.focus == Focus::Search {
            self.draw_picker(f, main);
        } else {
            let rail = if self.column { 22 } else { 0 };
            let [sections, side, thread] = Layout::horizontal([
                Constraint::Length(rail),
                Constraint::Length(if rail > 0 {
                    ((area.width - rail) * 3 / 8).min(42)
                } else if wide {
                    (area.width / 3).clamp(28, 42)
                } else if list {
                    area.width
                } else {
                    0
                }),
                Constraint::Min(0),
            ])
            .areas(main);
            if !sections.is_empty() {
                self.rail(f, sections)
            }
            if !side.is_empty() {
                self.sidebar(f, side, list, rail > 0)
            }
            if !thread.is_empty() {
                self.thread(f, thread)
            }
            if self.editor && self.focus == Focus::Write {
                self.draw_editor(f, main)
            }
            if self.confirming() {
                self.draw_forward(f, main)
            }
        }
        let (mode, color) = if self.image.is_some() {
            (" PHOTO ", pal().blue)
        } else if self.pending_g {
            (" g… ", pal().blue)
        } else {
            match self.focus {
                _ if self.forward.is_some() => (" FORWARD ", pal().mint),
                Focus::Write => (" INSERT ", pal().mint),
                Focus::Folders => (" FOLDERS ", pal().mint),
                Focus::Search if self.picker.folders => (" FOLDERS ", pal().mint),
                Focus::Search => (" SEARCH ", pal().amber),
                _ => (" NORMAL ", pal().blue),
            }
        };
        let [label, footer] = Layout::horizontal([
            Constraint::Length(mode.chars().count() as u16),
            Constraint::Min(0),
        ])
        .areas(footer);
        f.render_widget(mode.fg(pal().base).bg(color).bold(), label);
        let t = t();
        let help = if self.image.is_some() {
            t.hint_photo
        } else {
            match self.focus {
                _ if self.confirming() => t.hint_forward,
                Focus::Search if self.forward.is_some() => t.hint_forward_pick,
                Focus::Folders => t.hint_folders,
                Focus::Chats => t.hint_chats,
                Focus::Search => t.hint_search,
                Focus::History if self.react.is_some() => t.hint_react,
                Focus::History if !self.marked.is_empty() => t.hint_marked,
                Focus::History
                    if self
                        .posts
                        .as_ref()
                        .and_then(|p| p.get(self.selected))
                        .is_some_and(|p| p.photo.is_some()) =>
                {
                    t.hint_photo_post
                }
                Focus::History if self.ackable().is_some_and(|(_, p)| !p.fragile) => {
                    t.hint_mentions
                }
                Focus::History if self.index().is_some_and(|i| self.chats[i].unread > 0) => {
                    t.hint_unread
                }
                Focus::History => t.hint_history,
                Focus::Write if self.path.is_some() => t.hint_path,
                Focus::Write if self.markdown => t.hint_preview,
                Focus::Write if self.editor => t.hint_editor,
                Focus::Write
                    if self
                        .index()
                        .is_some_and(|i| self.chats[i].draft.reply.is_some()) =>
                {
                    t.hint_reply
                }
                Focus::Write => t.hint_write,
            }
        };
        let mut footer = pad(footer, 1);
        if let Some(undo) = self.undoable() {
            let hint = Line::from(vec![
                "Ctrl+Z".fg(pal().blue).bold(),
                format!(" {} · {}   ", t.hint_undo, cut(&undo.title, 24)).fg(pal().mint),
            ]);
            let [left, rest] =
                Layout::horizontal([Constraint::Length(hint.width() as u16), Constraint::Min(0)])
                    .areas(footer);
            f.render_widget(hint, left);
            footer = rest;
        }
        if !self.status.is_empty() {
            f.render_widget(clean(&self.status).fg(pal().amber), footer)
        } else {
            let hints = help
                .split("   ")
                // `h` goes to the folder column, or `f` opens the folder window without it.
                .filter(|s| !(self.column && s.starts_with("f ")))
                .filter(|s| self.column || self.focus != Focus::Chats || !s.starts_with("h "))
                .flat_map(|s| {
                    let (key, action) = s.split_once(' ').unwrap();
                    [
                        key.fg(pal().blue).bold(),
                        format!(" {action}   ").fg(pal().dim),
                    ]
                })
                .collect::<Vec<_>>();
            f.render_widget(Line::from(hints), footer);
        }
    }

    /// Compact popup over `area` for long drafts.
    fn draw_editor(&mut self, f: &mut Frame, area: Rect) {
        let Some(i) = self.index() else { return };
        let draft = &self.chats[i].draft;
        let (w, h) = (area.width.min(72), area.height.min(16));
        let popup = Rect::new(
            area.x + (area.width - w) / 2,
            area.y + (area.height - h) / 2,
            w,
            h,
        );
        let (sent, entities) = markdown::outgoing(&draft.text);
        let count = sent.chars().count();
        let limit = draft.limit();
        let count = format!(" {count}/{limit} ").fg(if count > limit {
            pal().warning
        } else {
            pal().dim
        });
        let label = if self.markdown {
            t().preview
        } else {
            t().editor
        };
        let taken = label.chars().count() + count.width() + 6;
        let mut title = vec![label.fg(pal().blue).bold(), "→ ".fg(pal().blue)];
        title.extend(who(
            &self.chats[i],
            w.saturating_sub(taken as u16),
            pal().text,
            pal().amber,
        ));
        title.push(" ".into());
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(pal().blue))
            .title(Line::from(title))
            .title_top(Line::from(count).right_aligned())
            .bg(pal().active)
            .fg(pal().text);
        let inner = pad(block.inner(popup), 1);
        f.render_widget(Clear, popup);
        f.render_widget(block, popup);
        let reply = draft.reply.as_ref().filter(|_| inner.height > 2);
        let photo = draft.photo.as_ref().filter(|_| inner.height > 3);
        let [replying, attached, text] = Layout::vertical([
            Constraint::Length(u16::from(reply.is_some())),
            Constraint::Length(u16::from(photo.is_some())),
            Constraint::Min(0),
        ])
        .areas(inner);
        if let Some((_, preview)) = reply {
            let label = vec![t().reply.fg(pal().blue), preview.as_str().fg(pal().dim)];
            f.render_widget(Line::from(label), replying);
        }
        if let Some(photo) = photo {
            f.render_widget(attachment(photo), attached);
        }
        if text.is_empty() {
            return;
        }
        self.editor_width = text.width;
        if self.markdown {
            if draft.text.trim().is_empty() {
                return center(f, text, t().draft_empty);
            }
            // Exactly what will be sent, drawn as the history will draw it.
            let lines = markdown::Format::new(Some(&entities), None).lines(&sent);
            let preview = Paragraph::new(lines).wrap(Wrap { trim: false });
            let bottom = preview
                .line_count(text.width)
                .saturating_sub(text.height.into());
            self.markdown_top = self.markdown_top.min(bottom);
            let top = u16::try_from(self.markdown_top).unwrap_or(u16::MAX);
            return f.render_widget(preview.scroll((top, 0)), text);
        }
        let (lines, x, y) = draft_lines(draft, text.width, true);
        let height = usize::from(text.height);
        self.editor_top = self
            .editor_top
            .clamp((y + 1).saturating_sub(height), y)
            .min(lines.len().saturating_sub(height));
        let visible: Vec<_> = lines
            .into_iter()
            .skip(self.editor_top)
            .take(height)
            .collect();
        f.render_widget(Paragraph::new(visible), text);
        f.set_cursor_position((text.x + x, text.y + (y - self.editor_top) as u16));
    }

    /// Confirmation over `area` naming the destination and the forwarded message.
    fn draw_forward(&self, f: &mut Frame, area: Rect) {
        let Some(forward) = &self.forward else { return };
        let Some((to, title)) = &forward.to else {
            return;
        };
        // A list refresh may have dropped the destination, its pinned title still shows.
        let chat = self.chats.iter().find(|c| c.peer.id == to.id);
        let accent = if chat.is_some_and(|c| !kind(c).is_empty()) {
            pal().amber
        } else {
            pal().blue
        };
        let (w, h) = (area.width.min(64), area.height.min(6));
        let popup = Rect::new(
            area.x + (area.width - w) / 2,
            area.y + (area.height - h) / 2,
            w,
            h,
        );
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(accent))
            .title(t().forward_title.fg(accent).bold())
            .bg(pal().active)
            .fg(pal().text);
        let inner = pad(block.inner(popup), 1);
        f.render_widget(Clear, popup);
        f.render_widget(block, popup);
        let width = Span::raw(t().forward_dest)
            .width()
            .max(Span::raw(t().forward_message).width());
        let label = |s: &str| format!("{s:<width$}  ").fg(pal().dim);
        let mut dest = vec![label(t().forward_dest)];
        match chat {
            Some(chat) => {
                let room = inner.width.saturating_sub(width as u16 + 2);
                dest.extend(who(chat, room, pal().text, pal().amber))
            }
            None => dest.push(clean(title).fg(pal().text).bold()),
        }
        let lines = vec![
            Line::from(dest),
            Line::from(vec![
                label(t().forward_message),
                clean(&forward.snippet).into(),
            ]),
        ];
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }

    fn draw_picker(&self, f: &mut Frame, area: Rect) {
        let picker = &self.picker;
        let wide = area.width >= 70;
        let popup = area.inner(Margin::new(
            if wide {
                (area.width / 12).max(area.width.saturating_sub(122) / 2)
            } else {
                0
            },
            area.height.saturating_sub(8) / 8,
        ));
        let [left, preview] = Layout::horizontal([
            Constraint::Percentage(if wide { 52 } else { 100 }),
            Constraint::Min(0),
        ])
        .areas(popup);
        let total = if picker.folders {
            self.folders.len()
        } else {
            self.chats.len()
        };
        let count = format!(
            " {} / {}{} ",
            picker.hits.iter().filter(|h| h.post.is_none()).count(),
            total,
            if self.more.is_some() { "…" } else { "" }
        );
        let border = Block::bordered()
            .border_type(ratatui::widgets::BorderType::Rounded)
            .border_style(pal().blue)
            .bg(pal().panel)
            .title(
                if picker.folders {
                    t().folders
                } else if self.forward.is_some() {
                    t().forward_to
                } else {
                    t().chat_search
                }
                .bold()
                .fg(pal().blue),
            )
            .title_bottom(Line::from(count).right_aligned().fg(pal().dim));
        let inner = border.inner(left);
        f.render_widget(border, left);
        let prompt = row(inner, 0);
        fill(f, prompt, pal().out);
        f.render_widget(" ❯ ".fg(pal().blue), prompt);
        one_line(f, pad(prompt, 3), &picker.query);
        let gap = if inner.height > 5 { 2 } else { 1 };
        let rows = usize::from(inner.height - gap);
        if picker.hits.is_empty() {
            let label = match picker.search {
                Search::Running => format!(" {}", t().searching),
                Search::Failed => format!(" {}", t().search_failed),
                Search::Off | Search::Done => t().no_matches.into(),
            };
            f.render_widget(label.fg(pal().dim), row(inner, gap));
            return;
        }
        // `None` is the heading between the chats found by title and by messages.
        let mut list: Vec<_> = (0..picker.hits.len()).map(Some).collect();
        let titles = picker.hits.iter().filter(|h| h.post.is_none()).count();
        let heading = match picker.search {
            Search::Off => "",
            Search::Running => t().searching,
            Search::Failed => t().search_failed,
            Search::Done if titles == list.len() => t().search_none,
            Search::Done => t().in_messages,
        };
        if !heading.is_empty() {
            list.insert(titles, None)
        }
        let at = list.iter().position(|n| *n == Some(picker.selected));
        let start = at
            .unwrap_or(0)
            .saturating_sub(rows / 2)
            .min(list.len().saturating_sub(rows));
        let counts: Vec<_> = if picker.folders {
            (self.folders.iter())
                .map(|folder| self.counts(folder.rows.iter().map(|&i| &self.chats[i])))
                .collect()
        } else {
            Vec::new()
        };
        let keys = numbered(&self.filters);
        // Each mark has its own column, as wide as its longest counter.
        let mut columns = LEVELS.map(|level| {
            let most = counts.iter().map(|c| c[level as usize]).max().unwrap_or(0);
            if most > 0 {
                most.to_string().len() + 2
            } else {
                0
            }
        });
        // A narrow window drops the least important ones and keeps 12 cells for the title.
        for level in LEVELS.into_iter().rev() {
            if columns.iter().sum::<usize>() + 5 + 12 > inner.width.into() {
                columns[level as usize] = 0
            }
        }
        for (y, n) in list.into_iter().skip(start).take(rows).enumerate() {
            let line = row(inner, gap + y as u16);
            let Some(n) = n else {
                f.render_widget(heading.fg(pal().dim).italic(), pad(line, 1));
                continue;
            };
            let hit = &picker.hits[n];
            let title = if picker.folders {
                &self.folders[hit.index].title
            } else {
                &self.chats[hit.index].title
            };
            let active = n == picker.selected;
            if active {
                fill(f, line, pal().active)
            }
            let [line, counters] = Layout::horizontal([
                Constraint::Min(0),
                Constraint::Length(columns.iter().sum::<usize>() as u16),
            ])
            .areas(line);
            let mut spans = vec![if active {
                " › ".fg(pal().blue).bold()
            } else {
                "   ".into()
            }];
            if picker.folders {
                spans.push(key(&keys, self.folders[hit.index].id))
            }
            let chat = (!picker.folders).then(|| &self.chats[hit.index]);
            if let Some(chat) = chat {
                spans.extend([tag(chat), " ".into()])
            }
            if let Some(post) = hit.post {
                let post = &picker.found[post].1;
                let title = cut(title, usize::from(line.width) / 3);
                let stamp = date(post.date, jiff::Zoned::now().date(), t().short_date);
                spans.push(title.fg(pal().text));
                spans.push(format!("  {stamp}  ").fg(pal().dim));
                spans.extend(snippet(&post.text, &picker.query.text));
                f.render_widget(Line::from(spans), line);
                continue;
            }
            spans.extend(title.graphemes(true).enumerate().map(|(i, g)| {
                if hit.positions.binary_search(&(i as u32)).is_ok() {
                    g.fg(pal().mint).bold()
                } else {
                    g.fg(pal().text)
                }
            }));
            if picker.folders && hit.index == self.folder {
                spans.push(" ✓".fg(pal().mint))
            }
            if let Some(kind) = chat.map(kind).filter(|k| !k.is_empty()) {
                spans.push(format!(" · {kind}").fg(pal().dim))
            }
            if let Some(chat) = chat.filter(|c| c.unread > 0) {
                let quiet = chat.level(&self.scopes) == Some(Level::Quiet);
                let color = if quiet { pal().dim } else { pal().blue };
                spans.push(format!("  {}", chat.unread).fg(color))
            }
            f.render_widget(Line::from(spans), line);
            if picker.folders {
                let cells = LEVELS.map(|level| {
                    let (count, width) =
                        (counts[hit.index][level as usize], columns[level as usize]);
                    let (mark, color) = mark(level);
                    let text = if count > 0 && width > 0 {
                        format!("{mark}{count}")
                    } else {
                        String::new()
                    };
                    format!("{text:>width$}").fg(color).bold()
                });
                f.render_widget(Line::from(cells.to_vec()), counters);
            }
        }
        if !wide {
            return;
        }
        let index = picker.current().unwrap().index;
        let border = Block::bordered()
            .border_type(ratatui::widgets::BorderType::Rounded)
            .border_style(pal().dim)
            .title(
                if picker.folders {
                    t().chats
                } else if picker.post().is_some() {
                    t().found_message
                } else {
                    t().last_message
                }
                .fg(pal().dim),
            );
        let content = pad(border.inner(preview), 1);
        f.render_widget(border, preview);
        if picker.folders {
            let folder = &self.folders[index];
            let stats = (t().folder_stats)(folder.rows.len());
            let [left, right] = Layout::horizontal([
                Constraint::Length(Span::raw(stats.as_str()).width() as u16 + 2),
                Constraint::Min(0),
            ])
            .areas(row(content, 0));
            f.render_widget(stats.fg(pal().blue), left);
            let rows = folder.rows.iter().map(|&i| &self.chats[i]);
            f.render_widget(self.attention(rows, right.width), right);
            for (line, &i) in content.rows().skip(2).zip(&folder.rows) {
                let chat = &self.chats[i];
                let (mark, color) = chat.level(&self.scopes).map_or((" ", pal().dim), mark);
                let text = chat.last.as_ref().map(|p| clean(&p.text));
                f.render_widget(
                    Line::from(vec![
                        tag(chat),
                        " ".into(),
                        mark.fg(color).bold(),
                        " ".into(),
                        chat.title.as_str().into(),
                        "  ".into(),
                        text.unwrap_or_default().fg(pal().dim),
                    ]),
                    line,
                );
            }
            return;
        }
        let chat = &self.chats[index];
        let title = who(chat, content.width, pal().blue, pal().amber);
        f.render_widget(Line::from(title), row(content, 0));
        if content.height < 3 {
            return;
        }
        let Some(post) = picker.post().or(chat.last.as_ref()) else {
            return center(f, content, t().no_messages);
        };
        let stamp = date(post.date, jiff::Zoned::now().date(), t().short_date);
        let meta = if post.sender == chat.title || post.sender.is_empty() {
            stamp
        } else {
            format!("{}  {stamp}", post.sender)
        };
        f.render_widget(meta.fg(pal().dim), row(content, 1));
        let mut lines = Vec::new();
        post_lines(post, &mut lines, content.width, 8.min(content.height - 2));
        let body = Rect::new(content.x, content.y + 2, content.width, content.height - 2);
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);
    }

    fn sidebar(&mut self, f: &mut Frame, r: Rect, focused: bool, rail: bool) {
        fill(f, r, pal().panel);
        let folder = &self.folders[self.folder];
        // The folder column already names the folder.
        if !rail {
            let header = pad(row(r, 1), 1);
            let count = format!(
                " {}{}",
                folder.rows.len(),
                if self.more.is_some() { "…" } else { "" }
            );
            let [title, total] = Layout::horizontal([
                Constraint::Min(0),
                Constraint::Length(count.chars().count() as u16),
            ])
            .areas(header);
            f.render_widget(
                Line::from(vec![
                    "f ".fg(pal().mint),
                    folder
                        .title
                        .as_str()
                        .bold()
                        .fg(if focused { pal().blue } else { pal().text }),
                ]),
                title,
            );
            f.render_widget(count.fg(pal().dim), total);
        }
        // The folder column has the counters too.
        let head = if rail { 1 } else { 3 };
        if !rail {
            let counters = pad(row(r, 2), 1);
            let loud = |c: &&Chat| c.level(&self.scopes) != Some(Level::Quiet);
            let counted = self.attention(self.chats.iter().filter(loud), counters.width);
            f.render_widget(counted, counters);
        }
        if folder.rows.is_empty() {
            return center(f, r, t().no_chats);
        }
        // The one-line list shows the last message of the selected chat below, where there is room.
        let foot = if self.dense && r.height >= 14 { 4 } else { 0 };
        let height = if self.dense { 1 } else { 2 };
        let list = Rect::new(r.x, r.y + head, r.width, r.height - head - foot);
        // A blank line between chats, unless the window is low.
        let gap = u16::from(!self.dense && list.height >= 18);
        let count = ((list.height + gap) / (height + gap)).max(1) as usize;
        self.first = self
            .first
            .min(folder.row)
            .max((folder.row + 1).saturating_sub(count))
            .min(folder.rows.len().saturating_sub(count));
        let shown = || folder.rows.iter().skip(self.first).take(count);
        let today = jiff::Zoned::now().date();
        let stamp = |chat: &Chat| {
            let last = chat.last.as_ref();
            last.map(|p| date(p.date, today, t().short_date))
                .unwrap_or_default()
        };
        let widest = shown().map(|&i| self.badge(&self.chats[i]).width()).max();
        for (offset, &i) in shown().enumerate() {
            let chat = &self.chats[i];
            let y = list.y + offset as u16 * (height + gap);
            let item = Rect::new(r.x, y, r.width, height.min(list.height));
            let active = self.first + offset == folder.row;
            if active {
                fill(f, item, pal().active);
                for line in item.rows() {
                    f.render_widget("▎".fg(if focused { pal().blue } else { pal().dim }), line)
                }
            }
            let muted = if active { pal().text } else { pal().dim };
            let badge = self.badge(chat);
            let level = chat.level(&self.scopes);
            let mark = match level {
                Some(Level::Mention) => Some("@".fg(pal().base).bg(pal().warning).bold()),
                Some(Level::Alert) => Some("!".fg(pal().amber).bold()),
                Some(Level::Quiet) | None => None,
            };
            let [initials, top] = Layout::horizontal([Constraint::Length(3), Constraint::Min(0)])
                .areas(pad(row(item, 0), if self.dense { 1 } else { 2 }));
            // Colored letters only: a column of filled tags outshines the titles.
            let tag = tag(chat);
            let color = tag.style.bg.unwrap();
            f.render_widget(tag.content.fg(color).bold(), initials);
            let waits = matches!(level, Some(Level::Mention | Level::Alert));
            if self.dense {
                // Marks and counters keep their columns, so titles line up.
                let [sign, title, time, counter] = Layout::horizontal([
                    Constraint::Length(2),
                    Constraint::Min(0),
                    Constraint::Length(if r.width >= 32 { 7 } else { 0 }),
                    Constraint::Length(widest.map_or(0, |w| if w > 0 { w + 1 } else { 0 }) as u16),
                ])
                .areas(top);
                f.render_widget(mark.unwrap_or_default(), sign);
                let state = if self.typing.contains_key(&chat.peer.id) {
                    " …".fg(pal().mint).bold()
                } else if !chat.draft.text.is_empty() || chat.draft.photo.is_some() {
                    " ✎".fg(pal().amber)
                } else {
                    "".into()
                };
                let room = usize::from(title.width).saturating_sub(state.width());
                let mut name = Span::raw(cut(&chat.title, room));
                if waits {
                    name = name.bold()
                }
                f.render_widget(Line::from(vec![name, state]), title);
                f.render_widget(Line::from(stamp(chat)).right_aligned().fg(muted), time);
                f.render_widget(Line::from(badge).right_aligned(), counter);
                continue;
            }
            let [title, time] =
                Layout::horizontal([Constraint::Min(0), Constraint::Length(6)]).areas(top);
            let mut name: Vec<Span> = Vec::new();
            if let Some(mark) = &mark {
                name.extend([mark.clone(), " ".into()])
            }
            let room = usize::from(title.width).saturating_sub(if mark.is_some() { 3 } else { 1 });
            let title_text = Span::raw(cut(&chat.title, room));
            name.push(if waits { title_text.bold() } else { title_text });
            f.render_widget(Line::from(name), title);
            f.render_widget(Line::from(stamp(chat)).right_aligned().fg(muted), time);
            if item.height < 2 {
                continue;
            }
            let [preview, counter] =
                Layout::horizontal([Constraint::Min(0), Constraint::Length(badge.width() as u16)])
                    .areas(Rect::new(top.x, top.y + 1, top.width, 1));
            f.render_widget(badge, counter);
            f.render_widget(self.preview(chat, muted), preview);
        }
        if foot > 0 {
            let chat = &self.chats[folder.rows[folder.row]];
            let area = Rect::new(r.x, list.bottom(), r.width, foot);
            f.render_widget("─".repeat(area.width.into()).fg(pal().dim), row(area, 0));
            let area = pad(area, 1);
            let [title, time] =
                Layout::horizontal([Constraint::Min(0), Constraint::Length(6)]).areas(row(area, 1));
            let name = who(chat, title.width, pal().text, pal().dim);
            f.render_widget(Line::from(name), title);
            f.render_widget(Line::from(stamp(chat)).right_aligned().fg(pal().dim), time);
            let text = Rect::new(area.x, area.y + 2, area.width, foot - 2);
            let preview = Paragraph::new(self.preview(chat, pal().text));
            f.render_widget(preview.wrap(Wrap { trim: true }), text);
        }
    }

    /// Unread counter of a chat, or nothing. It is gray in muted chats.
    fn badge(&self, chat: &Chat) -> Span<'static> {
        let text = if chat.unread > 0 {
            format!(" {} ", chat.unread)
        } else if chat.info.marked {
            " ● ".into()
        } else {
            return Span::default();
        };
        if chat.level(&self.scopes) == Some(Level::Quiet) {
            text.fg(pal().dim)
        } else {
            text.fg(pal().base).bg(pal().blue).bold()
        }
    }

    /// What the list tells about a chat: typing, the draft or the last message.
    fn preview(&self, chat: &Chat, color: Color) -> Line<'static> {
        if self.typing.contains_key(&chat.peer.id) {
            return Line::from(t().typing.fg(pal().mint).italic());
        }
        let mut spans = Vec::new();
        if !chat.draft.text.is_empty() || chat.draft.photo.is_some() {
            spans.push(t().draft.fg(pal().amber));
            if chat.draft.photo.is_some() {
                spans.push("📎 ".fg(pal().amber))
            }
            spans.push(clean(&chat.draft.text).fg(color));
        } else if let Some(post) = &chat.last {
            if let Some(mark) = ticks(post, chat.private().then_some(chat.read_out)) {
                spans.extend([mark, " ".into()])
            }
            if post.out {
                spans.push(format!("{}  ", t().you).fg(pal().mint))
            }
            if post.forward.is_some() {
                spans.push("↪ ".fg(pal().amber))
            }
            spans.push(clean(&post.text).fg(color));
        }
        Line::from(spans)
    }

    /// All folders beside the list on wide screens, each with its key and counters.
    fn rail(&self, f: &mut Frame, r: Rect) {
        let loading = if self.more.is_some() { "…" } else { "" };
        let heading = format!("{}{loading}", t().sections);
        let focused = self.focus == Focus::Folders;
        let heading = if focused {
            heading.fg(pal().blue).bold()
        } else {
            heading.fg(pal().dim)
        };
        f.render_widget(heading, pad(row(r, 1), 2));
        let area = Rect::new(r.x, r.y + 3, r.width, r.height.saturating_sub(3));
        let rows = usize::from(area.height);
        // `None` is the line before the Telegram folders and before the built-in ones.
        let group = |i: usize| match self.folders[i].id {
            0 | ATTENTION => 0,
            1.. => 1,
            _ => 2,
        };
        let mut list = Vec::new();
        for i in 0..self.folders.len() {
            if i > 0 && group(i) != group(i - 1) {
                list.push(None)
            }
            list.push(Some(i))
        }
        if list.len() > rows {
            list.retain(Option::is_some)
        }
        let at = list.iter().position(|n| *n == Some(self.folder));
        let start = (at.unwrap_or(0).saturating_sub(rows / 2)).min(list.len().saturating_sub(rows));
        let keys = numbered(&self.filters);
        for (line, n) in area.rows().zip(list.into_iter().skip(start)) {
            let Some(n) = n else {
                f.render_widget("─".repeat(line.width.into()).fg(pal().out), line);
                continue;
            };
            let folder = &self.folders[n];
            if n == self.folder {
                fill(f, line, pal().active);
                f.render_widget("▎".fg(if focused { pal().blue } else { pal().dim }), line);
            }
            let counts = self.counts(folder.rows.iter().map(|&i| &self.chats[i]));
            // Muted chats are left to the folder window: here they would mark every folder.
            let loud = [Level::Mention, Level::Alert].into_iter();
            let counter: Line = (loud.filter(|&l| counts[l as usize] > 0))
                .map(|level| {
                    let (mark, color) = mark(level);
                    format!(" {mark}{}", counts[level as usize])
                        .fg(color)
                        .bold()
                })
                .collect();
            let [name, count] = Layout::horizontal([
                Constraint::Min(0),
                Constraint::Length(counter.width() as u16),
            ])
            .areas(pad(line, 1));
            let title = cut(&folder.title, usize::from(name.width).saturating_sub(2));
            let mut title = Span::raw(title);
            if folder.rows.is_empty() && n != self.folder {
                title = title.fg(pal().dim)
            }
            f.render_widget(Line::from(vec![key(&keys, folder.id), title]), name);
            f.render_widget(counter, count);
        }
    }

    /// Chats at each level, indexed by `Level`.
    fn counts<'a>(&self, chats: impl Iterator<Item = &'a Chat>) -> [usize; 3] {
        let mut counts = [0; 3];
        for level in chats.filter_map(|c| c.level(&self.scopes)) {
            counts[level as usize] += 1
        }
        counts
    }

    /// Counters of `chats` by level. Labels show when they fit in `width`.
    fn attention<'a>(&self, chats: impl Iterator<Item = &'a Chat>, width: u16) -> Line<'static> {
        let counts = self.counts(chats);
        let labels = [t().mentions_label, t().alerts_label, t().quiet_label];
        let parts = LEVELS.map(|level| {
            let (mark, color) = mark(level);
            (counts[level as usize], mark, labels[level as usize], color)
        });
        let line = |labels: bool| {
            let mut spans = Vec::new();
            for &(n, mark, label, color) in parts.iter().filter(|p| p.0 > 0) {
                if !spans.is_empty() {
                    spans.push(Span::raw(if labels { "  " } else { " " }))
                }
                spans.push(format!("{mark}{n}").fg(color).bold());
                if labels {
                    spans.push(format!(" {label}").fg(pal().dim))
                }
            }
            Line::from(spans)
        };
        let full = line(true);
        if full.width() <= usize::from(width) {
            full
        } else {
            line(false)
        }
    }

    fn thread(&mut self, f: &mut Frame, r: Rect) {
        let Some(i) = self.index() else {
            return center(f, r, t().select_chat);
        };
        let chat = &self.chats[i];
        let focused = matches!(self.focus, Focus::History | Focus::Write);
        let writing = self.focus == Focus::Write;
        let (lines, x, y) = draft_lines(&chat.draft, r.width - 10, writing);
        let rows = if writing {
            lines.len().min(4) as u16
        } else {
            1
        };
        let reply = chat.draft.reply.as_ref().filter(|_| r.height >= 10);
        // The path prompt shows in any height, the attached photo like the reply.
        let path = self.path.as_ref().filter(|_| writing);
        let photo = chat.draft.photo.as_ref().filter(|_| r.height >= 10);
        let [head, body, picking, replying, attached, input] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(0),
            Constraint::Length(u16::from(self.react.is_some())),
            Constraint::Length(u16::from(reply.is_some())),
            Constraint::Length(u16::from(path.is_some() || photo.is_some())),
            Constraint::Length(if r.height < 10 { 1 } else { rows + 2 }),
        ])
        .areas(r);
        if let Some((_, preview)) = reply {
            let label = vec![t().reply.fg(pal().blue), preview.as_str().fg(pal().dim)];
            f.render_widget(Line::from(label), pad(replying, 3));
        }
        if let Some(path) = path {
            let area = pad(attached, 3);
            let label = t().photo_path.fg(pal().blue);
            let [label_area, field] =
                Layout::horizontal([Constraint::Length(label.width() as u16), Constraint::Min(0)])
                    .areas(area);
            f.render_widget(label, label_area);
            one_line(f, field, path);
        } else if let Some(photo) = photo {
            f.render_widget(attachment(photo), pad(attached, 3));
        }
        if let Some(react) = &self.react {
            let remove = if picking.width >= 52 {
                t().remove_reaction
            } else {
                "✕"
            };
            let mut chips: Vec<_> = (REACTIONS.iter().chain([&remove]).enumerate())
                .map(|(k, label)| {
                    let chip = format!(" {label} ");
                    if k == react.choice {
                        chip.fg(pal().base).bg(pal().mint).bold()
                    } else {
                        chip.fg(pal().text)
                    }
                })
                .collect();
            let area = pad(picking, 3);
            let room = usize::from(area.width);
            let label = t().reaction.fg(pal().blue);
            let mut spans = Vec::new();
            if label.width() + chips.iter().map(Span::width).sum::<usize>() <= room {
                spans.push(label)
            }
            // A narrow pane scrolls the chips so the selected one stays visible.
            let mut first = 0;
            while first < react.choice
                && chips[first..=react.choice]
                    .iter()
                    .map(Span::width)
                    .sum::<usize>()
                    > room
            {
                first += 1
            }
            spans.extend(chips.drain(first..));
            f.render_widget(Line::from(spans), area);
        }
        let accent = if focused { pal().blue } else { pal().text };
        let mut title = who(chat, r.width.saturating_sub(4), accent, pal().amber);
        if chat.mentioned() {
            title.extend([
                "  ".into(),
                format!("@{}", chat.mentions).fg(pal().warning).bold(),
            ])
        }
        if !self.marked.is_empty() {
            let label = format!("  {}: {}", t().marked, self.marked.len());
            title.push(label.fg(pal().mint).bold())
        }
        if self.typing.contains_key(&chat.peer.id) {
            title.push(format!("  {}", t().typing).fg(pal().mint).italic())
        }
        f.render_widget(Line::from(title), pad(row(head, 1), 2));
        let read_out = chat.private().then_some(chat.read_out);
        let field = pad(input, 2).inner(Margin::new(0, if input.height > 2 { 1 } else { 0 }));
        // The recipient shows next to the text while writing, the row is blank padding otherwise.
        if input.height > 2 && writing {
            let area = pad(input, 3);
            let mut to = vec!["→ ".fg(pal().blue)];
            let room = area.width.saturating_sub(2);
            to.extend(who(chat, room, pal().text, pal().amber));
            f.render_widget(Line::from(to), row(area, 0));
        }
        fill(f, field, if writing { pal().active } else { pal().panel });
        f.render_widget(" ›".fg(pal().blue), field);
        let text = pad(field, 3);
        if !writing && chat.draft.text.is_empty() {
            f.render_widget(t().write_message.fg(pal().dim), text);
        } else {
            let offset = (y + 1).saturating_sub(usize::from(text.height));
            let visible = lines
                .into_iter()
                .skip(offset)
                .take(usize::from(text.height))
                .collect::<Vec<_>>();
            f.render_widget(Paragraph::new(visible), text);
            // The popup editor owns the cursor, its preview shows none.
            if writing && !self.editor && path.is_none() && !text.is_empty() {
                f.set_cursor_position((text.x + x, text.y + (y - offset) as u16))
            }
        }
        let Some(posts) = &self.posts else {
            return center(f, body, t().loading);
        };
        if posts.is_empty() {
            return center(f, body, t().first_message);
        }
        if body.is_empty() {
            return;
        }
        let body = pad(body, 1);
        let today = jiff::Zoned::now().date();
        let selected = self.selected;
        self.bottom = self.bottom.min(selected);
        let mut used = 0usize;
        let mut cards = Vec::new();
        for (idx, post) in posts.iter().enumerate().skip(self.bottom) {
            let reply = post.reply.map(|target| {
                let found = target.and_then(|id| posts.iter().find(|p| p.id == id));
                found.map_or_else(|| t().reply_to_message.into(), quote)
            });
            let marked = self.marked.contains_key(&post.id);
            let (msg, w, h) = bubble(post, reply, body.width, today, read_out, marked);
            cards.push((msg, w, h));
            used += usize::from(h) + 1;
            if idx == selected {
                let room = usize::from(body.height) + usize::from(Some(post.id) != self.unread_id);
                while used > room && self.bottom < selected {
                    used -= usize::from(cards.remove(0).2) + 1;
                    self.bottom += 1;
                }
            }
            if idx >= selected && used >= usize::from(body.height) {
                break;
            }
        }
        if focused {
            self.receipt = self.visible_receipt(self.bottom + cards.len());
        }
        self.visible = self.bottom..self.bottom + cards.len();
        let mut y = body.bottom();
        for (offset, (mut msg, w, h)) in cards.into_iter().enumerate() {
            if y <= body.y {
                break;
            }
            let idx = self.bottom + offset;
            let out = posts[idx].out;
            let divider = Some(posts[idx].id) == self.unread_id;
            let reserve = u16::from(divider && idx == selected && y - body.y > 1);
            let rows = h.min(y - body.y - reserve);
            y -= rows;
            let x = if out {
                body.right() - w - 1
            } else {
                body.x + 1
            };
            let rect = Rect::new(x, y, w, rows);
            fill(f, rect, if out { pal().out } else { pal().panel });
            let framed = posts[idx].forward.is_some() && rows >= 3;
            let overflow = if posts[idx].forward.is_some() && !framed {
                h.saturating_sub(rows + 2)
            } else {
                h - rows
            };
            if idx == selected {
                self.scroll = self.scroll.min(overflow);
                msg = msg.scroll((self.scroll, 0));
                if self.focus == Focus::History {
                    for line in rect.rows() {
                        f.render_widget(
                            if out { "▐" } else { "▌" }.fg(pal().blue),
                            Rect::new(if out { rect.right() } else { x - 1 }, line.y, 1, 1),
                        )
                    }
                }
            } else if rows < h {
                msg = msg.scroll((overflow, 0))
            }
            if framed {
                let border = Block::bordered()
                    .border_type(ratatui::widgets::BorderType::Rounded)
                    .border_style(pal().amber);
                f.render_widget(msg.block(border), rect);
            } else {
                f.render_widget(msg, pad(rect, 1));
            }
            if divider && y > body.y {
                let label = if body.width >= 20 {
                    t().unread_divider
                } else {
                    t().new_divider
                };
                let area = Rect::new(body.x, y - 1, body.width, 1);
                f.render_widget("─".repeat(body.width.into()).fg(pal().blue), area);
                f.render_widget(
                    Line::from(label)
                        .centered()
                        .bold()
                        .fg(pal().blue)
                        .bg(pal().base),
                    area,
                );
            }
            y = y.saturating_sub(1);
        }
    }
}

fn post_lines<'a>(post: &'a Post, lines: &mut Vec<Line<'a>>, width: u16, height: u16) {
    if let Some(label) = &post.forward {
        lines.push(Line::from(label.as_str()).fg(pal().amber).bold());
    }
    let caption: String = post.source.chars().filter(crate::printable).collect();
    if let Some(preview) = &post.preview {
        lines.extend(photo::lines(preview, width.min(photo::COLUMNS), height));
        // The picture replaces the media label in `text`, so only the caption follows.
        if !caption.is_empty() {
            lines.extend(post.format.lines(&post.source))
        }
    } else if let markdown::Format::Plain = post.format {
        lines.extend(markdown::lines(&post.text));
    } else {
        // Formatting covers the message itself, not the media label before it.
        let label = post.text.strip_suffix(&caption).unwrap_or_default();
        lines.extend(label.trim_end().lines().map(Line::from));
        lines.extend(post.format.lines(&post.source))
    }
    if !post.reactions.is_empty() {
        let spans = post
            .reactions
            .iter()
            .flat_map(|r| {
                let badge = format!(" {}\u{a0}{} ", r.emoji, r.count);
                let chip = if r.mine {
                    badge.fg(pal().base).bg(pal().mint).bold()
                } else {
                    badge.fg(pal().text).bg(pal().active)
                };
                [chip, " ".into()]
            })
            .collect::<Vec<_>>();
        lines.push(Line::from(spans));
    }
}

/// Sent ✓ or read ✓✓ mark for an outgoing message, given the peer's read boundary.
fn ticks(post: &Post, read_out: Option<i32>) -> Option<Span<'static>> {
    let max_id = read_out.filter(|_| post.out)?;
    Some(if post.id <= max_id {
        "✓✓".fg(pal().blue)
    } else {
        "✓".fg(pal().dim)
    })
}

fn bubble(
    post: &Post,
    reply: Option<String>,
    width: u16,
    today: jiff::civil::Date,
    read_out: Option<i32>,
    marked: bool,
) -> (Paragraph<'_>, u16, u16) {
    let stamp = date(post.date, today, t().long_date);
    let mut header = Vec::new();
    if marked {
        header.extend(["●".fg(pal().mint).bold(), " ".into()])
    }
    // Mentions and replies to the user stand out, unread ones the most.
    if post.unread_mention {
        header.extend(["@".fg(pal().base).bg(pal().warning).bold(), " ".into()])
    } else if post.mentioned {
        header.extend(["@".fg(pal().warning).bold(), " ".into()])
    }
    header.extend([
        post.sender
            .as_str()
            .bold()
            .fg(if post.out { pal().mint } else { pal().blue }),
        format!("  {stamp}").fg(pal().dim),
    ]);
    if let Some(mark) = ticks(post, read_out) {
        header.extend([" ".into(), mark])
    }
    let mut lines = vec![Line::from(header)];
    if let Some(reply) = reply {
        lines.push(Line::from(format!("↩ {reply}")).fg(pal().blue))
    }
    let max = (width.saturating_mul(4) / 5).clamp(10, 76).min(width - 4);
    post_lines(post, &mut lines, max, photo::ROWS);
    let w = lines
        .iter()
        .map(Line::width)
        .max()
        .unwrap_or(0)
        .min(max.into()) as u16;
    let msg = Paragraph::new(lines).wrap(Wrap { trim: false });
    let h = msg.line_count(w) as u16 + if post.forward.is_some() { 2 } else { 0 };
    (msg, w + 2, h)
}

const LEVELS: [Level; 3] = [Level::Mention, Level::Alert, Level::Quiet];

fn mark(level: Level) -> (&'static str, Color) {
    match level {
        Level::Mention => ("@", pal().warning),
        Level::Alert => ("!", pal().amber),
        Level::Quiet => ("●", pal().dim),
    }
}

/// The key 1-9 that opens the folder `id`, or blanks.
fn key(keys: &[i32], id: i32) -> Span<'static> {
    match keys.iter().position(|k| *k == id) {
        Some(n) => format!("{} ", n + 1).fg(pal().mint),
        None => "  ".into(),
    }
}

/// Two cells telling chats apart: initials on a color fixed by the chat id.
fn tag(chat: &Chat) -> Span<'static> {
    let words: Vec<&str> = (chat.title.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    let mut initials: String = match words[..] {
        [] => "?".into(),
        [word] => word.chars().take(2).collect(),
        [a, b, ..] => a.chars().take(1).chain(b.chars().take(1)).collect(),
    };
    initials = initials.to_uppercase();
    while Span::raw(initials.as_str()).width() > 2 {
        initials.pop();
    }
    let tags = pal().tags;
    let id = chat.peer.id.bot_api_dialog_id_unchecked().unsigned_abs();
    let color = tags[(id % tags.len() as u64) as usize];
    format!(
        "{initials:<0$}",
        initials.chars().count() + 2 - Span::raw(initials.as_str()).width()
    )
    .fg(pal().base)
    .bg(color)
    .bold()
}

fn kind(chat: &Chat) -> &'static str {
    match chat.info.kind {
        Kind::Group => t().group,
        Kind::Channel => t().channel,
        Kind::Bot => t().bot,
        Kind::Contact | Kind::Private => "",
    }
}

/// Tag, title and kind in `width`. A long title is cut, so the kind always shows.
fn who(chat: &Chat, width: u16, title: Color, kind_color: Color) -> Vec<Span<'static>> {
    let mut suffix = kind(chat).to_owned();
    if !suffix.is_empty() {
        suffix.insert_str(0, " · ")
    }
    let room = usize::from(width).saturating_sub(3 + Span::raw(suffix.as_str()).width());
    vec![
        tag(chat),
        " ".into(),
        cut(&chat.title, room).fg(title).bold(),
        suffix.fg(kind_color),
    ]
}

/// Byte range of the first word of `query` found in `text`, whatever the case.
fn matched(text: &str, query: &str) -> Option<std::ops::Range<usize>> {
    query.split_whitespace().find_map(|word| {
        let word = word.to_lowercase();
        text.char_indices().find_map(|(start, _)| {
            let mut rest = word.as_str();
            for (i, c) in text[start..].char_indices() {
                rest = rest.strip_prefix(c.to_lowercase().collect::<String>().as_str())?;
                if rest.is_empty() {
                    return Some(start..start + i + c.len_utf8());
                }
            }
            None
        })
    })
}

/// One line of `text` with the match highlighted near its start. Telegram also finds other
/// forms of a word, then the text shows from the beginning.
fn snippet(text: &str, query: &str) -> Vec<Span<'static>> {
    const BEFORE: usize = 12;
    let text = clean(text);
    let Some(found) = matched(&text, query) else {
        return vec![text.fg(pal().dim)];
    };
    let head = &text[..found.start];
    let from = (head.grapheme_indices(true).rev().nth(BEFORE)).map_or(0, |(i, _)| i);
    let dots = if from > 0 { "…" } else { "" };
    vec![
        format!("{dots}{}", &head[from..]).fg(pal().dim),
        text[found.clone()].to_owned().fg(pal().mint).bold(),
        text[found.end..].to_owned().fg(pal().dim),
    ]
}

/// `text` in at most `width` cells, with an ellipsis when cut.
fn cut(text: &str, width: usize) -> String {
    let text = clean(text);
    if Span::raw(text.as_str()).width() <= width {
        return text;
    }
    let mut out = String::new();
    let mut used = 1;
    for g in text.graphemes(true) {
        used += Span::raw(g).width();
        if used > width {
            break;
        }
        out.push_str(g);
    }
    if width > 0 {
        out.push('…')
    }
    out
}

/// The attached photo: its file name, then the folder dimmed.
fn attachment(photo: &crate::Attachment) -> Line<'_> {
    let path = photo.label();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let folder = path.parent().map(|p| format!("  {}", p.display()));
    Line::from(vec![
        t().attached.fg(pal().blue),
        clean(&name).fg(pal().text),
        clean(&folder.unwrap_or_default()).fg(pal().dim),
    ])
}

/// One-line input scrolled to keep the cursor in `field`, which gets the terminal cursor.
fn one_line(f: &mut Frame, field: Rect, draft: &Draft) {
    let mut start = draft.cursor;
    let mut x = 0;
    for (i, g) in draft.text[..draft.cursor].grapheme_indices(true).rev() {
        let width = Span::raw(g).width() as u16;
        if x + width >= field.width {
            break;
        }
        start = i;
        x += width;
    }
    f.render_widget(&draft.text[start..], field);
    f.set_cursor_position((field.x + x, field.y));
}

/// Rows of the draft wrapped at `width` and the cursor column and row.
fn draft_lines(draft: &Draft, width: u16, writing: bool) -> (Vec<Line<'_>>, u16, usize) {
    let mut rows = draft.rows(width);
    let (x, mut y) = draft.spot(&rows);
    // The empty row after a full last row is only for the cursor at the end while writing.
    if (!writing || draft.cursor < draft.text.len())
        && rows.len() > 1
        && rows[rows.len() - 2].end == draft.text.len()
    {
        rows.pop();
        y = y.min(rows.len() - 1);
    }
    let lines = rows
        .into_iter()
        .map(|r| Line::from(&draft.text[r]))
        .collect();
    (lines, x.min(usize::from(width.saturating_sub(1))) as u16, y)
}

#[cfg(test)]
mod screens;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Chat;
    use grammers_session::types::{PeerAuth, PeerId, PeerRef};
    use ratatui::backend::TestBackend;

    #[test]
    fn summary_markers_and_emphasis() {
        let sample = "[Риск] **Сервер** недоступен до __18:00__.\n[Важно] Сменить адрес.\n[Решение] Встреча в офисе.\n[Вопрос] Кто придёт?\n[Инфо] Фото в чате.";
        let mut terminal = Terminal::new(TestBackend::new(36, 16)).unwrap();
        terminal
            .draw(|f| summary(f, "Команда", summary_text(sample), "Esc назад", &mut 0))
            .unwrap();
        let cells = &terminal.backend().buffer().content;
        for (symbol, color) in [
            ("▲", pal().warning),
            ("◆", pal().amber),
            ("✓", pal().mint),
            ("?", pal().blue),
            ("•", pal().dim),
        ] {
            assert!(cells.iter().any(|c| c.symbol() == symbol
                && c.fg == color
                && c.modifier.contains(Modifier::BOLD)));
        }
        assert!(
            cells
                .iter()
                .any(|c| c.symbol() == "С" && c.modifier.contains(Modifier::BOLD))
        );
        assert!(
            cells
                .iter()
                .any(|c| c.symbol() == "8" && c.modifier.contains(Modifier::UNDERLINED))
        );
        assert!(!cells.iter().any(|c| matches!(c.symbol(), "*" | "_")));
    }

    #[test]
    fn summary_preserves_unmarked_and_unclosed_text() {
        let text =
            summary_text("Старый текст\n[Другое] Без изменений\n[Важно] **Незакрытый фрагмент");
        assert_eq!(text.lines[0].to_string(), "Старый текст");
        assert_eq!(text.lines[1].to_string(), "[Другое] Без изменений");
        assert!(
            text.lines
                .last()
                .unwrap()
                .to_string()
                .ends_with("**Незакрытый фрагмент")
        );
    }

    pub(super) fn post(sender: &str, text: &str) -> Post {
        Post {
            id: 1,
            reply: None,
            sender: sender.into(),
            text: text.into(),
            source: text.into(),
            out: sender == "Вы",
            date: jiff::Timestamp::now(),
            forward: None,
            reactions: Vec::new(),
            photo: None,
            preview: None,
            mentioned: false,
            unread_mention: false,
            fragile: false,
            format: Default::default(),
        }
    }

    pub(super) fn chat(id: i64, title: &str, kind: crate::folders::Kind, last: Post) -> Chat {
        Chat {
            info: crate::folders::Info {
                kind,
                pinned: false,
                saved: false,
                marked: false,
                archived: false,
                muted: false,
                scoped: false,
            },
            peer: PeerRef {
                id: PeerId::user(id).unwrap(),
                auth: PeerAuth::from_hash(0),
            },
            title: title.into(),
            read_until: 0,
            read_out: 0,
            bumped: 0,
            top: 1,
            unread: 0,
            last: Some(last),
            draft: Draft::default(),
            mentions: 0,
            mention_ids: Default::default(),
            read_ids: Default::default(),
            mentions_at: 0,
            archived_at: 0,
            opened: 0,
        }
    }

    fn fixture() -> App {
        let mut app = App::default();
        for (i, (title, text)) in [
            ("Анна Зорина", "Тогда до встречи!"),
            ("Скалолазание", "Кто идёт в субботу?"),
            ("Дима", "▧ Фото"),
            ("Книжный клуб", "Обсудим в четверг"),
            ("Избранное", "Список покупок"),
        ]
        .into_iter()
        .enumerate()
        {
            let kind = if i == 1 || i == 3 {
                crate::folders::Kind::Group
            } else {
                crate::folders::Kind::Private
            };
            app.chats
                .push(chat(i as i64 + 1, title, kind, post(title, text)))
        }
        app.chats[1].unread = 12;
        app.folders = crate::folders::build(&app.chats, &[], &app.scopes, None);
        app.posts = Some(vec![
            post("Анна", "Тогда до встречи!"),
            post("Вы", "Да, буду к семи. Захвачу камеру."),
            post(
                "Анна",
                "Поедем сегодня на набережную? Там открылась новая выставка.",
            ),
            post("Вы", "Привет!"),
        ]);
        app.focus = Focus::History;
        app
    }

    /// Whether drawing `app` leaves the terminal cursor visible.
    fn cursor_shown(app: &mut App) -> bool {
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        format!("{:?}", term.backend()).contains("cursor: true")
    }

    fn render(app: &mut App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        term.backend()
            .buffer()
            .content
            .chunks(w as usize)
            .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn layout_and_navigation() {
        let mut app = fixture();
        app.navigate(crate::K::Up);
        let wide = render(&mut app, 96, 22);

        assert!(
            wide.contains("Скалолазание")
                && wide.contains("Захвачу камеру")
                && wide.contains("Тогда до встречи")
        );
        let narrow = render(&mut app, 36, 14);

        assert!(!narrow.contains("Скалолазание") && narrow.contains("Тогда до встречи"));
        app.image = Some(image::DynamicImage::new_rgb8(3, 7));
        assert!(render(&mut app, 24, 5).contains("▀"));
    }

    #[test]
    fn long_text_and_draft() {
        let mut app = fixture();
        app.posts.as_mut().unwrap()[0].text = "строка\n".repeat(40) + "конец";
        app.scroll = 100;
        assert!(render(&mut app, 38, 15).contains("конец"));
        app.focus = Focus::Write;
        app.chats[0].draft.insert("Привет\nМир!");
        let screen = render(&mut app, 38, 15);
        assert!(screen.contains("Привет") && screen.contains("Мир!"));
        assert_eq!(draft_lines(&app.chats[0].draft, 6, true).1, 4);
    }

    #[test]
    fn telegram_photo_inline() {
        use grammers_client::{
            media::{Media, Photo},
            tl::types::{Photo as RawPhoto, PhotoCachedSize},
        };
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(30, 15)
            .write_to(&mut bytes, image::ImageFormat::Jpeg)
            .unwrap();
        let size = PhotoCachedSize {
            r#type: "s".into(),
            w: 30,
            h: 15,
            bytes: bytes.into_inner(),
        };
        let mut photo = Photo::from_raw(
            RawPhoto {
                id: 1,
                has_stickers: false,
                access_hash: 0,
                file_reference: vec![],
                date: 0,
                sizes: vec![size.into()],
                video_sizes: None,
                dc_id: 1,
            }
            .into(),
        );
        let mut app = fixture();
        let post = &mut app.posts.as_mut().unwrap()[0];
        post.preview = photo::preview(&Media::Photo(photo.clone())).map(Into::into);
        post.text = "▧ Фото  Подпись".into();
        post.source = "Подпись".into();
        let screen = render(&mut app, 90, 26);
        assert!(screen.contains("▀▀▀") && screen.contains("Подпись"));
        photo.raw.spoiler = true;
        assert!(photo::preview(&Media::Photo(photo)).is_none());
    }

    #[tokio::test]
    async fn forwarded_message_with_reactions() {
        use grammers_client::{
            message::Message,
            tl::{enums, types},
        };
        let mut app = fixture();
        let mut m = Message::from_raw_short_updates(
            &test_client(),
            types::UpdateShortSentMessage {
                out: true,
                id: 10,
                pts: 0,
                pts_count: 0,
                date: 0,
                media: None,
                entities: None,
                ttl_period: None,
            },
            "Начало в семь".into(),
            app.chats[0].peer,
        );
        let enums::Message::Message(raw) = &mut m.raw else {
            unreachable!()
        };
        raw.fwd_from = Some(
            types::MessageFwdHeader {
                imported: false,
                saved_out: false,
                from_id: None,
                from_name: Some("Аня".into()),
                date: 0,
                channel_post: None,
                post_author: None,
                saved_from_peer: None,
                saved_from_msg_id: None,
                saved_from_id: None,
                saved_from_name: None,
                saved_date: None,
                psa_type: None,
            }
            .into(),
        );
        raw.reactions = Some(
            types::MessageReactions {
                min: false,
                can_see_list: false,
                reactions_as_tags: false,
                results: vec![
                    types::ReactionCount {
                        chosen_order: Some(0),
                        reaction: types::ReactionEmoji {
                            emoticon: "🔥".into(),
                        }
                        .into(),
                        count: 12,
                    }
                    .into(),
                    types::ReactionCount {
                        chosen_order: None,
                        reaction: enums::Reaction::Paid,
                        count: 2,
                    }
                    .into(),
                ],
                recent_reactions: None,
                top_reactors: None,
            }
            .into(),
        );
        let post = Post::from(m.clone());
        assert_eq!(post.sender, "Вы");
        assert!(post.reactions[0].mine && !post.reactions[1].mine);
        app.posts = Some(vec![post]);
        let mut terminal = Terminal::new(TestBackend::new(52, 16)).unwrap();
        terminal.draw(|f| app.draw(f)).unwrap();
        let cells = &terminal.backend().buffer().content;
        assert!(
            cells
                .iter()
                .any(|c| c.symbol() == "╭" && c.fg == pal().amber)
        );
        assert!(
            cells
                .iter()
                .any(|c| c.symbol() == "🔥" && c.bg == pal().mint)
        );
        let screen = render(&mut app, 52, 16);
        for part in [
            "╭",
            "Переслано · Аня",
            "Начало в семь",
            "🔥",
            "12",
            "⭐",
            "╯",
        ] {
            assert!(screen.contains(part), "{part}")
        }
        let enums::Message::Message(raw) = &mut m.raw else {
            unreachable!()
        };
        let Some(enums::MessageFwdHeader::Header(header)) = &mut raw.fwd_from else {
            unreachable!()
        };
        app.scroll = 99;
        assert!(render(&mut app, 28, 12).contains("🔥"));
        header.from_name = None;
        assert_eq!(Post::from(m).forward.as_deref(), Some("↪ Переслано"));
    }

    #[tokio::test]
    async fn folder_picker_and_global_search() {
        use crate::K;
        let client = test_client();
        let mut app = fixture();
        app.chats[3].draft.insert("текст");
        app.key(&client, K::Char('f')).await.unwrap();
        let screen = render(&mut app, 90, 15);
        assert!(screen.contains("Непрочитанные") && screen.contains("FOLDERS"));
        for c in "грп".chars() {
            app.key(&client, K::Char(c)).await.unwrap()
        }
        app.key(&client, K::Enter).await.unwrap();
        assert_eq!(app.folders[app.folder].title, "Группы");
        assert_eq!(app.index(), Some(1));
        app.navigate(K::Down);
        assert_eq!(app.index(), Some(3));
        app.key(&client, K::Char(']')).await.unwrap();
        assert_eq!(app.folder, 0);
        app.key(&client, K::Char('[')).await.unwrap();
        assert_eq!(app.index(), Some(3));
        assert!(render(&mut app, 36, 12).contains("Черновик"));
        app.key(&client, K::Char('/')).await.unwrap();
        for c in "дима".chars() {
            app.key(&client, K::Char(c)).await.unwrap()
        }
        app.key(&client, K::Enter).await.unwrap();
        assert_eq!((app.folder, app.index()), (0, Some(2)));
    }

    #[test]
    fn telegram_filter_and_reload() {
        use crate::tl::types::{DialogFilter, TextWithEntities};
        let mut app = fixture();
        app.chats[3].info.archived = true;
        app.filters = vec![
            DialogFilter {
                contacts: false,
                non_contacts: false,
                groups: true,
                broadcasts: false,
                bots: false,
                exclude_muted: true,
                exclude_read: false,
                exclude_archived: true,
                title_noanimate: false,
                id: 9,
                title: TextWithEntities {
                    text: "Работа".into(),
                    entities: vec![],
                }
                .into(),
                emoticon: None,
                color: None,
                pinned_peers: vec![app.chats[2].peer.into()],
                include_peers: vec![app.chats[0].peer.into()],
                exclude_peers: vec![app.chats[1].peer.into()],
            }
            .into(),
        ];
        app.rebuild_folders(None);
        // Folder 1 is "Внимание".
        assert_eq!(app.folders[2].rows, vec![2, 0]);
        app.switch_folder(2);
        app.navigate(crate::K::Down);
        app.chats[0].draft.insert("сохранить");
        let mut chats = fixture().chats;
        chats.reverse();
        app.set_chats(chats);
        let i = app.index().unwrap();
        assert_eq!(i, 4);
        assert_eq!(app.chats[i].draft.text, "сохранить");
        assert_eq!(app.folders[app.folder].title, "Работа");
    }

    #[test]
    fn search_across_pages() {
        let mut app = fixture();
        app.picker.open(app.focus, false, &app.chats, &app.folders);
        app.focus = Focus::Search;
        app.picker.query.insert("Поток 123");
        let more: Vec<_> = (6..=125)
            .map(|id| {
                let mut chat = fixture().chats.pop().unwrap();
                chat.peer.id = PeerId::user(id).unwrap();
                chat.title = format!("Поток {id}");
                chat
            })
            .collect();
        app.chats.extend(more);
        app.update_folders();
        assert_eq!(app.folders[0].rows.len(), 125);
        assert_eq!(app.picker.current().unwrap().index, 122);
    }

    #[test]
    fn read_only_open_history_and_keep_chat_after_filter_change() {
        let mut app = fixture();
        app.chats[0].unread = 2;
        app.chats[0].top = 3;
        app.chats[0].info.marked = true;
        app.rebuild_folders(None);
        app.folder = app.folders.iter().position(|f| f.id == -1).unwrap();
        app.folders[app.folder].row = 0;
        app.apply_history(crate::Batch {
            posts: vec![
                Post {
                    id: 3,
                    ..post("Анна", "Три")
                },
                Post {
                    id: 2,
                    ..post("Вы", "Два")
                },
                post("Анна", "Один"),
            ],
            more: false,
            emoji: Default::default(),
        });
        app.focus = Focus::Chats;
        render(&mut app, 120, 30);
        assert!(app.receipt.is_none());
        app.focus = Focus::History;
        render(&mut app, 120, 30);
        let receipt = app.receipt.take().unwrap();
        assert_eq!(receipt.max_id, 3);
        assert_eq!(app.chats[0].unread, 2);
        app.confirm_read(receipt);
        assert_eq!(app.index(), Some(0));
        // The read chat stays in the folder while it is open.
        assert_eq!(app.folders[app.folder].id, -1);
        assert_eq!(app.folders[app.folder].rows, [0, 1]);
        assert!(!app.chats[0].unread());
        assert!(render(&mut app, 120, 30).contains("Непрочитанные"));
        assert!(app.receipt.is_none());
        // Moving on drops it, the next chat stays selected.
        let old = app.chat_position();
        app.focus = Focus::Chats;
        app.navigate(crate::K::Down);
        app.dirty = false;
        app.reopen(old);
        assert!(app.dirty);
        app.update_folders();
        assert_eq!(app.folders[app.folder].rows, [1]);
        assert_eq!(app.index(), Some(1));
        // The folder outlives its last unread chat until the user leaves.
        app.chats[1].unread = 0;
        app.update_folders();
        assert_eq!((app.folders[app.folder].id, app.index()), (-1, Some(1)));
        app.switch_folder(0);
        app.update_folders();
        assert!(app.folders.iter().all(|f| f.id != -1));
    }

    #[test]
    fn attention_folder_holds_waiting_chats() {
        use crate::{Live, folders::ATTENTION};
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        // Chat 1 is unread. A muted chat waits only when it has a mention.
        app.chats[2].unread = 5;
        app.chats[2].info.muted = true;
        app.chats[3].info.muted = true;
        app.live(mention(&app, 3, 20), now);
        app.update_folders();
        assert_eq!(app.folders[1].id, ATTENTION);
        assert_eq!(app.folders[1].rows, [3, 1]);
        // The open chat stays after its last mention is read, until the user moves on.
        app.switch_folder(1);
        app.folders[1].row = 0;
        app.focus = Focus::History;
        app.chats[3].unread = 0;
        app.dirty = false;
        let ids = vec![20];
        app.live(Live::Contents { channel: None, ids }, now);
        assert!(app.dirty && !app.chats[3].mentioned());
        app.update_folders();
        assert_eq!((app.folders[1].rows.len(), app.index()), (2, Some(3)));
        app.focus = Focus::Chats;
        app.navigate(crate::K::Down);
        app.update_folders();
        assert_eq!(app.folders[1].rows, [1]);
        // Muting all groups by default empties the folder, which keeps its place and key.
        app.switch_folder(0);
        app.chats[1].info.scoped = true;
        app.scopes.chats = true;
        app.update_folders();
        assert_eq!(app.folders[1].id, ATTENTION);
        assert!(app.folders[1].rows.is_empty());
        let screen = render(&mut app, 120, 30);
        assert!(screen.contains("2 Внимание"));
        // Muted chats are not counted beside the list, whatever the width.
        assert!(!screen.contains("●") && !render(&mut app, 96, 30).contains("●"));
    }

    #[test]
    fn own_unread_folder_replaces_the_built_in_one() {
        use crate::tl::types::{DialogFilterChatlist, TextWithEntities};
        let mut app = fixture();
        let unread = |app: &App| -> Vec<i32> {
            let same = app
                .folders
                .iter()
                .filter(|f| f.title.to_lowercase() == "непрочитанные");
            same.map(|f| f.id).collect()
        };
        assert_eq!(unread(&app), [-1]);
        app.filters = vec![
            DialogFilterChatlist {
                has_my_invites: false,
                title_noanimate: false,
                id: 5,
                title: TextWithEntities {
                    text: "непрочитанные".into(),
                    entities: vec![],
                }
                .into(),
                emoticon: None,
                color: None,
                pinned_peers: vec![],
                include_peers: vec![],
            }
            .into(),
        ];
        app.update_folders();
        assert_eq!(unread(&app), [5]);
    }

    #[test]
    fn quiet_chats_look_and_count_apart() {
        let mut app = fixture();
        app.focus = Focus::Chats;
        app.chats[1].mentions = 1;
        app.chats[2].unread = 34;
        app.chats[2].info.muted = true;
        app.chats[3].unread = 7;
        app.rebuild_folders(None);
        let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        let buffer = term.backend().buffer();
        let badge = |text: &str| {
            let cells = buffer.content.windows(text.len());
            let found = (cells.into_iter()).find(|w| {
                w.iter()
                    .map(|c| c.symbol())
                    .eq(text.split("").filter(|s| !s.is_empty()))
            });
            found.unwrap()[0].bg
        };
        assert_eq!(badge(" 12 "), super::pal().blue);
        assert_eq!(badge(" 34 "), super::pal().panel);
        assert_eq!(badge(" 7 "), super::pal().blue);
        // An unmuted chat with a mention counts once, as a mention.
        assert!(render(&mut app, 96, 30).contains("@1 упомин.  !1 со звуком"));
        // The folder column shows both, and no line above the list repeats them.
        let screen = render(&mut app, 120, 30);
        let all = screen.lines().find(|l| l.contains("1 Все чаты")).unwrap();
        assert!(all.contains("@1 !1") && !screen.contains("упомин."));
        app.picker.open(app.focus, true, &app.chats, &app.folders);
        app.focus = Focus::Search;
        let screen = render(&mut app, 120, 30);
        let line = |title: &str| screen.lines().find(|l| l.contains(title)).unwrap();
        assert!(line("Все чаты").contains(" @1 !1 ●1│"));
        assert!(line("Внимание").contains(" @1 !1   │"));
        assert!(line("Личные").contains("       ●1│"));
    }

    #[tokio::test]
    async fn archived_chats_stay_reachable() {
        use crate::{K, Live, folders::ARCHIVE};
        let client = test_client();
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        app.focus = Focus::Chats;
        let peer = app.chats[1].peer.id;
        app.live(Live::Archived(vec![(peer, true)]), now);
        assert_eq!(app.folders[0].rows, [0, 2, 3, 4]);
        // Only the archive and "Внимание" list it, not the unread or the group chats.
        let holds = |app: &App| -> Vec<i32> {
            let with = app.folders.iter().filter(|f| f.rows.contains(&1));
            with.map(|f| f.id).collect()
        };
        assert_eq!(holds(&app), [super::ATTENTION, ARCHIVE]);
        // Search finds it and opens it in the archive.
        app.key(&client, K::Char('/')).await.unwrap();
        assert_eq!(app.picker.hits.len(), 5);
        app.paste("скало");
        app.key(&client, K::Enter).await.unwrap();
        assert_eq!(app.folders[app.folder].id, ARCHIVE);
        assert_eq!(app.index(), Some(1));
        // So does `n`.
        app.key(&client, K::Char('1')).await.unwrap();
        app.key(&client, K::Char('n')).await.unwrap();
        assert_eq!(app.index(), Some(1));
        // Back from the archive, the open chat stays selected.
        app.live(Live::Archived(vec![(peer, false)]), now);
        assert_eq!((app.index(), app.folders[0].rows.len()), (Some(1), 5));
        assert_eq!(app.folders[app.folder].id, ARCHIVE);
        app.key(&client, K::Char('/')).await.unwrap();
        assert_eq!(app.picker.hits.len(), 5);
        app.key(&client, K::Esc).await.unwrap();
        // An open chat archived elsewhere stays in "Все чаты" until the user moves on.
        app.reveal(1);
        app.live(Live::Archived(vec![(peer, true)]), now);
        assert_eq!((app.folder, app.index()), (0, Some(1)));
        app.focus = Focus::Chats;
        app.navigate(K::Down);
        app.update_folders();
        assert_eq!(app.folders[0].rows, [0, 2, 3, 4]);
        // A chat archived while the search is open still opens as itself.
        app.key(&client, K::Char('/')).await.unwrap();
        app.paste("книж");
        let peer = app.chats[3].peer.id;
        app.live(Live::Archived(vec![(peer, true)]), now);
        app.key(&client, K::Enter).await.unwrap();
        assert_eq!(app.index(), Some(3));
        // A reload started before the move does not undo it, a later one does.
        app.since = app.bumps - 1;
        app.set_chats(fixture().chats);
        assert!(app.chats[3].info.archived && !app.chats[1].info.archived);
        app.since = app.bumps;
        app.set_chats(fixture().chats);
        assert!(!app.chats[3].info.archived);
        // With every chat archived the main folder is empty and nothing breaks.
        let all = app.chats.iter().map(|c| (c.peer.id, true)).collect();
        app.live(Live::Archived(all), now);
        app.switch_folder(0);
        app.update_folders();
        assert_eq!(app.index(), None);
        for key in ['l', 'j', 'U', 'M', 'i', 't', 'f'] {
            let key = app.normal_key(K::Char(key));
            app.key(&client, key).await.unwrap();
            for (w, h) in [(16, 5), (78, 5), (120, 5), (120, 30)] {
                render(&mut app, w, h);
            }
        }
        app.key(&client, K::Esc).await.unwrap();
        app.key(&client, K::Char('n')).await.unwrap();
        assert_eq!(app.index(), Some(1));
        let peer = app.chats[1].peer.id;
        app.live(Live::Archived(vec![(peer, false)]), now);
        assert_eq!(app.index(), Some(1));
    }

    #[test]
    fn shorter_reload_keeps_the_last_chat_and_drafts() {
        let mut app = fixture();
        app.folders[0].row = 4;
        app.chats[1].draft.insert("черновик");
        let mut chats = fixture().chats;
        chats.drain(0..4);
        app.set_chats(chats);
        assert_eq!(app.chats[app.index().unwrap()].title, "Избранное");
        assert_eq!(app.chats.len(), 2);
        // The chat gone from Telegram keeps its draft, but neither its message nor counters.
        let gone = &app.chats[1];
        assert!(gone.title == "Скалолазание" && gone.last.is_none() && !gone.unread());
        render(&mut app, 120, 30);
        // A message that came during the reload stays, and the list is read again.
        app.stale = false;
        app.live(incoming(&app, 1, 9), tokio::time::Instant::now());
        app.set_chats(fixture().chats.drain(4..).collect());
        assert!(app.stale && app.chats[1].last.is_some());
        app.set_chats(fixture().chats);
        assert_eq!(app.chats[1].draft.text, "черновик");
        assert_eq!(app.chats[app.index().unwrap()].title, "Избранное");
    }

    #[test]
    fn folder_titles_fit_a_narrow_picker() {
        let mut app = fixture();
        app.chats[0].mentions = 1;
        app.chats[2].unread = 1;
        app.chats[2].info.muted = true;
        app.rebuild_folders(None);
        app.picker
            .open(Focus::Chats, true, &app.chats, &app.folders);
        app.focus = Focus::Search;
        assert!(render(&mut app, 16, 20).contains("Все чаты"));
        assert!(render(&mut app, 40, 20).contains("@1 !1 ●1"));
    }

    #[tokio::test]
    async fn digits_open_fixed_folders() {
        use crate::K;
        let client = test_client();
        let mut app = fixture();
        app.key(&client, K::Char('4')).await.unwrap();
        assert_eq!(app.folders[app.folder].title, "Группы");
        assert!(app.focus == Focus::Chats);
        // Reading everything empties "Внимание", the digits stay.
        app.chats[1].unread = 0;
        app.update_folders();
        app.key(&client, K::Char('3')).await.unwrap();
        assert_eq!(app.folders[app.folder].title, "Личные");
        app.key(&client, K::Char('9')).await.unwrap();
        assert!(app.status.contains("пуст"));
        assert_eq!(app.folders[app.folder].title, "Личные");
        app.key(&client, K::Char('2')).await.unwrap();
        assert_eq!(app.folders[app.folder].title, "Внимание");
        assert_eq!(app.index(), None);
        assert!(render(&mut app, 120, 30).contains("2 Внимание"));
        app.key(&client, K::Char('3')).await.unwrap();
        // The folder column shows the same digits, and only when there is room.
        app.status.clear();
        let screen = render(&mut app, 120, 30);
        assert!(screen.contains("▎3 Личные") && screen.contains(" 4 Группы"));
        assert!(!screen.contains("f Личные") && !screen.contains("f папки"));
        let narrow = render(&mut app, 119, 30);
        assert!(!narrow.contains("4 Группы"));
        assert!(narrow.contains("f Личные") && narrow.contains("f папки"));
        app.focus = Focus::Write;
        app.key(&client, K::Char('4')).await.unwrap();
        assert_eq!(app.folders[app.folder].title, "Личные");
    }

    #[tokio::test]
    async fn arrows_walk_the_folder_column() {
        use crate::K;
        let client = test_client();
        let mut app = fixture();
        app.focus = Focus::Chats;
        let title = |app: &App| app.folders[app.folder].title.clone();
        assert!(render(&mut app, 140, 30).contains("h папки"));
        app.key(&client, K::Left).await.unwrap();
        assert!(app.focus == Focus::Folders);
        assert!(render(&mut app, 140, 30).contains(" FOLDERS "));
        // Up from the first folder wraps to the last one, whose chats show at once.
        app.key(&client, K::Up).await.unwrap();
        assert_eq!(app.folder, app.folders.len() - 1);
        assert!(app.focus == Focus::Folders);
        // Keys for a chat do not act from here.
        app.key(&client, K::Char('i')).await.unwrap();
        assert!(app.focus == Focus::Folders);
        app.key(&client, K::Right).await.unwrap();
        assert!(app.focus == Focus::Chats && app.folder == app.folders.len() - 1);
        // Esc brings back the folder that was open before.
        let before = title(&app);
        app.key(&client, K::Left).await.unwrap();
        app.key(&client, K::Down).await.unwrap();
        assert_eq!(app.folder, 0);
        app.key(&client, K::Down).await.unwrap();
        app.update_folders();
        app.key(&client, K::Esc).await.unwrap();
        assert!(app.focus == Focus::Chats && title(&app) == before);
        // The column went away with the wide window, `h` opens the folder window instead.
        app.key(&client, K::Left).await.unwrap();
        assert!(!render(&mut app, 119, 30).contains(" FOLDERS "));
        assert!(app.focus == Focus::Chats);
        app.key(&client, K::Left).await.unwrap();
        assert!(app.focus == Focus::Search && app.picker.folders);
        app.key(&client, K::Esc).await.unwrap();
        assert!(app.focus == Focus::Chats);
    }

    #[tokio::test]
    async fn one_line_list_is_remembered() {
        use crate::K;
        let client = test_client();
        let mut app = fixture();
        app.focus = Focus::Chats;
        let file = std::env::temp_dir().join(format!("tgtui-dense-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        app.dense_file = Some(file.clone());
        let two = render(&mut app, 80, 24);
        assert!(two.contains("Кто идёт"));
        let key = app.normal_key(K::Char('е'));
        app.key(&client, key).await.unwrap();
        assert!(app.dense && file.exists());
        app.chats[2].draft.insert("черновик");
        let one = render(&mut app, 80, 24);
        let rows: Vec<_> = one.lines().skip(3).take(5).collect();
        for (row, chat) in rows.iter().zip(&app.chats) {
            assert!(row.contains(&chat.title), "{row}")
        }
        assert!(rows[1].contains("! Скалолазание") && rows[1].contains(" 12 "));
        assert!(rows[2].contains("Дима ✎"));
        // Only the selected chat shows its last message.
        assert!(one.contains("Тогда до встречи!") && !one.contains("Кто идёт"));
        for (w, h) in [(16, 5), (28, 14), (80, 13), (200, 60)] {
            render(&mut app, w, h);
        }
        app.key(&client, K::Char('t')).await.unwrap();
        assert!(!app.dense && !file.exists());
        // A choice that cannot be saved is not applied.
        app.dense_file = Some(file.join("missing"));
        assert!(app.key(&client, K::Char('t')).await.is_err() && !app.dense);
    }

    #[tokio::test]
    async fn next_waiting_chat_visits_mentions_then_alerts() {
        use crate::K;
        let client = test_client();
        let mut app = fixture();
        app.chats[1].unread = 1;
        app.chats[2].unread = 1;
        app.chats[3].unread = 1;
        app.chats[3].info.muted = true;
        app.chats[4].mentions = 1;
        app.rebuild_folders(None);
        // Reading never clears the mention, so its chat comes back only after the others.
        for next in [4, 1, 2, 4] {
            let key = app.normal_key(K::Char('т'));
            app.key(&client, key).await.unwrap();
            assert!(app.index() == Some(next) && app.focus == Focus::History);
            app.chats[next].unread = 0;
        }
        // Only the open chat waits: nothing to go to.
        app.key(&client, K::Char('n')).await.unwrap();
        assert_eq!(app.index(), Some(4));
        assert_eq!(app.status, "Других чатов с @ или ! нет");
        // A new message puts a visited chat ahead of the ones already left.
        app.chats[1].unread = 1;
        app.live(incoming(&app, 2, 5), tokio::time::Instant::now());
        app.key(&client, K::Char('n')).await.unwrap();
        assert_eq!(app.index(), Some(2));
        // Typing keeps the letter.
        app.focus = Focus::Write;
        app.key(&client, K::Char('n')).await.unwrap();
        assert!(app.index() == Some(2) && app.chats[2].draft.text == "n");
    }

    #[tokio::test]
    async fn chat_marks_change_from_the_list() {
        use crate::{K, Live};
        let mut app = fixture();
        assert_eq!(app.normal_key(K::Char('Г')), K::Char('U'));
        assert_eq!(app.normal_key(K::Char('Ь')), K::Char('M'));
        app.focus = Focus::Chats;
        // Reading a whole chat covers its newest message and its manual mark.
        app.chats[1].top = 40;
        app.chats[1].info.marked = true;
        let receipt = app.whole_receipt(1);
        assert_eq!(
            (receipt.max_id, receipt.remaining, receipt.marked),
            (40, 0, true)
        );
        app.confirm_read(receipt);
        assert!(!app.chats[1].unread() && app.chats[1].read_until == 40);
        // A mark alone moves no read boundary.
        app.chats[1].info.marked = true;
        assert_eq!(app.whole_receipt(1).max_id, 0);
        // The mark follows other devices and puts the chat among the waiting ones.
        let peer = app.chats[2].peer.id;
        let now = tokio::time::Instant::now();
        app.dirty = false;
        app.live(Live::Marked { peer, unread: true }, now);
        assert!(app.dirty && app.chats[2].unread() && app.chats[2].alert(&app.scopes));
        app.live(
            Live::Marked {
                peer,
                unread: false,
            },
            now,
        );
        assert!(!app.chats[2].unread());
        // A failure names itself and reloads the list, which may have changed anyway.
        assert!(!app.stale);
        let failed = app.chat_changed::<()>(Err("сеть".into())).unwrap_err();
        assert_eq!(failed.to_string(), "Не удалось изменить чат · сеть");
        assert!(app.stale);
        // While the first load goes on, `n` does not claim there is nothing.
        app.chats[1].info.marked = false;
        app.more = Some(tokio::spawn(std::future::pending()));
        app.key(&test_client(), K::Char('n')).await.unwrap();
        assert!(app.status.contains("ещё загружается"));
        app.replace = true;
        app.key(&test_client(), K::Char('n')).await.unwrap();
        assert_eq!(app.status, "Других чатов с @ или ! нет");
    }

    #[tokio::test]
    async fn quick_search_starts_from_recent_chats() {
        use crate::K;
        let client = test_client();
        let mut app = fixture();
        // Without a previous chat the first hit is selected.
        app.key(&client, K::Char('/')).await.unwrap();
        assert_eq!(app.picker.selected, 0);
        app.key(&client, K::Esc).await.unwrap();
        app.open_chat(3);
        // Enter right away switches between the last two chats.
        for (from, to) in [(3, 0), (0, 3), (3, 0)] {
            assert_eq!(app.index(), Some(from));
            app.key(&client, K::Char('/')).await.unwrap();
            assert_eq!(app.picker.hits[0].index, from);
            app.key(&client, K::Enter).await.unwrap();
            assert_eq!(app.index(), Some(to));
        }
        // The order survives a reload, the rest follow the list.
        let mut chats = fixture().chats;
        chats.reverse();
        app.set_chats(chats);
        app.key(&client, K::Char('/')).await.unwrap();
        let titles: Vec<_> = (app.picker.hits.iter())
            .map(|h| app.chats[h.index].title.as_str())
            .collect();
        assert_eq!(
            titles,
            [
                "Анна Зорина",
                "Книжный клуб",
                "Избранное",
                "Дима",
                "Скалолазание"
            ]
        );
        // A better match beats a recent chat.
        app.paste("дим");
        assert_eq!(app.chats[app.picker.current().unwrap().index].title, "Дима");
    }

    #[tokio::test]
    async fn unread_boundary_skips_sent_and_deleted() {
        use crate::{Batch, K};
        let mut app = fixture();
        app.chats[0].unread = 2;
        app.chats[0].read_until = 20;
        let mut posts = app.posts.take().unwrap();
        for (p, id) in posts.iter_mut().zip([34, 31, 27, 23]) {
            p.id = id
        }
        posts.push(Post {
            id: 20,
            ..post("Анна", "Старое")
        });
        app.apply_history(Batch {
            posts,
            more: false,
            emoji: Default::default(),
        });
        assert_eq!(app.selected, 2);
        let screen = render(&mut app, 56, 23);
        assert!(screen.find("Привет!").unwrap() < screen.find("Непрочитанные").unwrap());
        assert!(screen.find("Непрочитанные").unwrap() < screen.find("Поедем").unwrap());
        app.navigate(K::End);
        assert_eq!(app.selected, 0);
        app.key(&test_client(), K::Char('u')).await.unwrap();
        assert_eq!(app.selected, 2);
        assert!(render(&mut app, 30, 12).contains("Непрочитанные"));
    }

    #[test]
    fn older_unread_page_keeps_position() {
        use crate::{Batch, K, Load};
        let mut app = fixture();
        app.chats[0].unread = 75;
        app.chats[0].read_until = 100;
        let page = |range: std::ops::RangeInclusive<i32>| {
            range
                .rev()
                .map(|id| Post {
                    id,
                    ..post("Анна", &format!("Текст {id}"))
                })
                .collect()
        };
        app.apply_history(Batch {
            posts: page(101..=150),
            more: true,
            emoji: Default::default(),
        });
        assert!(app.load == Load::After(150));
        assert_eq!(app.selected, 49);
        let screen = render(&mut app, 40, 15);
        assert!(screen.contains("Непрочитанные") && screen.contains("Текст 101"));
        let receipt = app.receipt.take().unwrap();
        let through = receipt.max_id;
        assert!((101..150).contains(&through));
        app.confirm_read(receipt);
        assert_eq!(app.chats[0].unread, 175 - through);
        app.selected = 0;
        app.apply_history(Batch {
            posts: page(151..=175),
            more: false,
            emoji: Default::default(),
        });
        let posts = app.posts.as_ref().unwrap();
        assert_eq!(posts[app.selected].id, 150);
        app.navigate(K::Down);
        assert_eq!(app.posts.as_ref().unwrap()[app.selected].id, 151);
        assert_eq!(app.unread_id, Some(101));
        assert!(app.load == Load::Latest);
    }

    fn test_client() -> crate::Client {
        use crate::{Client, SenderPool};
        let pool = SenderPool::new(
            std::sync::Arc::new(grammers_session::storages::MemorySession::default()),
            1,
        );
        Client::new(pool.handle)
    }

    #[tokio::test]
    async fn normal_and_insert() {
        use crate::K;
        let client = test_client();
        let mut app = fixture();
        for c in "ggi".chars() {
            let key = app.normal_key(K::Char(c));
            app.key(&client, key).await.unwrap();
        }
        assert_eq!(app.selected, 3);
        assert!(render(&mut app, 80, 24).contains("INSERT"));
        for c in "jk/ий".chars() {
            let key = app.normal_key(K::Char(c));
            app.key(&client, key).await.unwrap();
        }
        assert_eq!(app.chats[0].draft.text, "jk/ий");
        app.key(&client, K::Esc).await.unwrap();
        assert!(render(&mut app, 80, 24).contains("NORMAL"));
        app.key(&client, K::Char('/')).await.unwrap();
        assert!(render(&mut app, 80, 24).contains("SEARCH"));
    }

    /// Writes a `w`×`h` PNG into a fresh directory for one test.
    fn png(test: &str, w: u32, h: u32) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("tgtui-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("кот.png");
        image::RgbImage::new(w, h).save(&path).unwrap();
        path
    }

    #[test]
    fn clipboard_photo_keeps_caption_and_survives_invalid_paste() {
        use crate::{K, PASTE, clipboard::Content, ctrl_key};
        for c in ['v', 'м'] {
            assert_eq!(ctrl_key(Focus::Write, K::Char(c)), PASTE);
        }
        let path = png("clipboard", 4, 4);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let mut draft = Draft::default();
        draft.insert("Фото");
        draft.paste_content(Content::Photo(bytes)).unwrap();
        draft
            .paste_content(Content::Text("\r\nтест".into()))
            .unwrap();
        assert!(draft.paste_content(Content::Photo(vec![0])).is_err());
        assert_eq!(draft.text, "Фото\nтест");
        assert_eq!(
            draft.photo.unwrap().label(),
            std::path::Path::new("clipboard.png")
        );
    }

    #[test]
    fn photo_files_and_paths() {
        use crate::{photo_file, photo_path};
        let path = png("photo-files", 4, 3);
        let dir = path.parent().unwrap();
        assert!(photo_file(&path).unwrap().starts_with(b"\x89PNG"));
        let error = |p: &std::path::Path| photo_file(p).unwrap_err().to_string();
        assert_eq!(error(dir), t().not_a_file);
        assert!(error(&dir.join("нет.png")).starts_with(t().photo_unreadable));
        std::fs::write(dir.join("a.gif"), b"GIF89a").unwrap();
        assert_eq!(error(&dir.join("a.gif")), t().photo_format);
        image::RgbImage::new(41, 2)
            .save(dir.join("long.png"))
            .unwrap();
        assert_eq!(error(&dir.join("long.png")), t().photo_shape);
        let name = path.to_str().unwrap();
        for typed in [
            name.to_string(),
            format!("  '{name}' "),
            format!("\"{name}\""),
        ] {
            assert_eq!(photo_path(&typed).as_deref(), Some(path.as_path()));
        }
        assert_eq!(photo_path(" '' "), None);
        let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(photo_path("~/a.jpg"), Some(home.join("a.jpg")));
        assert!(photo_path("a.jpg").unwrap().is_absolute());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn photo_prompt_attach_detach_and_failed_send() {
        use crate::{ATTACH, K, SEND, ctrl_key};
        assert!(ctrl_key(Focus::Write, K::Char('o')) == ATTACH);
        assert!(ctrl_key(Focus::Write, K::Char('щ')) == ATTACH);
        assert!(ctrl_key(Focus::History, K::Char('o')) == K::Null);
        let client = test_client();
        let mut app = fixture();
        let path = png("photo-prompt", 4, 3);
        let dir = path.parent().unwrap().to_owned();
        std::fs::write(dir.join("notes.txt"), "текст").unwrap();
        app.key(&client, K::Char('i')).await.unwrap();
        app.key(&client, ATTACH).await.unwrap();
        let screen = render(&mut app, 80, 24);
        assert!(screen.contains("Путь к фото:") && screen.contains("пустой снимает"));
        // Pasted text goes to the path, a rejected file keeps the prompt open.
        app.paste(dir.join("notes.txt").to_str().unwrap());
        let sent = app.key(&client, K::Enter).await;
        assert_eq!(sent.unwrap_err().to_string(), t().photo_format);
        assert!(app.path.is_some() && app.chats[0].draft.photo.is_none());
        assert_eq!(app.chats[0].draft.text, "");
        // Esc cancels the prompt, F2 there sends nothing.
        app.key(&client, SEND).await.unwrap();
        app.key(&client, K::Esc).await.unwrap();
        assert!(app.path.is_none() && app.focus == Focus::Write);
        app.key(&client, ATTACH).await.unwrap();
        app.paste(&format!("'{}'", path.display()));
        app.key(&client, K::Enter).await.unwrap();
        assert_eq!(app.chats[0].draft.photo.as_ref().unwrap().label(), path);
        assert!(app.path.is_none());
        let screen = render(&mut app, 100, 24);
        assert!(screen.contains("Фото · кот.png") && screen.contains("Ctrl+O"));
        assert!(screen.contains("Черновик  📎"));
        assert!(app.chats[1..].iter().all(|c| c.draft.photo.is_none()));
        // A caption over 1024 characters stops before any upload.
        app.paste(&"ж".repeat(1025));
        let sent = app.key(&client, SEND).await;
        assert_eq!(sent.unwrap_err().to_string(), t().caption_too_long);
        app.chats[0].draft = crate::Draft {
            photo: Some(crate::Attachment::File(path.clone())),
            reply: Some((2, "Анна: …".into())),
            ..Default::default()
        };
        // Without a connection the upload fails and the photo and reply stay, no caption needed.
        let sent =
            tokio::time::timeout(std::time::Duration::from_secs(2), app.key(&client, SEND)).await;
        assert!(!matches!(sent, Ok(Ok(()))));
        assert_eq!(app.chats[0].draft.photo.as_ref().unwrap().label(), path);
        assert_eq!(app.chats[0].draft.reply.as_ref().map(|r| r.0), Some(2));
        // The prompt reopens with the path, an emptied path detaches the photo.
        app.focus = Focus::Write;
        app.key(&client, ATTACH).await.unwrap();
        assert_eq!(app.path.as_ref().unwrap().text, path.to_str().unwrap());
        for _ in path.to_str().unwrap().chars() {
            app.key(&client, K::Backspace).await.unwrap();
        }
        app.key(&client, K::Enter).await.unwrap();
        assert!(app.chats[0].draft.photo.is_none() && app.path.is_none());
        // A prompt left open does not follow into another INSERT.
        app.key(&client, ATTACH).await.unwrap();
        app.focus = Focus::History;
        app.key(&client, K::Char('i')).await.unwrap();
        assert!(app.path.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn reply_draft_cancel_send_and_context() {
        use crate::{K, UNREPLY};
        let client = test_client();
        let mut app = fixture();
        for (i, post) in app.posts.as_mut().unwrap().iter_mut().enumerate() {
            post.id = 4 - i as i32
        }
        app.selected = 2;
        let key = app.normal_key(K::Char('К'));
        app.key(&client, key).await.unwrap();
        assert!(app.focus == Focus::Write);
        let quote = "Анна: Поедем сегодня на набережную? Там открыл…";
        assert_eq!(app.chats[0].draft.reply, Some((2, quote.into())));
        app.key(&client, K::Char('Д')).await.unwrap();
        let screen = render(&mut app, 80, 24);
        assert!(screen.contains("↩ Ответ · Анна: Поедем") && screen.contains("Ctrl+X"));
        app.key(&client, UNREPLY).await.unwrap();
        assert_eq!(app.chats[0].draft.reply, None);
        assert_eq!(app.chats[0].draft.text, "Д");
        app.key(&client, K::Esc).await.unwrap();
        app.key(&client, K::Char('R')).await.unwrap();
        // Without a connection the send fails and keeps both the text and the target.
        let sent =
            tokio::time::timeout(std::time::Duration::from_secs(2), app.key(&client, K::F(2)))
                .await;
        assert!(!matches!(sent, Ok(Ok(()))));
        assert_eq!(app.chats[0].draft.text, "Д");
        assert_eq!(app.chats[0].draft.reply.as_ref().map(|r| r.0), Some(2));

        app.focus = Focus::History;
        app.selected = 0;
        let posts = app.posts.as_mut().unwrap();
        posts[0].reply = Some(Some(2));
        posts[1].reply = Some(Some(99));
        let screen = render(&mut app, 96, 30);
        assert!(screen.contains("↩ Анна: Поедем") && screen.contains("↩ Ответ на сообщение"));
    }

    #[tokio::test]
    async fn popup_editor_newlines_send_and_collapse() {
        use crate::{EDITOR, K};
        let client = test_client();
        let mut app = fixture();
        app.posts.as_mut().unwrap()[0].id = 7;
        app.selected = 0;
        app.key(&client, K::Char('R')).await.unwrap();
        app.key(&client, EDITOR).await.unwrap();
        for key in [K::Char('Д'), K::Char('а'), K::Enter, K::Char('н')] {
            app.key(&client, key).await.unwrap();
        }
        assert_eq!(app.chats[0].draft.text, "Да\nн");
        let screen = render(&mut app, 80, 24);
        assert!(screen.contains("Редактор") && screen.contains("4/4096"));
        assert!(screen.contains("↩ Ответ") && screen.contains("F2 отправить"));
        // Without a connection F2 fails visibly and keeps the editor, text and target.
        let sent =
            tokio::time::timeout(std::time::Duration::from_secs(2), app.key(&client, K::F(2)))
                .await;
        assert!(!matches!(sent, Ok(Ok(()))));
        assert!(app.editor && app.focus == Focus::Write);
        assert_eq!(app.chats[0].draft.text, "Да\nн");
        assert_eq!(app.chats[0].draft.reply.as_ref().map(|r| r.0), Some(7));
        app.key(&client, K::Esc).await.unwrap();
        assert!(!app.editor && app.focus == Focus::Write);
        assert_eq!(app.chats[0].draft.text, "Да\nн");
        assert!(render(&mut app, 80, 24).contains("Ctrl+E редактор"));
        assert!(render(&mut app, 80, 24).contains("Ctrl+O фото"));
        app.key(&client, EDITOR).await.unwrap();
        app.key(&client, EDITOR).await.unwrap();
        assert!(!app.editor);
        app.key(&client, K::Esc).await.unwrap();
        assert!(app.focus == Focus::History);
        assert_eq!(app.chats[0].draft.reply.as_ref().map(|r| r.0), Some(7));
    }

    #[tokio::test]
    async fn plain_enter_never_sends() {
        use crate::{EDITOR, K, SEND, ctrl_key};
        let client = test_client();
        let mut app = fixture();
        app.posts.as_mut().unwrap()[0].id = 7;
        app.selected = 0;
        app.key(&client, K::Char('R')).await.unwrap();
        // Enter touches no network, so it finishes at once in INSERT and in the editor.
        for key in [K::Char('а'), K::Enter, K::Enter, K::Char('б')] {
            let key = app.normal_key(key);
            let done =
                tokio::time::timeout(std::time::Duration::from_secs(1), app.key(&client, key));
            done.await.unwrap().unwrap();
        }
        assert_eq!(app.chats[0].draft.text, "а\n\nб");
        assert!(app.focus == Focus::Write && !app.editor && app.status.is_empty());
        assert!(render(&mut app, 80, 24).contains("Enter строка"));
        app.key(&client, EDITOR).await.unwrap();
        app.chats[0].draft.cursor = 0;
        app.key(&client, K::Enter).await.unwrap();
        assert_eq!(app.chats[0].draft.text, "\nа\n\nб");
        assert!(app.editor && app.focus == Focus::Write);
        assert_eq!(app.chats[0].draft.reply.as_ref().map(|r| r.0), Some(7));
        // Ctrl+Enter and F2 send in INSERT, Ctrl+Enter elsewhere stays Enter.
        assert!(ctrl_key(Focus::Write, K::Enter) == SEND && SEND == K::F(2));
        for focus in [Focus::Chats, Focus::History, Focus::Search] {
            assert!(ctrl_key(focus, K::Enter) == K::Enter);
        }
        assert!(ctrl_key(Focus::Write, K::Char('e')) == EDITOR);
        assert!(ctrl_key(Focus::Write, K::Char('j')) == K::Null);
        // Russian layout: Ctrl+т/о/з/л move in search, Ctrl+з opens it.
        for key in ['n', 'j', 'т', 'о'] {
            assert!(ctrl_key(Focus::Search, K::Char(key)) == K::Down);
        }
        for key in ['p', 'k', 'з', 'л'] {
            assert!(ctrl_key(Focus::Search, K::Char(key)) == K::Up);
        }
        for focus in [Focus::Chats, Focus::History] {
            assert!(ctrl_key(focus, K::Char('p')) == K::Char('/'));
            assert!(ctrl_key(focus, K::Char('з')) == K::Char('/'));
        }
        assert!(ctrl_key(Focus::Write, K::Char('з')) == K::Null);
        // Ctrl+C quits on both layouts, plain c and с do not.
        use crossterm::event::{KeyEvent, KeyModifiers as Mod};
        let quits = |key, mods| crate::ctrl_c(&KeyEvent::new(K::Char(key), mods));
        for key in ['c', 'с'] {
            assert!(quits(key, Mod::CONTROL) && !quits(key, Mod::NONE));
        }
        // Inline F2 sends: without a connection it fails and keeps the text and target.
        app.key(&client, EDITOR).await.unwrap();
        let sent =
            tokio::time::timeout(std::time::Duration::from_secs(2), app.key(&client, SEND)).await;
        assert!(!matches!(sent, Ok(Ok(()))));
        assert_eq!(app.chats[0].draft.text, "\nа\n\nб");
        assert_eq!(app.chats[0].draft.reply.as_ref().map(|r| r.0), Some(7));
    }

    #[tokio::test]
    async fn markdown_preview_is_read_only_and_scrolls() {
        use crate::{EDITOR, K, UNREPLY};
        let client = test_client();
        let mut app = fixture();
        app.posts.as_mut().unwrap()[0].id = 7;
        app.selected = 0;
        app.key(&client, K::Char('R')).await.unwrap();
        app.key(&client, EDITOR).await.unwrap();
        let items: Vec<_> = (1..=30).map(|n| format!("- пункт{n}")).collect();
        let text = format!("# Заголовок\n**жирный** `код`\n\n{}", items.join("\n"));
        app.paste(&text);
        assert!(cursor_shown(&mut app));
        app.key(&client, K::F(3)).await.unwrap();
        // Neither the popup nor the inline input under it shows a cursor in the preview.
        assert!(!cursor_shown(&mut app));
        let screen = render(&mut app, 80, 24);
        assert!(screen.contains("Предпросмотр") && screen.contains("F3/Esc править"));
        assert!(screen.contains("Заголовок") && !screen.contains("# Заголовок"));
        assert!(screen.contains("жирный код") && screen.contains("- пункт1 "));
        for key in [
            K::Char('x'),
            K::Enter,
            K::Backspace,
            K::Tab,
            K::F(2),
            UNREPLY,
        ] {
            app.key(&client, key).await.unwrap();
        }
        app.paste("вставка");
        assert_eq!(app.chats[0].draft.text, text);
        assert_eq!(app.chats[0].draft.reply.as_ref().map(|r| r.0), Some(7));
        assert!(app.markdown && app.editor && app.focus == Focus::Write);
        app.key(&client, K::End).await.unwrap();
        // Scrolling past the end before drawing saturates instead of overflowing.
        app.key(&client, K::Down).await.unwrap();
        app.key(&client, K::PageDown).await.unwrap();
        assert_eq!(app.markdown_top, usize::MAX);
        let screen = render(&mut app, 80, 24);
        assert!(app.markdown_top > 0 && app.markdown_top < 40);
        assert!(screen.contains("- пункт30") && !screen.contains("Заголовок"));
        app.key(&client, K::Home).await.unwrap();
        assert!(render(&mut app, 80, 24).contains("Заголовок"));
        app.key(&client, K::Esc).await.unwrap();
        assert!(!app.markdown && app.editor);
        assert!(render(&mut app, 80, 24).contains("Редактор"));
        app.key(&client, K::F(3)).await.unwrap();
        app.key(&client, EDITOR).await.unwrap();
        assert!(!app.markdown && !app.editor);
        // The draft itself keeps its Markdown.
        assert_eq!(app.chats[0].draft.text, text);
    }

    #[test]
    fn bubbles_show_compact_markdown() {
        let mut app = fixture();
        app.posts.as_mut().unwrap()[0].text =
            "## План\n**жирный** и [сайт](https://e.com)\n> цитата".into();
        let screen = render(&mut app, 80, 24);
        assert!(screen.contains("План") && !screen.contains("## План"));
        assert!(screen.contains("жирный и сайт (https://e.com)"));
        assert!(screen.contains("▎ цитата") && !screen.contains("**"));
        // Plain text keeps every character.
        app.posts.as_mut().unwrap()[0].text = "2 * 3 = 6, snake_case_name, C:\\_ok_".into();
        assert!(render(&mut app, 80, 24).contains("2 * 3 = 6, snake_case_name, C:\\_ok_"));
    }

    #[test]
    fn popup_editor_scrolls_to_cursor() {
        let mut app = fixture();
        app.focus = Focus::Write;
        app.editor = true;
        let lines: Vec<_> = (1..=30).map(|n| format!("строка{n}")).collect();
        app.chats[0].draft.insert(&lines.join("\n"));
        let screen = render(&mut app, 80, 24);
        assert!(screen.contains("строка30") && !screen.contains("строка1 "));
        app.chats[0].draft.cursor = 0;
        let screen = render(&mut app, 80, 24);
        assert!(screen.contains("строка1 ") && !screen.contains("строка30"));
        // Shrinking text does not leave the top below the last full page.
        app.chats[0].draft.cursor = app.chats[0].draft.text.len();
        render(&mut app, 80, 24);
        let top = app.editor_top;
        assert!(top > 0);
        let end = app.chats[0].draft.text.find("строка29").unwrap();
        app.chats[0].draft.text.truncate(end);
        app.chats[0].draft.cursor = app.chats[0].draft.text.len();
        app.editor_top = 28;
        let screen = render(&mut app, 80, 24);
        assert_eq!(app.editor_top, top - 1);
        assert!(screen.contains("строка28") && screen.contains(&format!("строка{} ", top)));
    }

    #[test]
    fn editor_rows_and_cursor_moves() {
        use crate::K;
        let mut draft = Draft::default();
        // "ab👩‍💻" fills 4 columns, so "cd" wraps to the next row.
        draft.insert("ab👩‍💻cd\nxyz");
        let rows: Vec<_> = (draft.rows(4).iter())
            .map(|r| &draft.text[r.clone()])
            .collect();
        assert_eq!(rows, ["ab👩‍💻", "cd", "xyz"]);
        assert_eq!(draft.spot(&draft.rows(4)), (3, 2));
        draft.edit_key(K::Up, 4);
        assert_eq!(&draft.text[draft.cursor..], "\nxyz");
        draft.edit_key(K::Up, 4);
        // The emoji spans columns 2-3, the cursor stops before it on a soft-wrapped row.
        assert_eq!(&draft.text[draft.cursor..], "👩‍💻cd\nxyz");
        draft.edit_key(K::End, 4);
        assert_eq!(&draft.text[draft.cursor..], "\nxyz");
        draft.edit_key(K::Down, 4);
        draft.edit_key(K::Home, 4);
        assert_eq!(&draft.text[draft.cursor..], "xyz");
        draft.edit_key(K::Enter, 4);
        assert_eq!(draft.text, "ab👩‍💻cd\n\nxyz");
        draft.cursor = draft.text.find('x').unwrap() - 1;
        draft.edit_key(K::Down, 4);
        assert_eq!(&draft.text[draft.cursor..], "xyz");
        // A full last row leaves an empty row for the cursor at the end.
        let mut full = Draft::default();
        full.insert("abcd");
        assert_eq!(full.spot(&full.rows(4)), (0, 1));
        assert_eq!(draft_lines(&full, 4, true).0.len(), 2);
        // Outside INSERT the collapsed input shows the text, not the empty cursor row.
        let (lines, _, y) = draft_lines(&full, 4, false);
        assert_eq!((lines, y), (vec![Line::from("abcd")], 0));
        // Away from the end the inline input has no phantom row, navigation still reaches it.
        full.cursor = 1;
        assert_eq!(
            draft_lines(&full, 4, true),
            (vec![Line::from("abcd")], 1, 0)
        );
        full.edit_key(K::Down, 4);
        assert_eq!(full.cursor, 4);
    }

    #[test]
    fn paste_keeps_line_breaks() {
        assert_eq!(crate::pasted("a\r\nb\rc\nd\u{1b}[0m\u{7}"), "a\nb\nc\nd[0m");
        assert_eq!(crate::pasted("\tx\ty"), "    x    y");
    }

    #[tokio::test]
    async fn reaction_picker_stays_on_its_message() {
        use crate::{Batch, K, Load, REACTIONS, Reaction};
        let client = test_client();
        let mut app = fixture();
        for (i, post) in app.posts.as_mut().unwrap().iter_mut().enumerate() {
            post.id = 4 - i as i32
        }
        let fire = Reaction {
            emoji: "🔥".into(),
            custom: None,
            count: 2,
            mine: true,
            paid: false,
        };
        app.posts.as_mut().unwrap()[1].reactions = vec![fire];
        app.selected = 1;
        let key = app.normal_key(K::Char('у'));
        app.key(&client, key).await.unwrap();
        let react = app.react.as_ref().unwrap();
        assert_eq!((react.msg, react.choice), (3, 2));
        let screen = render(&mut app, 110, 24);
        assert!(screen.contains("Реакция") && screen.contains("✕ убрать"));
        assert!(screen.contains("Enter выбрать") && screen.contains("Esc отмена"));
        for c in "lllllllllljr".chars() {
            let key = app.normal_key(K::Char(c));
            app.key(&client, key).await.unwrap();
        }
        assert_eq!(app.react.as_ref().unwrap().choice, REACTIONS.len());
        assert!(app.focus == Focus::History && app.load == Load::Open);

        // A refresh with a newer message keeps the picker and selection on message 3.
        app.load = Load::Latest;
        let mut posts = app.posts.clone().unwrap();
        let mut newer = posts[0].clone();
        newer.id = 5;
        posts.insert(0, newer);
        app.apply_history(Batch {
            posts,
            more: false,
            emoji: Default::default(),
        });
        assert_eq!(app.posts.as_ref().unwrap()[app.selected].id, 3);
        assert_eq!(app.react.as_ref().unwrap().msg, 3);

        // Without a connection the send fails, keeps the picker and the counts.
        let sent = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            app.key(&client, K::Enter),
        )
        .await;
        assert!(!matches!(sent, Ok(Ok(()))));
        if let Ok(Err(e)) = sent {
            assert!(e.to_string().starts_with("Ошибка реакции"))
        }
        assert!(app.react.is_some());
        assert_eq!(
            app.posts.as_ref().unwrap()[app.selected].reactions[0].count,
            2
        );
        app.key(&client, K::Esc).await.unwrap();
        assert!(app.react.is_none() && app.focus == Focus::History);
    }

    #[tokio::test]
    async fn reaction_picker_closes_repolls_and_scrolls() {
        use crate::{Batch, K, Load, REACTIONS};
        let client = test_client();
        let mut app = fixture();
        for (i, post) in app.posts.as_mut().unwrap().iter_mut().enumerate() {
            post.id = 4 - i as i32
        }
        let open = async |app: &mut App| {
            app.selected = 1;
            app.focus = Focus::History;
            app.key(&client, K::Char('e')).await.unwrap()
        };
        // A refresh without the bound message closes the picker.
        open(&mut app).await;
        let mut posts = app.posts.clone().unwrap();
        posts.retain(|p| p.id != 3);
        app.load = Load::Latest;
        app.apply_history(Batch {
            posts,
            more: false,
            emoji: Default::default(),
        });
        assert!(app.react.is_none());
        // So does a jump that drops the history.
        open(&mut app).await;
        app.jump(Load::Latest);
        assert!(app.react.is_none() && app.posts.is_none());

        // A confirmed reaction closes the picker and marks the in-flight poll stale.
        let mut app = fixture();
        for (i, post) in app.posts.as_mut().unwrap().iter_mut().enumerate() {
            post.id = 4 - i as i32
        }
        open(&mut app).await;
        let peer = app.chats[0].peer.id;
        app.reacted(peer, 3, Some("👍"));
        assert!(app.react.is_none() && app.repoll);
        let chip = &app.posts.as_ref().unwrap()[1].reactions[0];
        assert_eq!(
            (chip.emoji.as_str(), chip.count, chip.mine),
            ("👍", 1, true)
        );

        // A narrow pane keeps the selected chip on screen at both ends.
        open(&mut app).await;
        for _ in 0..REACTIONS.len() {
            app.key(&client, K::Right).await.unwrap();
        }
        let screen = render(&mut app, 30, 24);
        assert!(screen.contains("✕") && !screen.contains("Реакция"));
        for _ in 0..REACTIONS.len() {
            app.key(&client, K::Left).await.unwrap();
        }
        assert!(render(&mut app, 30, 24).contains("👍"));
    }

    #[test]
    fn own_reaction_replace_and_remove() {
        use crate::{Reaction, set_own};
        let chip = |emoji: &str, count, mine, paid| Reaction {
            emoji: emoji.into(),
            custom: None,
            count,
            mine,
            paid,
        };
        let mut list = vec![
            chip("🔥", 2, true, false),
            chip("⭐", 3, true, true),
            chip("❤", 1, false, false),
        ];
        let state = |list: &[Reaction]| -> Vec<(String, i32, bool)> {
            list.iter()
                .map(|r| (r.emoji.clone(), r.count, r.mine))
                .collect()
        };
        set_own(&mut list, Some("❤"));
        assert_eq!(
            state(&list),
            [
                ("🔥".into(), 1, false),
                ("⭐".into(), 3, true),
                ("❤".into(), 2, true)
            ]
        );
        set_own(&mut list, None);
        set_own(&mut list, Some("👍"));
        set_own(&mut list, None);
        set_own(&mut list, Some("👍"));
        assert_eq!(
            state(&list),
            [
                ("🔥".into(), 1, false),
                ("⭐".into(), 3, true),
                ("❤".into(), 1, false),
                ("👍".into(), 1, true)
            ]
        );
    }

    #[tokio::test]
    async fn reply_target_from_header() {
        use grammers_client::{
            message::{InputMessage, Message},
            tl::{enums, types},
        };
        let app = fixture();
        let mut m = Message::from_raw_short_updates(
            &test_client(),
            types::UpdateShortSentMessage {
                out: true,
                id: 10,
                pts: 0,
                pts_count: 0,
                date: 0,
                media: None,
                entities: None,
                ttl_period: None,
            },
            InputMessage::new().text("Ок").reply_to(Some(7)),
            app.chats[0].peer,
        );
        assert_eq!(Post::from(m.clone()).reply, Some(Some(7)));
        let enums::Message::Message(raw) = &mut m.raw else {
            unreachable!()
        };
        let Some(enums::MessageReplyHeader::Header(header)) = &mut raw.reply_to else {
            unreachable!()
        };
        header.forum_topic = true;
        assert_eq!(Post::from(m.clone()).reply, None);
        let enums::Message::Message(raw) = &mut m.raw else {
            unreachable!()
        };
        let Some(enums::MessageReplyHeader::Header(header)) = &mut raw.reply_to else {
            unreachable!()
        };
        header.forum_topic = false;
        header.reply_to_peer_id = Some(types::PeerUser { user_id: 99 }.into());
        assert_eq!(Post::from(m).reply, Some(None));
    }

    #[tokio::test]
    async fn fuzzy_picker() {
        use crate::K;
        let client = test_client();
        let mut app = fixture();
        app.selected = 2;
        app.chats[0].draft.insert("черновик");
        for c in " КНКЛ".chars() {
            app.key(&client, K::Char(c)).await.unwrap();
        }
        assert_eq!(app.picker.current().unwrap().index, 3);
        assert_eq!(app.picker.current().unwrap().positions.len(), 4);
        let screen = render(&mut app, 90, 16);
        assert!(screen.contains("Обсудим в четверг") && screen.contains("1 / 5"));
        assert!(render(&mut app, 30, 8).contains("Книжный клуб"));
        app.key(&client, K::Char('z')).await.unwrap();
        app.key(&client, K::Enter).await.unwrap();
        assert!(render(&mut app, 36, 10).contains("Поиск в сообщениях"));
        app.searched("КНКЛz", Ok(Vec::new()));
        assert!(render(&mut app, 36, 10).contains("Нет совпадений"));
        app.key(&client, K::Esc).await.unwrap();
        assert!(app.focus == Focus::History);
        assert_eq!((app.folders[app.folder].row, app.selected), (0, 2));
        assert_eq!(app.chats[0].draft.text, "черновик");
        app.key(&client, K::Char('/')).await.unwrap();
        app.key(&client, K::Up).await.unwrap();
        app.key(&client, K::Enter).await.unwrap();
        assert_eq!(app.index(), Some(4));
        assert!(app.focus == Focus::History);
    }

    #[tokio::test]
    async fn message_search_opens_the_found_message() {
        use crate::{Batch, K, Load};
        let client = test_client();
        let mut app = fixture();
        app.focus = Focus::History;
        app.chats[0].read_until = 100;
        app.chats[0].unread = 5;
        let found = |app: &App| {
            vec![
                (
                    app.chats[3].peer.id,
                    Post {
                        id: 70,
                        ..post("Вера", "Не забудьте, что в субботу поход, берём палатку")
                    },
                ),
                (
                    app.chats[0].peer.id,
                    Post {
                        id: 60,
                        ..post("Анна", "Палатку взяла")
                    },
                ),
                (PeerId::user(999).unwrap(), post("Кто-то", "палатку")),
            ]
        };
        app.key(&client, K::Char('/')).await.unwrap();
        for c in "па".chars() {
            app.key(&client, K::Char(c)).await.unwrap();
        }
        assert!(app.search_at.is_none(), "too short");
        for c in "латку".chars() {
            app.key(&client, K::Char(c)).await.unwrap();
        }
        assert!(app.search_at.is_some());
        assert!(render(&mut app, 120, 20).contains("Поиск в сообщениях…"));
        // The answer to an older query is dropped.
        let old = found(&app);
        app.searched("палат", Ok(old));
        assert!(app.picker.hits.is_empty());

        // Known chats are listed under the heading, each with the matching text.
        let hits = found(&app);
        app.searched("палатку", Ok(hits));
        assert_eq!(app.picker.hits.len(), 2);
        let screen = render(&mut app, 160, 20);
        println!("{screen}");
        assert!(screen.contains("В сообщениях") && screen.contains("Найденное сообщение"));
        assert!(screen.contains("КК Книжный клуб") && screen.contains("…"));
        for (w, h) in [(120, 20), (40, 8), (20, 5)] {
            render(&mut app, w, h);
        }
        // A list refresh keeps the selected message.
        app.key(&client, K::Down).await.unwrap();
        app.update_folders();
        assert_eq!(app.picker.post().map(|p| p.id), Some(60));

        // In the open chat the history jumps, and nothing around it is marked read.
        app.key(&client, K::Enter).await.unwrap();
        assert!(app.focus == Focus::History && app.load == Load::Around(60));
        let page = |ids: std::ops::RangeInclusive<i32>| -> Vec<_> {
            (ids.rev())
                .map(|id| Post {
                    id,
                    ..post("Анна", &format!("Текст {id}"))
                })
                .collect()
        };
        // Message 60 itself is gone, the one before it is selected.
        let mut posts = page(36..=85);
        posts.retain(|p| p.id != 60);
        app.apply_history(Batch {
            posts,
            more: true,
            emoji: Default::default(),
        });
        assert_eq!(app.posts.as_ref().unwrap()[app.selected].id, 59);
        assert!(app.load == Load::After(85));
        app.selected = 0;
        app.apply_history(Batch {
            posts: page(86..=105),
            more: false,
            emoji: Default::default(),
        });
        render(&mut app, 120, 20);
        app.selected = 1;
        render(&mut app, 120, 20);
        assert!(app.receipt.is_none() && app.peek);
        // Coming to the end by hand reads the chat as usual.
        app.navigate(K::Down);
        render(&mut app, 120, 20);
        assert_eq!(app.receipt.as_ref().map(|r| r.max_id), Some(105));

        // Another chat gets the message through the reopening in the run loop.
        app.key(&client, K::Char('/')).await.unwrap();
        app.paste("палатку");
        let hits = found(&app);
        app.searched("палатку", Ok(hits));
        let old = app.chat_position();
        app.key(&client, K::Enter).await.unwrap();
        assert_eq!(app.index(), Some(3));
        app.reopen(old);
        assert!(app.load == Load::Around(70) && app.target.is_none() && app.peek);
        app.reopen(None);
        assert!(app.load == Load::Open && !app.peek);

        // A forward picks its destination by title only, folders have no messages.
        app.key(&client, K::Char('f')).await.unwrap();
        app.paste("палатку");
        assert!(app.search_at.is_none() && app.wanted().is_none());
        app.key(&client, K::Esc).await.unwrap();
        app.focus = Focus::History;
        app.posts = Some(page(1..=3));
        app.key(&client, K::Char('F')).await.unwrap();
        app.paste("палатку");
        assert!(app.forward.is_some() && app.search_at.is_none());
    }

    #[test]
    fn matches_inside_text() {
        let found = |text: &'static str, query| matched(text, query).map(|r| &text[r]);
        assert_eq!(found("Берём ПАЛАТКУ!", "палатку"), Some("ПАЛАТКУ"));
        assert_eq!(found("аab", "ab"), Some("ab"));
        assert_eq!(found("второе слово", "нет слово"), Some("слово"));
        assert_eq!(found("палатка", "палатку"), None);
        assert_eq!(found("", "x"), None);
        let text = |s: Vec<Span>| s.iter().map(|s| s.content.as_ref()).collect::<String>();
        assert_eq!(text(snippet("a\nb", "b")), "a b");
        assert_eq!(
            text(snippet("0123456789 0123456789 слово и", "слово")),
            "…9 0123456789 слово и"
        );
    }

    fn incoming(app: &App, chat: usize, id: i32) -> crate::Live {
        crate::Live::Message {
            peer: app.chats[chat].peer.id,
            post: Box::new(Post {
                id,
                ..post(&app.chats[chat].title, "Новое")
            }),
            edited: false,
            silent: false,
        }
    }

    #[test]
    fn bell_rings_for_new_unread_incoming_messages_only() {
        use crate::{BELL_GAP, Live};
        type Edit = fn(&mut Live);
        /// Delivers message `id` to `chat`, changed by `edit`, and reports whether it rang.
        fn ring(app: &mut App, chat: usize, id: i32, at: tokio::time::Instant, edit: Edit) -> bool {
            let mut event = incoming(app, chat, id);
            edit(&mut event);
            app.live(event, at);
            app.bell.take(at)
        }
        fn new(_: &mut Live) {}
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        app.bell.enabled = true;
        assert!(ring(&mut app, 2, 5, now, new));
        // A duplicate, and anything within the gap, stays quiet.
        app.bell.last = None;
        assert!(!ring(&mut app, 2, 5, now, new));
        assert!(ring(&mut app, 2, 6, now, new));
        assert!(!ring(&mut app, 3, 7, now + BELL_GAP / 2, new));
        assert!(ring(&mut app, 3, 8, now + BELL_GAP, new));
        // Outgoing, silent, edited, already read and muted messages.
        let cases: [(usize, i32, Edit); 5] = [
            (1, 20, |e| {
                if let Live::Message { post, .. } = e {
                    post.out = true
                }
            }),
            (1, 21, |e| {
                if let Live::Message { silent, .. } = e {
                    *silent = true
                }
            }),
            (1, 22, |e| {
                if let Live::Message { edited, .. } = e {
                    *edited = true
                }
            }),
            (4, 30, new),
            (0, 31, new),
        ];
        app.chats[4].read_until = 30;
        app.chats[0].info.muted = true;
        for (chat, id, edit) in cases {
            app.bell.last = None;
            assert!(!ring(&mut app, chat, id, now, edit), "message {id}");
        }
        // History, polls and sends never ring, even for an unmuted chat and an unread incoming post.
        let open = app.index().expect("a chat is open");
        app.chats[open].info.muted = false;
        app.chats[open].read_until = 0;
        app.bell.last = None;
        let polled = Post {
            id: 40,
            out: false,
            ..post("Дима", "Из истории")
        };
        assert!(!polled.out && polled.id > app.chats[open].read_until);
        app.apply_history(crate::Batch {
            posts: vec![polled],
            more: false,
            emoji: Default::default(),
        });
        let sent = Post {
            id: 41,
            ..post("Вы", "Отправлено")
        };
        assert!(app.arrived(3, sent));
        assert!(!app.bell.take(now));
        // `TGTUI_SOUND=0` or the settings turn it off.
        app.bell.enabled = false;
        assert!(!ring(&mut app, 2, 50, now, new));
    }

    #[test]
    fn live_messages_update_list_and_keep_selection() {
        use crate::Live;
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        app.chats[3].info.pinned = true;
        app.rebuild_folders(None);
        assert_eq!(app.folders[0].rows, [3, 0, 1, 2, 4]);
        app.folders[0].row = 1;
        assert_eq!(app.index(), Some(0));
        // Another chat moves under the pinned one, the open chat stays selected.
        assert!(!app.live(incoming(&app, 2, 5), now));
        assert!(!app.live(incoming(&app, 2, 5), now));
        assert_eq!(app.chats[2].unread, 1);
        assert!(app.dirty);
        app.update_folders();
        assert_eq!(app.folders[0].rows, [3, 2, 0, 1, 4]);
        assert_eq!(app.index(), Some(0));
        assert!(
            app.folders
                .iter()
                .any(|f| f.title == "Непрочитанные" && f.rows == [2, 1])
        );
        assert!(render(&mut app, 96, 30).contains("Новое"));
        // Read on another device.
        app.dirty = false;
        let peer = app.chats[2].peer.id;
        app.live(
            Live::ReadInbox {
                peer,
                max_id: 5,
                unread: 0,
            },
            now,
        );
        assert!(app.dirty && app.chats[2].unread == 0 && app.chats[2].read_until == 5);
        // Only messages in the open chat ask for history.
        assert!(app.live(incoming(&app, 0, 7), now));
        let deleted = |channel| Live::Deleted {
            channel,
            ids: vec![],
        };
        assert!(app.live(deleted(None), now));
        assert!(!app.live(deleted(Some(peer)), now));
        // A chat outside the list falls back to a full reload.
        let mut unknown = incoming(&app, 4, 9);
        if let Live::Message { peer, .. } = &mut unknown {
            *peer = grammers_session::types::PeerId::user(99).unwrap()
        }
        assert!(!app.stale && !app.live(unknown, now) && app.stale);
        // Search keeps its query and selected hit across a rebuild.
        app.picker
            .open(Focus::History, false, &app.chats, &app.folders);
        app.focus = Focus::Search;
        app.picker.query.insert("клуб");
        app.picker.update(&app.chats, &app.folders);
        app.live(incoming(&app, 4, 11), now);
        app.update_folders();
        assert_eq!(app.picker.current().unwrap().index, 3);
        assert_eq!(app.picker.query.text, "клуб");
    }

    #[test]
    fn private_outgoing_read_marks() {
        let mut app = fixture();
        for (p, id) in app.posts.as_mut().unwrap().iter_mut().zip([4, 3, 2, 1]) {
            p.id = id
        }
        app.chats[0].read_out = 1;
        let ticks = |screen: String| screen.matches('✓').count();
        assert_eq!(ticks(render(&mut app, 96, 30)), 3);
        let peer = app.chats[0].peer.id;
        app.live(
            crate::Live::ReadOutbox { peer, max_id: 3 },
            tokio::time::Instant::now(),
        );
        assert_eq!(ticks(render(&mut app, 96, 30)), 4);
        app.chats[0].last = app.posts.as_ref().unwrap().get(1).cloned();
        assert!(render(&mut app, 96, 30).contains("✓✓ Вы  Да, буду"));
        // Groups and saved messages have no read receipts.
        app.chats[0].info.saved = true;
        assert_eq!(ticks(render(&mut app, 96, 30)), 0);
        app.chats[0].info.saved = false;
        app.folders[0].row = 1;
        assert_eq!(app.index(), Some(1));
        // Only the private chat's preview in the list keeps its mark.
        assert_eq!(ticks(render(&mut app, 96, 30)), 2);
    }

    #[test]
    fn private_typing_cancel_and_expiry() {
        use crate::{Live, TYPING};
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        let peer = app.chats[0].peer.id;
        let typing = |active| Live::Typing { peer, active };
        app.live(typing(true), now);
        let screen = render(&mut app, 96, 30);
        assert_eq!(screen.matches("печатает…").count(), 2);
        app.live(typing(false), now);
        assert!(!render(&mut app, 96, 30).contains("печатает"));
        app.live(typing(true), now);
        app.live(incoming(&app, 0, 8), now);
        assert!(app.typing.is_empty());
        app.live(typing(true), now);
        assert!(!app.expire_typing(now + TYPING / 2));
        assert!(app.expire_typing(now + TYPING));
        assert!(!render(&mut app, 96, 30).contains("печатает"));
    }

    #[test]
    fn reload_keeps_open_chat_writer_and_search_hit() {
        let mut app = fixture();
        // Writing in "Непрочитанные" to the only unread chat.
        app.folder = app.folders.iter().position(|f| f.id == -1).unwrap();
        assert_eq!(app.index(), Some(1));
        app.focus = Focus::Write;
        app.chats[1].draft.insert("ответ");
        // The snapshot says the chat was read elsewhere. Being open, it stays in the folder.
        let mut chats = fixture().chats;
        chats[1].read_until = 20;
        chats[1].unread = 0;
        chats.reverse();
        app.set_chats(chats);
        let i = app.index().unwrap();
        assert_eq!(app.folders[app.folder].id, -1);
        assert_eq!(app.chats[i].title, "Скалолазание");
        assert_eq!(app.chats[i].draft.text, "ответ");
        assert!(app.focus == Focus::Write);
        // A snapshot without the open chat keeps it rather than retargeting the writer.
        let peer = app.chats[i].peer.id;
        let chats = (fixture().chats.into_iter())
            .filter(|c| c.peer.id != peer)
            .collect();
        app.set_chats(chats);
        assert_eq!(app.chats.len(), 5);
        let i = app.index().unwrap();
        assert_eq!(app.chats[i].peer.id, peer);
        assert_eq!(app.chats[i].draft.text, "ответ");
        // An open search keeps its hit although every index moved.
        app.picker
            .open(Focus::History, false, &app.chats, &app.folders);
        app.focus = Focus::Search;
        app.picker.query.insert("а");
        app.picker.update(&app.chats, &app.folders);
        assert!(app.picker.hits.len() > 2);
        app.picker.selected = 1;
        let title = app.chats[app.picker.current().unwrap().index].title.clone();
        let mut chats = fixture().chats;
        chats.rotate_left(2);
        app.set_chats(chats);
        // Not the fallback first hit: the second one was found again by its peer.
        assert_ne!(app.picker.selected, 0);
        let hit = app.picker.current().unwrap().index;
        assert_eq!(app.chats[hit].title, title);
        assert_eq!(app.picker.query.text, "а");
    }

    #[test]
    fn older_snapshot_keeps_live_updates() {
        use crate::Live;
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        // Bumped before the reload started: the snapshot already has this order.
        app.live(incoming(&app, 3, 2), now);
        // Known to the reload and deleted before its snapshot.
        app.live(incoming(&app, 0, 3), now);
        app.since = app.bumps;
        app.live(incoming(&app, 2, 5), now);
        let peer = app.chats[0].peer.id;
        app.live(Live::ReadOutbox { peer, max_id: 4 }, now);
        let peer = app.chats[1].peer.id;
        app.live(
            Live::ReadInbox {
                peer,
                max_id: 9,
                unread: 3,
            },
            now,
        );
        let mut chats = fixture().chats;
        chats[3].top = 2;
        assert!(!app.stale);
        app.set_chats(chats);
        // Дима's live message is newer than the snapshot, so another reload follows.
        assert!(app.stale);
        let chat = |title| app.chats.iter().find(|c| c.title == title).unwrap();
        let anna = chat("Анна Зорина");
        assert_eq!((anna.unread, anna.top), (0, 1));
        assert_eq!(anna.last.as_ref().unwrap().text, "Тогда до встречи!");
        let dima = chat("Дима");
        assert_eq!((dima.unread, dima.top), (1, 5));
        assert_eq!(dima.last.as_ref().unwrap().id, 5);
        assert!(dima.bumped > app.since);
        assert_eq!(chat("Книжный клуб").bumped, 0);
        assert_eq!(chat("Анна Зорина").read_out, 4);
        let club = chat("Скалолазание");
        assert_eq!((club.unread, club.read_until), (3, 9));
        assert_eq!(app.chats[app.folders[0].rows[0]].title, "Дима");
        // A later live copy of a message the reload kept is not counted again.
        assert!(!app.live(incoming(&app, 2, 5), now) && app.chats[2].unread == 1);
    }

    #[test]
    fn local_messages_count_once_against_live_copies() {
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        assert_eq!(app.index(), Some(0));
        // The history poll sees a new message before the live stream does.
        let new = Post {
            id: 4,
            ..post("Анна", "Опередил")
        };
        app.apply_history(crate::Batch {
            posts: vec![new.clone(), post("Анна", "Один")],
            more: false,
            emoji: Default::default(),
        });
        assert_eq!((app.chats[0].unread, app.bumps), (1, 1));
        assert!(app.dirty);
        app.live(incoming(&app, 0, 4), now);
        assert_eq!((app.chats[0].unread, app.bumps), (1, 1));
        // A local send lifts the chat once; its live echo changes nothing.
        let sent = Post {
            id: 6,
            ..post("Вы", "Отправлено")
        };
        assert!(app.arrived(3, sent.clone()));
        app.update_folders();
        assert_eq!(app.folders[0].rows[0], 3);
        let peer = app.chats[3].peer.id;
        let echo = crate::Live::Message {
            peer,
            post: Box::new(sent),
            edited: false,
            silent: false,
        };
        app.live(echo, now);
        assert_eq!((app.chats[3].unread, app.bumps), (0, 2));
        assert!(!app.dirty);
    }

    #[test]
    fn stream_recovery_clears_status() {
        use crate::Live;
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        app.live(Live::Lost("сеть".into()), now);
        assert!(app.lost && app.status.starts_with(t().live_lost));
        app.live(Live::Lost("снова".into()), now);
        assert!(app.status.ends_with("сеть"));
        app.live(Live::Back, now);
        assert!(!app.lost && app.status.is_empty() && app.stale);
        assert!(!render(&mut app, 96, 30).contains(t().live_lost));
        // Another message stays on screen after a recovery.
        app.live(Live::Lost("сеть".into()), now);
        app.status = "Отправка…".into();
        app.live(
            Live::Deleted {
                channel: None,
                ids: vec![],
            },
            now,
        );
        assert!(!app.lost && app.status == "Отправка…");
    }

    #[test]
    fn edit_graphemes() {
        use crate::K;
        let mut draft = Draft::default();
        draft.insert("Да👩‍💻!");
        draft.key(K::Left);
        draft.key(K::Backspace);
        draft.key(K::Char('а'));
        assert_eq!(draft.text, "Даа!");
        draft.key(K::Delete);
        assert_eq!(draft.text, "Даа");
    }

    #[tokio::test]
    async fn copy_selected_message_text() {
        use crate::{K, React, clipboard::COPIED};
        let client = test_client();
        let mut app = fixture();
        let copied = || COPIED.with(|c| c.take());
        let source = "**Жирный**\n\n- пункт\n`код`";
        app.posts.as_mut().unwrap()[..2].clone_from_slice(&[
            Post {
                text: format!("▧ Фото  {source}"),
                source: source.into(),
                ..post("Анна", "")
            },
            Post {
                text: "Стикер  😀  ".into(),
                source: " \n".into(),
                ..post("Анна", "")
            },
        ]);
        assert_eq!(app.normal_key(K::Char('н')), K::Char('y'));
        app.key(&client, K::Char('y')).await.unwrap();
        assert_eq!(copied(), [source]);
        assert!(render(&mut app, 120, 24).contains("Текст скопирован"));
        app.status.clear();
        assert!(render(&mut app, 120, 24).contains("y копия"));

        app.selected = 1;
        app.key(&client, K::Char('y')).await.unwrap();
        assert_eq!(app.status, "Нет текста для копирования");

        // Input, search and the reaction picker keep their own keys.
        app.focus = Focus::Write;
        for c in ['y', 'н'] {
            let key = app.normal_key(K::Char(c));
            app.key(&client, key).await.unwrap();
        }
        assert_eq!(app.chats[0].draft.text, "yн");
        app.focus = Focus::History;
        app.key(&client, K::Char('/')).await.unwrap();
        let key = app.normal_key(K::Char('н'));
        app.key(&client, key).await.unwrap();
        assert_eq!(app.picker.query.text, "н");
        app.key(&client, K::Esc).await.unwrap();
        app.react = Some(React {
            peer: app.chats[0].peer,
            msg: 1,
            choice: 0,
        });
        app.key(&client, K::Char('y')).await.unwrap();
        assert!(app.react.is_some() && copied().is_empty());
    }

    /// A photo message from Telegram with `caption`, sent long ago.
    fn photo_message(peer: PeerRef) -> crate::Message {
        use grammers_client::tl::types;
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(30, 15)
            .write_to(&mut bytes, image::ImageFormat::Jpeg)
            .unwrap();
        let photo = types::Photo {
            id: 1,
            has_stickers: false,
            access_hash: 0,
            file_reference: vec![],
            date: 0,
            sizes: vec![
                types::PhotoCachedSize {
                    r#type: "s".into(),
                    w: 30,
                    h: 15,
                    bytes: bytes.into_inner(),
                }
                .into(),
            ],
            video_sizes: None,
            dc_id: 1,
        };
        crate::Message::from_raw_short_updates(
            &test_client(),
            types::UpdateShortSentMessage {
                out: false,
                id: 7,
                pts: 0,
                pts_count: 0,
                // 2024-01-05 12:00 UTC stays in January in every time zone.
                date: 1_704_456_000,
                media: Some(
                    types::MessageMediaPhoto {
                        spoiler: false,
                        live_photo: false,
                        photo: Some(photo.into()),
                        ttl_seconds: None,
                        video: None,
                    }
                    .into(),
                ),
                entities: None,
                ttl_period: None,
            },
            "**Caption** line".into(),
            peer,
        )
    }

    #[tokio::test]
    async fn photo_labels_follow_the_language() {
        use crate::i18n::{Lang, scoped};
        for (lang, label, date) in [(Lang::En, "▧ Photo", "Jan "), (Lang::Ru, "▧ Фото", ".01 ")]
        {
            let _lang = scoped(lang);
            let mut app = fixture();
            app.chats[2].last = None;
            let post = Post::from(photo_message(app.chats[0].peer));
            // The label is part of the shown text, the copied source keeps the caption only.
            assert_eq!(post.text, format!("{label}  **Caption** line"));
            assert_eq!(post.source, "**Caption** line");
            assert!(post.preview.is_some());
            app.chats[0].last = Some(post.clone());
            app.posts = Some(vec![post]);
            let screen = render(&mut app, 110, 30);
            // The sidebar previews the label, the bubble draws the picture and the caption.
            assert!(
                screen.contains(&format!("{label}  **Caption**")),
                "{screen}"
            );
            assert!(screen.contains("▀▀▀") && screen.contains("Caption line"));
            assert_eq!(screen.matches(label).count(), 1, "{screen}");
            assert!(screen.contains(date), "{screen}");
        }
    }

    #[tokio::test]
    async fn english_interface_keeps_content_and_keys() {
        use crate::{K, i18n::Lang, i18n::scoped};
        let _en = scoped(Lang::En);
        let client = test_client();
        let mut app = fixture();
        app.folders = crate::folders::build(&app.chats, &[], &app.scopes, None);
        let titles: Vec<_> = app.folders.iter().map(|f| f.title.as_str()).collect();
        assert_eq!(
            titles,
            ["All chats", "Attention", "Unread", "Private", "Groups"]
        );
        let screen = render(&mut app, 120, 24);
        // Chat titles and messages stay as sent, only the client's labels change.
        assert!(screen.contains("All chats") && screen.contains("Скалолазание"));
        assert!(screen.contains("Захвачу камеру"));
        assert!(screen.contains("i insert") && screen.contains("y copy"));
        assert!(screen.contains("Write a message…") && !screen.contains("ввод"));

        // The Russian layout still drives the keys.
        let key = app.normal_key(K::Char('н'));
        app.key(&client, key).await.unwrap();
        assert_eq!(app.status, "Text copied");
        app.selected = 0;
        app.posts.as_mut().unwrap()[0].source.clear();
        app.key(&client, K::Char('y')).await.unwrap();
        assert!(render(&mut app, 120, 24).contains("No text to copy"));
        app.status.clear();
        app.chats[0].unread = 0;
        app.key(&client, K::Char('u')).await.unwrap();
        assert_eq!(app.status, "No unread messages");

        app.focus = Focus::Write;
        app.status.clear();
        assert!(render(&mut app, 120, 24).contains("F2 send"));
        app.editor = true;
        assert!(render(&mut app, 120, 24).contains("Editor"));
        app.markdown = true;
        assert!(render(&mut app, 120, 24).contains("Draft is empty"));
        app.editor = false;
        app.markdown = false;
        app.focus = Focus::Chats;
        app.key(&client, K::Char('f')).await.unwrap();
        let screen = render(&mut app, 120, 24);
        assert!(screen.contains("Folders") && screen.contains("5 chats  !1 notifying"));
        assert!(render(&mut app, 40, 4).contains("Enlarge window"));
        // The warning fits the narrowest window that shows it.
        assert!(render(&mut app, 15, 8).contains("Enlarge window"));
    }

    #[test]
    fn russian_interface_labels() {
        let mut app = fixture();
        let screen = render(&mut app, 120, 24);
        assert!(screen.contains("Все чаты") && screen.contains("i ввод"));
        assert!(screen.contains("Написать сообщение…") && !screen.contains("Write"));
        app.focus = Focus::Search;
        app.picker
            .open(Focus::Chats, true, &app.chats, &app.folders);
        app.picker.selected = 0;
        let screen = render(&mut app, 120, 24);
        assert!(screen.contains("Папки") && screen.contains("5 чатов  !1 со звуком"));
    }

    #[test]
    fn summary_labels_follow_the_language() {
        use crate::i18n::{Lang, scoped};
        // Saved summaries keep their Russian markers; only the shown labels change.
        let sample = "21.12.2026 10:00  ·  m  ·  Последние  ·  сообщений 3\n[Риск] A\n[Решение] B";
        for (lang, title, header, labels) in [
            (
                Lang::En,
                "Personal summary",
                "Latest  ·  3 messages",
                ["▲ Risk", "✓ Decision"],
            ),
            (
                Lang::Ru,
                "Личная сводка",
                "Последние  ·  сообщений 3",
                ["▲ Риск", "✓ Решение"],
            ),
        ] {
            let _lang = scoped(lang);
            let mut terminal = Terminal::new(TestBackend::new(60, 12)).unwrap();
            terminal
                .draw(|f| summary(f, "Чат", summary_text(sample), "", &mut 0))
                .unwrap();
            let screen: String = (terminal.backend().buffer().content.iter())
                .map(|c| c.symbol())
                .collect();
            assert!(
                screen.contains(title) && screen.contains(header),
                "{screen}"
            );
            assert!(labels.iter().all(|l| screen.contains(l)), "{screen}");
        }
    }

    #[test]
    fn summary_header_follows_the_language() {
        use crate::i18n::{Lang, scoped};
        let ru = [
            "21.12.2026 10:00  ·  m  ·  Последние  ·  сообщений 3",
            "21.12.2026 10:00  ·  m  ·  Непрочитанные  ·  сообщений 1",
        ];
        let header = |raw| summary_text(raw).lines[0].to_string();
        {
            let _en = scoped(Lang::En);
            assert_eq!(
                header(ru[0]),
                "21.12.2026 10:00  ·  m  ·  Latest  ·  3 messages"
            );
            assert_eq!(
                header(ru[1]),
                "21.12.2026 10:00  ·  m  ·  Unread  ·  1 message"
            );
            // Unknown scopes and counts stay as saved.
            for raw in [
                "21.12.2026 10:00  ·  m  ·  Другое  ·  сообщений 3",
                "21.12.2026 10:00  ·  m  ·  Последние  ·  сообщений много",
                "Заметка  ·  сообщений 3",
            ] {
                assert_eq!(header(raw), raw);
            }
        }
        for raw in ru {
            assert_eq!(header(raw), raw);
        }
    }

    /// The fixture with ids 4..1 from the newest down, a draft in two chats and message 2
    /// ("Анна: Поедем…") selected in the open chat 0.
    fn forward_fixture() -> App {
        let mut app = fixture();
        for (i, post) in app.posts.as_mut().unwrap().iter_mut().enumerate() {
            post.id = 4 - i as i32
        }
        app.chats[0].draft.insert("черновик");
        app.chats[3].draft.insert("текст");
        app.selected = 2;
        app
    }

    #[tokio::test]
    async fn forward_picks_destination_without_leaving_the_chat() {
        use crate::{K, UNREPLY};
        let client = test_client();
        let mut app = forward_fixture();
        let source = app.chats[0].peer;
        // Only history starts a forward; the list and input keep the key.
        app.focus = Focus::Chats;
        app.key(&client, K::Char('F')).await.unwrap();
        assert!(app.forward.is_none() && app.focus == Focus::Chats);
        app.focus = Focus::Write;
        for c in ['F', 'А'] {
            let key = app.normal_key(K::Char(c));
            app.key(&client, key).await.unwrap();
        }
        assert!(app.forward.is_none() && app.chats[0].draft.text == "черновикFА");
        app.chats[0].draft = Default::default();
        app.chats[0].draft.insert("черновик");
        app.focus = Focus::History;

        let key = app.normal_key(K::Char('А'));
        assert_eq!(key, K::Char('F'));
        app.key(&client, key).await.unwrap();
        assert!(app.focus == Focus::Search && app.overlay() && !app.confirming());
        let screen = render(&mut app, 100, 24);
        assert!(screen.contains("Переслать в") && screen.contains("FORWARD"));
        assert!(screen.contains("Enter выбрать") && screen.contains("Esc отмена"));
        // Esc cancels the whole forward and returns to the same message.
        app.key(&client, K::Esc).await.unwrap();
        assert!(app.forward.is_none() && app.focus == Focus::History);
        assert_eq!((app.folder, app.index(), app.selected), (0, Some(0), 2));

        app.key(&client, K::Char('F')).await.unwrap();
        app.paste("клуб");
        // A list reload while picking keeps the hit on its chat.
        let mut chats = fixture().chats;
        chats.rotate_left(2);
        app.set_chats(chats);
        let hit = app.picker.current().unwrap().index;
        assert_eq!(app.chats[hit].title, "Книжный клуб");
        app.key(&client, K::Enter).await.unwrap();
        assert!(app.confirming() && app.focus == Focus::History);
        let forward = app.forward.as_ref().unwrap();
        assert_eq!((forward.from, forward.msgs.as_slice()), (source, &[2][..]));
        let to = forward.to.as_ref().unwrap();
        assert_eq!(to.1, "Книжный клуб");
        // The open chat, folder, selection and drafts stay put.
        let open = app.index().unwrap();
        assert_eq!(app.chats[open].peer.id, source.id);
        assert_eq!((app.folder, app.selected), (0, 2));
        assert_eq!(app.chats[open].draft.text, "черновик");
        assert_eq!(app.chats[hit].draft.text, "текст");

        let screen = render(&mut app, 100, 24);
        assert!(screen.contains("Пересылка") && screen.contains("Куда  КК Книжный клуб · группа"));
        assert!(screen.contains("Что   Анна: Поедем сегодня"));
        assert!(screen.contains("F2 переслать") && screen.contains("FORWARD"));

        // Every other key, Enter and paste do nothing while the confirmation is open.
        for c in "qsrRieyjk/fgG[]u".chars() {
            let key = app.normal_key(K::Char(c));
            app.key(&client, key).await.unwrap();
        }
        for key in [
            K::Enter,
            K::Tab,
            K::Left,
            K::Down,
            K::F(5),
            K::F(3),
            UNREPLY,
        ] {
            app.key(&client, key).await.unwrap();
        }
        app.paste("вставка\n");
        assert!(app.confirming() && app.overlay() && !app.pending_g);
        assert!(app.focus == Focus::History && app.react.is_none() && app.image.is_none());
        assert_eq!((app.folder, app.index(), app.selected), (0, Some(open), 2));
        assert_eq!(app.chats[open].draft.text, "черновик");
        assert_eq!(app.picker.query.text, "клуб");

        // Reloads of the list and the history do not retarget the forward.
        let mut chats = fixture().chats;
        chats.reverse();
        app.set_chats(chats);
        app.apply_history(crate::Batch {
            posts: vec![post("Анна", "новое")],
            more: false,
            emoji: Default::default(),
        });
        let forward = app.forward.as_ref().unwrap();
        assert_eq!(
            (forward.from.id, forward.msgs.as_slice()),
            (source.id, &[2][..])
        );
        assert_eq!(forward.to.as_ref().unwrap().1, "Книжный клуб");
        assert!(render(&mut app, 100, 24).contains("Анна: Поедем сегодня"));

        app.key(&client, K::Esc).await.unwrap();
        assert!(app.forward.is_none() && !app.overlay() && app.focus == Focus::History);
    }

    #[tokio::test]
    async fn marked_messages_copy_and_forward_together() {
        use crate::{Batch, K, clipboard::COPIED};
        let client = test_client();
        let mut app = forward_fixture();
        let batch = |posts: Vec<Post>, more| Batch {
            posts,
            more,
            emoji: Default::default(),
        };
        // Marked newest first, copied oldest first; a message without text is skipped.
        app.posts.as_mut().unwrap()[1].source.clear();
        assert_eq!(app.normal_key(K::Char('м')), K::Char('v'));
        for pos in [0, 1, 2] {
            app.selected = pos;
            app.key(&client, K::Char('v')).await.unwrap();
        }
        app.selected = 3;
        let screen = render(&mut app, 100, 24);
        assert!(screen.contains("Выделено: 3") && screen.contains("● Анна"));
        assert!(screen.contains("Esc снять всё"));
        app.key(&client, K::Char('y')).await.unwrap();
        assert_eq!(
            COPIED.with(|c| c.take()),
            ["Поедем сегодня на набережную? Там открылась новая выставка.\n\nТогда до встречи!"]
        );
        assert!(app.marked.is_empty());

        // A second `v` unmarks, Esc drops every mark before it leaves the history.
        for marked in [1, 0, 1] {
            app.key(&client, K::Char('v')).await.unwrap();
            assert_eq!(app.marked.len(), marked);
        }
        app.key(&client, K::Esc).await.unwrap();
        assert!(app.marked.is_empty() && app.focus == Focus::History);

        for pos in [0, 2] {
            app.selected = pos;
            app.key(&client, K::Char('v')).await.unwrap();
        }
        // Another page keeps the marks outside it, an edit updates them.
        let older = Post {
            id: 2,
            ..post("Анна", "правка")
        };
        app.apply_history(batch(vec![older], true));
        assert_eq!(app.marked.keys().copied().collect::<Vec<_>>(), [2, 4]);
        assert_eq!(app.marked[&2].source, "правка");
        app.selected = 0;
        app.key(&client, K::Char('F')).await.unwrap();
        app.paste("клуб");
        app.key(&client, K::Enter).await.unwrap();
        assert_eq!(app.forward.as_ref().unwrap().msgs, [2, 4]);
        assert!(render(&mut app, 100, 24).contains("Выделено: 2 · Анна: правка"));
        // Cancelling keeps the marks, success clears them.
        app.key(&client, K::Esc).await.unwrap();
        assert_eq!(app.marked.len(), 2);
        app.key(&client, K::Char('F')).await.unwrap();
        app.paste("клуб");
        app.key(&client, K::Enter).await.unwrap();
        app.forwarded(Ok(Some(Post {
            id: 60,
            ..post("Вы", "x")
        })))
        .unwrap();
        assert_eq!(app.status, "Переслано сообщений: 2 · Книжный клуб");
        assert!(app.marked.is_empty());

        // A deleted message loses its mark.
        app.marked.insert(4, post("Анна", "x"));
        let left = Post {
            id: 3,
            ..post("Вы", "x")
        };
        app.apply_history(batch(vec![left], false));
        assert!(app.marked.is_empty());

        // Marks survive reopening the same chat, never a move to another one.
        app.marked.insert(3, post("Вы", "x"));
        app.reopen(app.chat_position());
        assert_eq!(app.marked.len(), 1);
        let old = app.chat_position();
        app.folders[0].row = 1;
        app.reopen(old);
        assert!(app.marked.is_empty());

        // Telegram's limit for one forward.
        app.marked = (1000..1100).map(|id| (id, post("Анна", "x"))).collect();
        app.posts = Some(vec![post("Анна", "x")]);
        app.key(&client, K::Char('v')).await.unwrap();
        assert!(app.marked.len() == 100 && app.status.contains("100"));
    }

    #[test]
    fn recipient_is_named_next_to_the_text() {
        let mut app = forward_fixture();
        app.chats[0].title = "Очень длинное название рабочей группы ".repeat(4);
        app.chats[0].info.kind = Kind::Group;
        app.focus = Focus::Write;
        for (w, h) in [(120, 30), (60, 20)] {
            let screen = render(&mut app, w, h);
            let input = screen.lines().find(|l| l.contains("→ ОД Очень")).unwrap();
            assert!(input.contains("… · группа"), "{input}");
        }
        app.editor = true;
        let screen = render(&mut app, 100, 30);
        let title = screen.lines().find(|l| l.contains(" Редактор ")).unwrap();
        assert!(title.contains("→ ОД Очень") && title.contains("… · группа"));
        assert!(title.contains("/4096"), "{title}");
    }

    #[test]
    fn tags_fill_two_cells() {
        let mut app = fixture();
        let chat = &mut app.chats[0];
        for (title, shown) in [
            ("Анна Зорина", "АЗ"),
            ("лев", "ЛЕ"),
            ("Q", "Q "),
            ("🔥 rust-news", "RN"),
            ("日本語", "日"),
            ("🔥", "? "),
        ] {
            chat.title = title.into();
            assert_eq!(tag(chat).content, shown);
            assert_eq!(tag(chat).width(), 2);
        }
        // The color follows the chat, not its title.
        let color = tag(chat).style.bg;
        chat.title = "Другое".into();
        assert_eq!(tag(chat).style.bg, color);
        assert_ne!(tag(&app.chats[1]).style.bg, color);
    }

    #[tokio::test]
    async fn undo_takes_back_the_sent_message() {
        use crate::{K, UNDO, UNSEND, Undo, ctrl_key};
        use tokio::time::Instant;
        let client = test_client();
        let mut app = forward_fixture();
        app.focus = Focus::History;
        app.chats[0].draft = Draft::default();
        let peer = app.chats[0].peer;
        let undo = |ids, text: &str| {
            let mut draft = Draft::default();
            draft.insert(text);
            Some(Undo {
                peer,
                ids,
                title: "Анна Зорина".into(),
                draft: Some(draft),
                until: Instant::now() + UNDO,
            })
        };
        app.undo = undo(vec![4], "не туда");
        assert!(render(&mut app, 120, 30).contains("Ctrl+Z отменить · Анна Зорина"));
        for c in ['z', 'я'] {
            assert!(ctrl_key(Focus::History, K::Char(c)) == UNSEND);
            assert!(ctrl_key(Focus::Write, K::Char(c)) == K::Null);
            // The next message typed too early must not delete the sent one.
            let key = app.normal_key(K::Char(c));
            app.key(&client, key).await.unwrap();
            assert!(app.undo.is_some() && app.posts.as_ref().unwrap().len() == 4);
        }

        app.focus = Focus::Write;
        assert!(app.undoable().is_none());
        app.focus = Focus::History;

        // A failed deletion changes nothing on screen and can be repeated.
        let e = app.undone(Err(grammers_client::InvocationError::Dropped("test")));
        assert!(e.unwrap_err().to_string().contains("проверьте чат"));
        assert!(app.undoable().is_some() && app.posts.as_ref().unwrap().len() == 4);

        // Success drops the message, keeps the selection and returns the text.
        app.undone(Ok(1)).unwrap();
        let ids: Vec<_> = app.posts.iter().flatten().map(|p| p.id).collect();
        assert_eq!((ids, app.selected), (vec![3, 2, 1], 1));
        assert_eq!(app.chats[0].draft.text, "не туда");
        assert!(app.undo.is_none() && app.repoll && app.stale);

        // A newer draft is never replaced.
        app.undo = undo(vec![3], "старый");
        app.undone(Ok(1)).unwrap();
        assert_eq!(app.chats[0].draft.text, "не туда");

        // After the deadline the key does nothing.
        app.undo = undo(vec![2], "x");
        app.undo.as_mut().unwrap().until = Instant::now();
        app.key(&client, UNSEND).await.unwrap();
        assert_eq!(app.posts.as_ref().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn offline_forward_is_not_retried() {
        use crate::{Forward, K};
        let client = test_client();
        let mut app = forward_fixture();
        app.forward = Some(Forward {
            from: app.chats[0].peer,
            msgs: vec![2],
            snippet: "Анна: Поедем".into(),
            to: Some((app.chats[3].peer, app.chats[3].title.clone())),
        });
        // Without a connection the outcome is unknown: the confirmation closes, the list
        // reloads and no retry is offered.
        let sent =
            tokio::time::timeout(std::time::Duration::from_secs(2), app.key(&client, K::F(2)))
                .await;
        let e = sent.expect("no answer in time").unwrap_err();
        assert_eq!(e.to_string(), "Проверьте историю перед повторной отправкой");
        assert!(app.forward.is_none() && !app.overlay() && app.stale);
        assert_eq!(app.chats[3].unread, 0);
    }

    #[test]
    fn forward_results() {
        use crate::{
            Forward,
            i18n::{Lang, scoped},
        };
        use grammers_client::{InvocationError, sender::RpcError};
        let rpc = |name: &str| {
            Err(InvocationError::Rpc(RpcError {
                code: 400,
                name: name.into(),
                value: None,
                caused_by: None,
            }))
        };
        let confirm = |app: &mut App, to: usize| {
            app.forward = Some(Forward {
                from: app.chats[0].peer,
                msgs: vec![2],
                snippet: "Анна: Поедем".into(),
                to: Some((app.chats[to].peer, app.chats[to].title.clone())),
            })
        };
        let mut app = forward_fixture();

        // Success lifts the destination, the open chat and its draft stay.
        confirm(&mut app, 3);
        let sent = Post {
            id: 50,
            ..post("Вы", "Поедем сегодня")
        };
        app.forwarded(Ok(Some(sent.clone()))).unwrap();
        assert!(app.forward.is_none() && app.dirty && !app.repoll);
        assert_eq!(app.chats[3].top, 50);
        assert_eq!(app.chats[3].unread, 0);
        assert_eq!(app.status, "Сообщение переслано · Книжный клуб");
        assert_eq!((app.index(), app.selected), (Some(0), 2));
        assert_eq!(app.chats[3].draft.text, "текст");
        // The live copy of the same message is not counted again.
        assert!(!app.arrived(3, sent));
        // A copy Telegram marks incoming, as in Saved Messages, is still not unread.
        confirm(&mut app, 3);
        app.chats[3].read_until = 0;
        app.forwarded(Ok(Some(Post {
            id: 52,
            out: false,
            ..post("Вы", "в избранное")
        })))
        .unwrap();
        assert_eq!((app.chats[3].top, app.chats[3].unread), (52, 0));
        assert!(app.chats[3].last.as_ref().is_some_and(|p| p.out));

        // Into the open chat the history is polled again.
        confirm(&mut app, 0);
        app.forwarded(Ok(Some(Post {
            id: 51,
            ..post("Вы", "x")
        })))
        .unwrap();
        assert!(app.repoll && app.chats[0].top == 51);

        // Telegram answered without the copy: the list reloads, no retry is offered.
        confirm(&mut app, 3);
        app.forwarded(Ok(None)).unwrap();
        assert!(app.forward.is_none() && app.stale);
        assert!(app.status.starts_with("Telegram не подтвердил"));

        confirm(&mut app, 3);
        let e = app.forwarded(rpc("CHAT_FORWARDS_RESTRICTED")).unwrap_err();
        assert_eq!(e.to_string(), "Пересылка из этого чата запрещена");
        assert!(app.forward.is_none());
        for name in [
            "CHAT_WRITE_FORBIDDEN",
            "CHAT_SEND_PHOTOS_FORBIDDEN",
            "USER_IS_BLOCKED",
        ] {
            confirm(&mut app, 3);
            let e = app.forwarded(rpc(name)).unwrap_err();
            assert_eq!(e.to_string(), "Нет права писать · Книжный клуб");
            assert!(app.forward.is_none());
        }
        // Other Telegram rejections keep the confirmation open for another try.
        confirm(&mut app, 3);
        app.stale = false;
        let e = app.forwarded(rpc("MESSAGE_ID_INVALID")).unwrap_err();
        assert!(e.to_string().starts_with("Ошибка пересылки · "));
        assert!(app.confirming() && !app.stale);
        // A lost answer may hide a delivered copy: closed like a timeout, no retry.
        let server = |code: i32, name: &str| {
            InvocationError::Rpc(RpcError {
                code,
                name: name.into(),
                value: None,
                caused_by: None,
            })
        };
        for e in [
            InvocationError::Dropped("offline"),
            InvocationError::Io(std::io::ErrorKind::ConnectionReset.into()),
            server(400, "RANDOM_ID_DUPLICATE"),
            server(500, "RANDOM_ID_DUPLICATE"),
            server(500, "INTERDC_CALL_ERROR"),
            server(503, "Timeout"),
            server(-503, "Timedout"),
        ] {
            confirm(&mut app, 0);
            app.stale = false;
            app.repoll = false;
            let e = app.forwarded(Err(e)).unwrap_err();
            assert_eq!(e.to_string(), "Проверьте историю перед повторной отправкой");
            assert!(app.forward.is_none() && app.stale && app.repoll);
        }
        // The timeout path closes the same way; the repoll is only for the open destination.
        for (to, repoll) in [(0, true), (3, false)] {
            confirm(&mut app, to);
            app.stale = false;
            app.repoll = false;
            assert_eq!(
                app.forward_lost(),
                "Проверьте историю перед повторной отправкой"
            );
            assert!(app.forward.is_none() && app.stale && app.repoll == repoll);
        }
        // Without a forward nothing happens.
        app.forward = None;
        app.status.clear();
        app.forwarded(Ok(None)).unwrap();
        assert!(app.status.is_empty());

        let _en = scoped(Lang::En);
        let mut app = forward_fixture();
        confirm(&mut app, 3);
        app.forwarded(Ok(None)).unwrap();
        assert_eq!(
            app.status,
            "Telegram did not confirm the forward, check the chat · Книжный клуб"
        );
        confirm(&mut app, 3);
        app.status.clear();
        let screen = render(&mut app, 100, 24);
        assert!(
            screen.contains(" Forward ") && screen.contains("To       КК Книжный клуб · group")
        );
        assert!(screen.contains("F2 forward") && screen.contains("Esc cancel"));
        app.forward.as_mut().unwrap().to = None;
        app.focus = Focus::Search;
        app.picker
            .open(Focus::History, false, &app.chats, &app.folders);
        let screen = render(&mut app, 100, 24);
        assert!(screen.contains("Forward to") && screen.contains("Enter choose"));
    }

    fn mention(app: &App, chat: usize, id: i32) -> crate::Live {
        let mut event = incoming(app, chat, id);
        if let crate::Live::Message { post, .. } = &mut event {
            post.mentioned = true;
            post.unread_mention = true;
        }
        event
    }

    #[tokio::test]
    async fn mention_flags_and_fragile_media() {
        use crate::{fragile, mention};
        use grammers_client::{
            message::{InputMessage, Message},
            tl::{enums, types},
        };
        let app = fixture();
        let sent = |out| {
            Message::from_raw_short_updates(
                &test_client(),
                types::UpdateShortSentMessage {
                    out,
                    id: 10,
                    pts: 0,
                    pts_count: 0,
                    date: 0,
                    media: None,
                    entities: None,
                    ttl_period: None,
                },
                InputMessage::new().text("@me"),
                app.chats[1].peer,
            )
        };
        let flags = |m: &mut Message, mentioned, unread| {
            let enums::Message::Message(raw) = &mut m.raw else {
                unreachable!()
            };
            raw.mentioned = mentioned;
            raw.media_unread = unread;
        };
        let mut m = sent(false);
        assert_eq!(mention(&m), (false, false));
        flags(&mut m, true, true);
        let post = Post::from(m.clone());
        assert!(post.mentioned && post.unread_mention);
        flags(&mut m, true, false);
        assert_eq!(mention(&m), (true, false));
        // Unplayed media alone is no mention, and own messages never are.
        flags(&mut m, false, true);
        assert_eq!(mention(&m), (false, false));
        let mut own = sent(true);
        flags(&mut own, true, true);
        assert_eq!(mention(&own), (false, false));
        // Voice and round messages and self-destructing media count as fragile.
        let media = |voice, ttl, attributes| -> enums::Message {
            let mut m = m.raw.clone();
            let enums::Message::Message(raw) = &mut m else {
                unreachable!()
            };
            let document = types::Document {
                id: 1,
                access_hash: 0,
                file_reference: vec![],
                date: 0,
                mime_type: "audio/ogg".into(),
                size: 1,
                thumbs: None,
                video_thumbs: None,
                dc_id: 1,
                attributes,
            };
            raw.media = Some(
                types::MessageMediaDocument {
                    nopremium: false,
                    spoiler: false,
                    video: false,
                    round: false,
                    voice,
                    document: Some(document.into()),
                    alt_documents: None,
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds: ttl,
                }
                .into(),
            );
            m
        };
        let audio = |voice| -> enums::DocumentAttribute {
            types::DocumentAttributeAudio {
                voice,
                duration: 3,
                title: None,
                performer: None,
                waveform: None,
            }
            .into()
        };
        let video = |round_message| -> enums::DocumentAttribute {
            types::DocumentAttributeVideo {
                round_message,
                supports_streaming: false,
                nosound: false,
                duration: 3.0,
                w: 1,
                h: 1,
                preload_prefix_size: None,
                video_start_ts: None,
                video_codec: None,
            }
            .into()
        };
        let file: enums::DocumentAttribute = types::DocumentAttributeFilename {
            file_name: "a.txt".into(),
        }
        .into();
        assert!(!fragile(&m.raw));
        assert!(fragile(&media(true, None, vec![])));
        assert!(fragile(&media(false, None, vec![audio(true)])));
        assert!(fragile(&media(false, None, vec![video(true)])));
        assert!(fragile(&media(false, Some(10), vec![file.clone()])));
        // Music, plain video and files are only read.
        assert!(!fragile(&media(false, None, vec![audio(false)])));
        assert!(!fragile(&media(false, None, vec![video(false)])));
        assert!(!fragile(&media(false, None, vec![file])));
        let mut photo = m.raw.clone();
        if let enums::Message::Message(raw) = &mut photo {
            raw.media = Some(
                types::MessageMediaPhoto {
                    spoiler: false,
                    live_photo: false,
                    photo: None,
                    ttl_seconds: Some(5),
                    video: None,
                }
                .into(),
            )
        }
        assert!(fragile(&photo));
        m.raw = photo;
        assert!(Post::from(m).fragile);
    }

    #[test]
    fn mentions_count_once_and_follow_reads() {
        use crate::Live;
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        app.bell.enabled = true;
        // Telegram's count for the group, without message ids.
        app.chats[1].mentions = 2;
        app.live(mention(&app, 1, 20), now);
        assert_eq!(app.chats[1].mentions, 3);
        // The bell keeps its rules: an unmuted chat rings as before.
        assert!(app.bell.take(now));
        // Copies, edits and plain messages add nothing.
        app.live(mention(&app, 1, 20), now);
        let mut edit = mention(&app, 1, 20);
        if let Live::Message { edited, .. } = &mut edit {
            *edited = true
        }
        app.live(edit, now);
        app.live(incoming(&app, 1, 21), now);
        assert_eq!(app.chats[1].mentions, 3);
        // An own message is never a mention.
        let mut own = mention(&app, 1, 22);
        if let Live::Message { post, .. } = &mut own {
            post.out = true;
            post.unread_mention = false;
        }
        app.live(own, now);
        assert_eq!(app.chats[1].mentions, 3);
        // Reading the history leaves mentions: only their contents clear them.
        let peer = app.chats[1].peer.id;
        let read = Live::ReadInbox {
            peer,
            max_id: 22,
            unread: 0,
        };
        app.live(read, now);
        assert_eq!((app.chats[1].unread, app.chats[1].mentions), (0, 3));
        // Read on another device: the known id drops once.
        let contents = |ids: Vec<i32>| Live::Contents { channel: None, ids };
        app.live(contents(vec![20]), now);
        assert!(app.chats[1].mentions == 2 && !app.stale);
        app.live(contents(vec![20]), now);
        assert_eq!(app.chats[1].mentions, 2);
        app.stale = false;
        // Another channel's ids do not touch the group.
        let channel = grammers_session::types::PeerId::channel(5);
        app.live(
            Live::Contents {
                channel,
                ids: vec![1, 2],
            },
            now,
        );
        assert_eq!(app.chats[1].mentions, 2);
        // Unknown ids may be the seeded mentions, so the list reloads.
        app.live(contents(vec![7]), now);
        assert!(app.stale && app.chats[1].mentions == 2);
        // A reload started before a live mention keeps the live count.
        app.stale = false;
        app.since = app.bumps;
        app.live(mention(&app, 1, 30), now);
        let mut chats = fixture().chats;
        chats[1].mentions = 2;
        app.set_chats(chats);
        fn group(app: &App, peer: grammers_session::types::PeerId) -> &Chat {
            app.chats.iter().find(|c| c.peer.id == peer).unwrap()
        }
        assert_eq!(group(&app, peer).mentions, 3);
        assert!(group(&app, peer).mention_ids.contains(&30));
        // A later snapshot wins, and one without mentions forgets the ids.
        app.since = app.bumps;
        let mut chats = fixture().chats;
        chats[1].mentions = 1;
        chats[1].top = 30;
        app.set_chats(chats);
        assert_eq!(group(&app, peer).mentions, 1);
        app.since = app.bumps;
        let mut chats = fixture().chats;
        chats[1].top = 30;
        app.set_chats(chats);
        assert!(group(&app, peer).mentions == 0 && group(&app, peer).mention_ids.is_empty());
        // A read after the snapshot started survives it.
        let mut chats = fixture().chats;
        chats[1].mentions = 4;
        chats[1].top = 30;
        app.since = app.bumps;
        let i = app.find(peer).unwrap();
        app.chats[i].mentions = 1;
        app.chats[i].mention_ids.insert(31);
        app.live(contents(vec![31]), now);
        app.set_chats(chats);
        assert_eq!(group(&app, peer).mentions, 0);
        assert!(app.stale);
    }

    #[test]
    fn mention_and_unmuted_markers_and_counters() {
        let mut app = fixture();
        app.focus = Focus::Chats;
        // A muted chat still shows its mention, the unmuted unread group shows `!`.
        app.chats[3].info.muted = true;
        app.chats[3].unread = 1;
        app.chats[3].mentions = 1;
        app.rebuild_folders(None);
        let screen = render(&mut app, 96, 30);
        assert!(screen.contains("@ Книжный клуб"));
        assert!(screen.contains("! Скалолазание"));
        assert!(screen.contains("@1 упомин.  !1 со звуком"));
        // The counters cover every loaded chat, not just the current folder.
        app.folder = app
            .folders
            .iter()
            .position(|f| f.title == "Личные")
            .unwrap();
        let screen = render(&mut app, 96, 30);
        assert!(!screen.contains("Скалолазание") && screen.contains("@1 упомин.  !1 со звуком"));
        // Narrow lists keep only the marks.
        app.focus = Focus::Chats;
        let narrow = render(&mut app, 24, 20);
        assert!(narrow.contains("@1 !1") && !narrow.contains("упомин."));
        // A group without its own setting follows the muted default for groups.
        app.folder = 0;
        app.scopes.chats = true;
        app.chats[1].info.scoped = true;
        let screen = render(&mut app, 96, 30);
        assert!(!screen.contains("! Скалолазание") && !screen.contains("!1"));
        assert!(screen.contains("@1 упомин."));
        // Its own unmute beats the default.
        app.chats[1].info.scoped = false;
        assert!(render(&mut app, 96, 30).contains("! Скалолазание"));
        // Nothing unread, no counters and no marks.
        for chat in &mut app.chats {
            chat.unread = 0;
            chat.mentions = 0;
        }
        let screen = render(&mut app, 96, 30);
        assert!(!screen.contains("@") && !screen.contains("  ! ") && !screen.contains("упомин."));
        // English labels.
        let _en = crate::i18n::scoped(crate::i18n::Lang::En);
        app.chats[1].unread = 2;
        app.chats[2].mentions = 3;
        assert!(render(&mut app, 96, 30).contains("@1 mentions  !1 notifying"));
    }

    #[test]
    fn history_highlights_mentions_and_acknowledgement() {
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        assert_eq!(app.index(), Some(0));
        // Telegram counted one mention among messages the list already knew.
        app.chats[0].top = 4;
        app.chats[0].mentions = 1;
        let marked = |id, unread| Post {
            id,
            mentioned: true,
            unread_mention: unread,
            ..post("Анна", "@вы посмотрите")
        };
        let batch = |posts| crate::Batch {
            posts,
            more: false,
            emoji: Default::default(),
        };
        app.apply_history(batch(vec![
            marked(4, true),
            marked(3, true),
            marked(2, false),
            post("Анна", "Один"),
        ]));
        // Two marks seen in history raise the seeded count without counting it twice.
        assert_eq!(app.chats[0].mentions, 2);
        let screen = render(&mut app, 96, 30);
        assert!(screen.contains("@ Анна Зорина"));
        assert_eq!(screen.matches("@ Анна  ").count(), 3);
        assert!(screen.contains("Анна Зорина  @2"));
        assert!(screen.contains("m прочитать упоминание"));
        // Unread marks have their own colors: two in history, one in the list.
        let mut term = Terminal::new(TestBackend::new(96, 30)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        let cells = &term.backend().buffer().content;
        let chips = |bg| {
            (cells.iter())
                .filter(|c| c.symbol() == "@" && c.bg == bg)
                .count()
        };
        assert_eq!(chips(pal().warning), 3);
        // A later poll sees one read elsewhere.
        app.apply_history(batch(vec![marked(4, true), marked(3, false)]));
        assert_eq!(app.chats[0].mentions, 1);
        // The poll after a live read finds the open chat's post already cleared.
        assert!(app.live(
            crate::Live::Contents {
                channel: None,
                ids: vec![4]
            },
            now
        ));
        assert!(app.chats[0].mentions == 0 && !app.posts.as_ref().unwrap()[0].unread_mention);
        // An acknowledgement clears only its own message and renews the poll.
        app.posts.as_mut().unwrap()[0].unread_mention = true;
        app.posts.as_mut().unwrap()[1].unread_mention = true;
        app.chats[0].mention_ids.extend([4, 3]);
        app.chats[0].mentions = 2;
        let peer = app.chats[0].peer.id;
        app.acked(peer, 4, Ok(())).unwrap();
        assert!(app.repoll && !app.stale && app.chats[0].mentions == 1);
        let posts = app.posts.as_ref().unwrap();
        assert!(!posts[0].unread_mention && posts[1].unread_mention);
        assert_eq!(app.status, t().mention_done);
        // Read history stays as it was.
        assert_eq!((app.chats[0].unread, app.chats[0].read_until), (0, 0));
        // A failure or timeout keeps the mark, but the request may have gone through.
        app.repoll = false;
        let failed = app.acked(peer, 3, Err("timeout".into())).unwrap_err();
        assert!(failed.to_string().starts_with(t().mention_failed));
        assert!(app.repoll && app.stale && app.chats[0].mentions == 1);
        assert!(app.posts.as_ref().unwrap()[1].unread_mention);
        // A mention only Telegram's count knew about asks for a reload.
        app.stale = false;
        app.acked(peer, 9, Ok(())).unwrap();
        assert!(app.stale && app.chats[0].mentions == 1);
        // A live copy delivered after the acknowledgement, or an older poll, keeps it read.
        app.live(mention(&app, 0, 9), now);
        assert_eq!((app.chats[0].mentions, app.chats[0].top), (1, 9));
        app.apply_history(batch(vec![marked(9, true), marked(4, true)]));
        assert_eq!(app.chats[0].mentions, 1);
        // A genuinely new mention still counts.
        app.live(mention(&app, 0, 10), now);
        assert_eq!(app.chats[0].mentions, 2);
    }

    #[tokio::test]
    async fn mention_key_reads_only_the_selected_mention() {
        use crate::K;
        let client = test_client();
        let mut app = fixture();
        assert_eq!(app.normal_key(K::Char('ь')), K::Char('m'));
        // A chat with mentions elsewhere: the selected message has none, so nothing is sent.
        app.chats[0].mentions = 3;
        app.key(&client, K::Char('m')).await.unwrap();
        assert_eq!(app.status, t().no_mention);
        assert!(app.focus == Focus::History && app.chats[0].mentions == 3);
        // Voice, round and self-destructing messages stay unread.
        let post = &mut app.posts.as_mut().unwrap()[0];
        post.mentioned = true;
        post.unread_mention = true;
        post.fragile = true;
        app.status.clear();
        assert!(!render(&mut app, 96, 30).contains("m прочитать упоминание"));
        app.key(&client, K::Char('m')).await.unwrap();
        assert_eq!(app.status, t().mention_fragile);
        assert!(app.posts.as_ref().unwrap()[0].unread_mention);
        app.posts.as_mut().unwrap()[0].fragile = false;
        app.status.clear();
        assert!(render(&mut app, 96, 30).contains("m прочитать упоминание"));
        // Without an open chat the key does nothing.
        app.folders[0].rows.clear();
        assert_eq!(app.index(), None);
        app.key(&client, K::Char('m')).await.unwrap();
        assert_eq!(app.status, t().no_mention);
    }

    #[test]
    fn snapshot_count_survives_plain_live_messages() {
        let now = tokio::time::Instant::now();
        let mut app = fixture();
        let peer = app.chats[1].peer.id;
        fn group(app: &App, peer: grammers_session::types::PeerId) -> &Chat {
            app.chats.iter().find(|c| c.peer.id == peer).unwrap()
        }
        // An outdated count and ids the reload is about to correct.
        app.chats[1].mentions = 5;
        app.chats[1].mention_ids.extend([2, 3, 4]);
        app.chats[1].top = 4;
        app.since = app.bumps;
        // Plain live messages put the chat ahead of the snapshot.
        app.live(incoming(&app, 1, 40), now);
        let mut chats = fixture().chats;
        chats[1].mentions = 1;
        chats[1].top = 20;
        app.set_chats(chats);
        // The authoritative count wins; ids beyond it are no longer trusted.
        let chat = group(&app, peer);
        assert_eq!((chat.mentions, chat.top), (1, 40));
        assert!(chat.mention_ids.is_empty() && app.stale);
        // A live mention newer than the snapshot adds to its count.
        app.stale = false;
        app.since = app.bumps;
        let i = app.find(peer).unwrap();
        app.chats[i].mention_ids.insert(15);
        app.live(mention(&app, i, 41), now);
        let mut chats = fixture().chats;
        chats[1].mentions = 1;
        chats[1].top = 20;
        app.set_chats(chats);
        let chat = group(&app, peer);
        assert_eq!(chat.mentions, 2);
        assert_eq!(chat.mention_ids, [15, 41].into());
        // Known ids within a lower count are dropped together.
        app.since = app.bumps;
        let mut chats = fixture().chats;
        chats[1].mentions = 0;
        chats[1].top = 41;
        app.set_chats(chats);
        let chat = group(&app, peer);
        assert!(chat.mentions == 0 && chat.mention_ids.is_empty());
        // A live mention from before the snapshot started, missing from it, was deleted:
        // it goes even when the snapshot still counts other mentions.
        app.since = app.bumps;
        let i = app.find(peer).unwrap();
        app.live(mention(&app, i, 50), now);
        app.since = app.bumps;
        let mut chats = fixture().chats;
        chats[1].mentions = 2;
        chats[1].top = 45;
        app.set_chats(chats);
        let chat = group(&app, peer);
        assert_eq!((chat.mentions, chat.top), (2, 45));
        assert!(chat.mention_ids.is_empty());
    }

    #[test]
    fn notify_settings_follow_live_updates() {
        use crate::{Live, folders::Scope};
        use grammers_client::tl::{enums, types};
        let now = tokio::time::Instant::now();
        let settings = |mute_until| -> enums::PeerNotifySettings {
            types::PeerNotifySettings {
                show_previews: None,
                silent: None,
                mute_until,
                ios_sound: None,
                android_sound: None,
                other_sound: None,
                stories_muted: None,
                stories_hide_sender: None,
                stories_ios_sound: None,
                stories_android_sound: None,
                stories_other_sound: None,
            }
            .into()
        };
        let forever = Some(i32::MAX);
        let mut app = fixture();
        app.focus = Focus::Chats;
        assert!(render(&mut app, 96, 30).contains("! Скалолазание"));
        // The group mutes itself on another device.
        let peer = app.chats[1].peer.id;
        app.live(
            Live::Notify {
                peer,
                settings: settings(forever),
            },
            now,
        );
        assert!(app.chats[1].info.muted && !app.chats[1].info.scoped && app.dirty);
        assert!(!render(&mut app, 96, 30).contains("! Скалолазание"));
        // Back to the default of its scope, which then mutes all groups.
        app.live(
            Live::Notify {
                peer,
                settings: settings(None),
            },
            now,
        );
        assert!(!app.chats[1].info.muted && app.chats[1].info.scoped);
        assert!(render(&mut app, 96, 30).contains("! Скалолазание"));
        app.live(
            Live::NotifyScope {
                scope: Scope::Chats,
                settings: settings(forever),
            },
            now,
        );
        assert!(app.scopes.chats && !app.scopes.users);
        assert!(!render(&mut app, 96, 30).contains("! Скалолазание"));
        app.live(
            Live::NotifyScope {
                scope: Scope::Chats,
                settings: settings(Some(0)),
            },
            now,
        );
        assert!(!app.scopes.chats);
        // Unknown chats are ignored, but a reload in flight is followed by another.
        let stranger = grammers_session::types::PeerId::user(99).unwrap();
        app.live(
            Live::Notify {
                peer: stranger,
                settings: settings(forever),
            },
            now,
        );
        assert!(!app.stale);
        // The updates themselves map to these events.
        let raw = |peer| {
            crate::Live::from_update(grammers_client::update::Update::Raw(
                grammers_client::update::Raw {
                    raw: types::UpdateNotifySettings {
                        peer,
                        notify_settings: settings(forever),
                    }
                    .into(),
                    state: grammers_session::updates::State {
                        date: 0,
                        seq: 0,
                        message_box: None,
                    },
                },
            ))
        };
        let scope = raw(enums::NotifyPeer::NotifyBroadcasts);
        assert!(matches!(
            scope,
            Some(Live::NotifyScope {
                scope: Scope::Broadcasts,
                ..
            })
        ));
        let one = raw(types::NotifyPeer {
            peer: types::PeerUser { user_id: 1 }.into(),
        }
        .into());
        assert!(matches!(one, Some(Live::Notify { peer: p, .. }) if p == app.chats[0].peer.id));
    }

    #[test]
    fn message_during_a_read_stays_unread() {
        let mut app = fixture();
        let chat = &mut app.chats[1];
        (chat.unread, chat.top, chat.read_until) = (1, 100, 99);
        let receipt = app.whole_receipt(1);
        app.live(incoming(&app, 1, 101), tokio::time::Instant::now());
        app.confirm_read(receipt);
        assert_eq!((app.chats[1].unread, app.chats[1].read_until), (1, 100));
    }

    #[test]
    fn deleted_unread_or_last_message_reloads_the_list() {
        use crate::Live;
        let mut app = fixture();
        let now = tokio::time::Instant::now();
        let chat = &mut app.chats[1];
        (chat.unread, chat.top, chat.read_until) = (2, 102, 100);
        let mut stale = |channel, id| {
            app.stale = false;
            let ids = vec![id];
            app.live(Live::Deleted { channel, ids }, now);
            app.stale
        };
        assert!(stale(None, 101) && stale(None, 102));
        assert!(!stale(None, 50));
        // The same id in a channel is another message.
        assert!(!stale(PeerId::channel(7), 101));
        app.chats[1].unread = 0;
        app.stale = false;
        app.live(
            Live::Deleted {
                channel: None,
                ids: vec![102],
            },
            now,
        );
        assert!(app.stale);
    }

    #[tokio::test]
    async fn limit_counts_the_sent_text() {
        let mut app = fixture();
        app.focus = Focus::Write;
        app.editor = true;
        let link = format!("[слово](https://example.com/{}) ", "a".repeat(80));
        app.chats[0].draft.text = link.repeat(40);
        assert!(render(&mut app, 96, 30).contains(" 240/4096 "));
        // The offline client fails later than the length check.
        let error = app.send(&test_client(), 0).await.unwrap_err().to_string();
        assert_ne!(error, t().too_long);
        app.chats[0].draft.text = "я".repeat(4097);
        let error = app.send(&test_client(), 0).await.unwrap_err().to_string();
        assert_eq!(error, t().too_long);
    }
}
