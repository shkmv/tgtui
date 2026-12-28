//! Turns the Markdown of a draft into Telegram text and formatting entities.
use grammers_client::tl::{enums::MessageEntity as E, types};
use pulldown_cmark::{CodeBlockKind, Event, LinkType, Options, Parser, Tag};
use std::ops::Range;

enum Kind {
    Bold,
    Italic,
    Strike,
    Code,
    Pre(String),
    Link(String),
    Quote,
}

/// Only the markers of recognized formatting are removed. Everything else, such as list
/// signs, line breaks, backslashes and unsupported Markdown, stays as typed.
pub fn outgoing(source: &str) -> (String, Vec<E>) {
    let mut found: Vec<(Kind, Range<usize>)> = Vec::new();
    let mut cut: Vec<Range<usize>> = Vec::new();
    // Open tags with their source range and the range of what is inside.
    let mut open: Vec<(Tag, Range<usize>, Option<Range<usize>>)> = Vec::new();
    for (event, range) in Parser::new_ext(source, Options::ENABLE_STRIKETHROUGH).into_offset_iter()
    {
        match event {
            Event::Start(tag) => {
                open.push((tag, range, None));
                continue;
            }
            Event::End(_) => {
                if let Some((tag, range, inner)) = open.pop() {
                    let nested = (open.iter()).any(|o| matches!(o.0, Tag::BlockQuote(_)));
                    convert(source, tag, &range, inner, nested, &mut found, &mut cut)
                }
            }
            Event::Code(_) => {
                let code = &source[range.clone()];
                let ticks = code.len() - code.trim_start_matches('`').len();
                let inner = range.start + ticks..range.end - ticks;
                cut.extend([range.start..inner.start, inner.end..range.end]);
                found.push((Kind::Code, inner))
            }
            _ => {}
        }
        if let Some((.., inner)) = open.last_mut() {
            let start = inner.as_ref().map_or(range.start, |i| i.start);
            *inner = Some(start..range.end)
        }
    }

    let mut keep = vec![true; source.len()];
    for range in cut {
        keep[range].fill(false)
    }
    let mut text = String::new();
    // UTF-16 offset in `text` of every byte of `source`, as Telegram counts them.
    let mut at = vec![0; source.len() + 1];
    let mut offset = 0;
    for (i, c) in source.char_indices() {
        at[i] = offset;
        if keep[i] {
            text.push(c);
            offset += c.len_utf16() as i32
        }
    }
    at[source.len()] = offset;
    let mut entities: Vec<E> = found
        .into_iter()
        .filter_map(|(kind, range)| {
            let offset = at[range.start];
            let length = at[range.end] - offset;
            (length > 0).then(|| match kind {
                Kind::Bold => types::MessageEntityBold { offset, length }.into(),
                Kind::Italic => types::MessageEntityItalic { offset, length }.into(),
                Kind::Strike => types::MessageEntityStrike { offset, length }.into(),
                Kind::Code => types::MessageEntityCode { offset, length }.into(),
                Kind::Pre(language) => types::MessageEntityPre {
                    offset,
                    length,
                    language,
                }
                .into(),
                Kind::Link(url) => types::MessageEntityTextUrl {
                    offset,
                    length,
                    url,
                }
                .into(),
                Kind::Quote => types::MessageEntityBlockquote {
                    collapsed: false,
                    offset,
                    length,
                }
                .into(),
            })
        })
        .collect();
    entities.sort_by_key(|e| (e.offset(), -e.length()));
    (text, entities)
}

fn convert(
    source: &str,
    tag: Tag,
    range: &Range<usize>,
    inner: Option<Range<usize>>,
    nested: bool,
    found: &mut Vec<(Kind, Range<usize>)>,
    cut: &mut Vec<Range<usize>>,
) {
    let whole = &source[range.clone()];
    let mut wrap = |kind, inner: Range<usize>| {
        cut.extend([range.start..inner.start, inner.end..range.end]);
        found.push((kind, inner))
    };
    match tag {
        Tag::Strong | Tag::Emphasis | Tag::Strikethrough => {
            // `2*3 или 3*4` is arithmetic, not emphasis, as in the history.
            let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            if word(source[..range.start].chars().next_back())
                || word(source[range.end..].chars().next())
            {
                return;
            }
            let (kind, n) = match tag {
                Tag::Strong => (Kind::Bold, 2),
                Tag::Emphasis => (Kind::Italic, 1),
                _ => (Kind::Strike, if whole.starts_with("~~") { 2 } else { 1 }),
            };
            wrap(kind, range.start + n..range.end - n)
        }
        // Telegram has no headings, so they become bold.
        Tag::Heading { .. } if whole.starts_with('#') => {
            if let Some(inner) = inner {
                let title = whole.trim_start_matches('#').trim_start();
                let start = range.end - title.len();
                let end = range.start + whole.trim_end().len();
                cut.extend([range.start..start, inner.end..end.max(inner.end)]);
                found.push((Kind::Bold, start..inner.end))
            }
        }
        // Telegram drops links to other addresses, which would lose the address.
        Tag::Link {
            link_type: LinkType::Inline,
            dest_url,
            ..
        } if web(&dest_url) => {
            if let Some(inner) = inner {
                wrap(
                    Kind::Link(dest_url.into_string()),
                    range.start + 1..inner.end,
                )
            }
        }
        // Telegram keeps one word, the language. Other words there would be lost.
        Tag::CodeBlock(CodeBlockKind::Fenced(info)) if !info.contains(char::is_whitespace) => {
            if let Some(inner) = inner.filter(|i| !source[i.clone()].trim().is_empty()) {
                let code = source[inner.clone()].trim_end_matches('\n').len();
                let end = range.start + whole.trim_end_matches('\n').len();
                let last = inner.start + code;
                cut.extend([range.start..inner.start, last..end.max(last)]);
                found.push((Kind::Pre(info.into_string()), inner.start..last))
            }
        }
        // Telegram quotes do not nest, inner `>` signs stay as typed.
        Tag::BlockQuote(_) if !nested && inner.is_some() => {
            let mut quote: Option<Range<usize>> = None;
            let mut start = range.start;
            for line in whole.split_inclusive('\n') {
                let end = start + line.trim_end_matches('\n').len();
                let body = line.trim_start();
                if let Some(rest) = body.strip_prefix('>') {
                    let rest = rest.strip_prefix(' ').unwrap_or(rest);
                    cut.push(start..start + line.len() - rest.len());
                    quote = Some(quote.map_or(start, |q| q.start)..end)
                } else if let Some(quote) = quote.take() {
                    // An answer typed right under a quote is not a part of it.
                    found.push((Kind::Quote, quote))
                }
                start += line.len()
            }
            found.extend(quote.map(|q| (Kind::Quote, q)))
        }
        _ => {}
    }
}

fn web(url: &str) -> bool {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| host.contains('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sent text and each entity as its name and the text it covers.
    fn sent(source: &str) -> (String, Vec<(&'static str, String)>) {
        let (text, entities) = outgoing(source);
        let units: Vec<u16> = text.encode_utf16().collect();
        let entities = entities
            .iter()
            .map(|e| {
                let name = match e {
                    E::Bold(_) => "bold",
                    E::Italic(_) => "italic",
                    E::Strike(_) => "strike",
                    E::Code(_) => "code",
                    E::Pre(_) => "pre",
                    E::TextUrl(_) => "link",
                    E::Blockquote(_) => "quote",
                    _ => "other",
                };
                let start = e.offset() as usize;
                let part = &units[start..start + e.length() as usize];
                (name, String::from_utf16(part).unwrap())
            })
            .collect();
        (text, entities)
    }

    #[test]
    fn formatting_becomes_entities() {
        for (source, text, entities) in [
            (
                "🦀 **жирный *оба*** ~~нет~~ `a*b`\n- пункт",
                "🦀 жирный оба нет a*b\n- пункт",
                vec![
                    ("bold", "жирный оба"),
                    ("italic", "оба"),
                    ("strike", "нет"),
                    ("code", "a*b"),
                ],
            ),
            (
                "## План ##\n\n[**сайт**](https://e.com \"t\")!",
                "План\n\nсайт!",
                vec![("bold", "План"), ("bold", "сайт"), ("link", "сайт")],
            ),
            (
                "до\n```rust\nfn a() {\n\n    b\n}\n```\nпосле",
                "до\nfn a() {\n\n    b\n}\nпосле",
                vec![("pre", "fn a() {\n\n    b\n}")],
            ),
            (
                "> раз\n> **два**\nответ",
                "раз\nдва\nответ",
                vec![("quote", "раз\nдва"), ("bold", "два")],
            ),
            (
                "> ```\n> код\n> ```\n\nконец",
                "код\n\nконец",
                vec![("pre", "код"), ("quote", "код")],
            ),
            ("> а\n> > б", "а\n> б", vec![("quote", "а\n> б")]),
        ] {
            let entities: Vec<_> = (entities.into_iter())
                .map(|(name, part)| (name, part.to_string()))
                .collect();
            assert_eq!(sent(source), (text.into(), entities), "{source:?}");
        }
    }

    #[test]
    fn everything_else_is_sent_as_typed() {
        for text in [
            "Привет!\n\n\nКак дела?  \n   отступ",
            "2*3 или 3*4, snake_case_name, C:\\_ok_",
            "¯\\_(ツ)_/¯ &amp; <b>html</b>",
            "[x](file.txt) [y](http://localhost) ![z](https://e.com/a.png)",
            "<https://e.com> [1]\n\n[1]: https://e.com",
            "    код отступом\n\nИтог\n---",
            "#",
            ">",
            "```\n```",
            "```текст\n\n",
            "```let x = 1;\nкод\n```",
            "```",
            "**незакрыто",
            "",
        ] {
            assert_eq!(sent(text), (text.into(), vec![]), "{text:?}");
        }
    }

    /// Drafts are arbitrary, so no mix of markers may panic or lose letters.
    #[test]
    fn random_markup_keeps_letters() {
        let parts = [
            "*",
            "**",
            "_",
            "~~",
            "`",
            "```",
            "\n",
            "\n\n",
            "> ",
            ">",
            "# ",
            "- ",
            "1. ",
            "[",
            "](",
            "https://e.com",
            ")",
            "\\",
            " ",
            "    ",
            "\t",
            "я",
            "🦀",
            "a",
            "<",
            "&amp;",
            "\r\n",
        ];
        let mut seed = 1u64;
        for _ in 0..20_000 {
            let mut source = String::new();
            for _ in 0..14 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                source.push_str(parts[(seed % parts.len() as u64) as usize])
            }
            let (text, entities) = outgoing(&source);
            let length = text.encode_utf16().count() as i32;
            for e in &entities {
                assert!(
                    e.length() > 0 && e.offset() + e.length() <= length,
                    "{source:?}"
                );
            }
            let letters = |s: &str| s.matches(['я', '🦀']).count();
            let info = entities
                .iter()
                .any(|e| matches!(e, E::Pre(_) | E::TextUrl(_)));
            assert!(
                info || letters(&text) == letters(&source),
                "{source:?} {text:?}"
            );
        }
    }
}
