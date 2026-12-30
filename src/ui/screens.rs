//! Draws the README screenshots from made-up chats. Run through `docs/screens.sh`.

use super::{tests, *};
use crate::{Reaction, folders::Kind, i18n, i18n::Lang};
use ratatui::{backend::TestBackend, buffer::Buffer};
use std::fmt::Write;

const W: f32 = 9.6;
const H: f32 = 21.0;
const PAD: f32 = 14.0;

fn hex(color: Color, fallback: Color) -> String {
    if matches!(color, Color::Rgb(..)) {
        color
    } else {
        fallback
    }
    .to_string()
}

fn size(buffer: &Buffer) -> (f32, f32) {
    (
        f32::from(buffer.area.width) * W + 2.0 * PAD,
        f32::from(buffer.area.height) * H + 2.0 * PAD,
    )
}

/// Every symbol gets its own position, so fallback fonts cannot shift the grid.
fn svg(buffer: &Buffer) -> String {
    let area = buffer.area;
    let (width, height) = size(buffer);
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" font-family="JetBrainsMono Nerd Font, monospace" font-size="16" shape-rendering="crispEdges"><rect width="100%" height="100%" rx="10" fill="{}"/>"#,
        hex(pal().base, pal().base)
    );
    let mut text = String::new();
    for y in 0..area.height {
        let mut x = 0;
        while x < area.width {
            let cell = &buffer[(x, y)];
            let symbol = cell.symbol();
            let cells = Span::raw(symbol).width().max(1) as u16;
            let (left, top) = (PAD + f32::from(x) * W, PAD + f32::from(y) * H);
            let (mut fg, mut bg) = (hex(cell.fg, pal().text), hex(cell.bg, pal().base));
            if cell.modifier.contains(Modifier::REVERSED) {
                std::mem::swap(&mut fg, &mut bg)
            }
            let mut rect = |top: f32, h: f32, fill: &str| {
                let w = f32::from(cells) * W;
                write!(
                    out,
                    r#"<rect x="{left}" y="{top}" width="{w}" height="{h}" fill="{fill}"/>"#
                )
                .unwrap()
            };
            rect(top, H, &bg);
            if symbol == "▀" {
                rect(top, H / 2.0, &fg)
            } else if !symbol.trim().is_empty() {
                let mut style = String::new();
                for (flag, css) in [
                    (Modifier::BOLD, r#" font-weight="bold""#),
                    (Modifier::ITALIC, r#" font-style="italic""#),
                    (Modifier::UNDERLINED, r#" text-decoration="underline""#),
                    (Modifier::CROSSED_OUT, r#" text-decoration="line-through""#),
                ] {
                    if cell.modifier.contains(flag) {
                        style += css
                    }
                }
                let symbol = symbol
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                let base = top + 16.0;
                write!(
                    text,
                    r#"<text x="{left}" y="{base}" fill="{fg}"{style}>{symbol}</text>"#
                )
                .unwrap()
            }
            x += cells
        }
    }
    out + &text + "</svg>"
}

/// An evening landscape in place of a photo.
fn landscape() -> image::DynamicImage {
    image::RgbImage::from_fn(76, 40, |x, y| {
        let (fx, fy) = (x as f32, y as f32);
        let sun = (fx - 50.0).hypot(fy - 19.0);
        let far = 25.0 - 5.0 * (fx / 9.0).sin() - 3.0 * (fx / 4.0 + 1.0).sin();
        let near = 32.0 - 4.0 * (fx / 13.0 + 2.0).sin();
        image::Rgb(if fy > near {
            [22, 38, 52]
        } else if fy > far {
            [58, 62, 98]
        } else if sun < 5.5 {
            [255, 226, 150]
        } else {
            let glow = (fy / 28.0).min(1.0);
            [
                (70.0 + 180.0 * glow) as u8,
                (60.0 + 80.0 * glow) as u8,
                (120.0 - 10.0 * glow) as u8,
            ]
        })
    })
    .into()
}

fn mock(ru: bool) -> App {
    let l = |en: &'static str, russian: &'static str| if ru { russian } else { en };
    let at = |minutes: i64| {
        // Today, or the interface would show dates instead of times.
        let today = jiff::Zoned::now().date().at(18, 40, 0, 0);
        today.in_tz("UTC").unwrap().timestamp() + jiff::SignedDuration::from_mins(minutes)
    };
    let me = l("You", "Вы");
    let anna = l("Anna", "Анна");
    let mut app = App {
        focus: Focus::History,
        ..App::default()
    };
    let rows = [
        (
            l("Anna Frost", "Анна Зорина"),
            "",
            l("See you at seven!", "Тогда до семи!"),
            Kind::Private,
            0,
            0,
        ),
        (
            l("Climbing", "Скалолазание"),
            l("Max", "Максим"),
            l("Who is in on Saturday?", "Кто идёт в субботу?"),
            Kind::Group,
            12,
            2,
        ),
        (
            l("Book club", "Книжный клуб"),
            l("Vera", "Вера"),
            l("Let's discuss on Thursday", "Обсудим в четверг"),
            Kind::Group,
            3,
            0,
        ),
        (
            l("Leo", "Лев"),
            me,
            l("Sent you the slides", "Отправил презентацию"),
            Kind::Private,
            0,
            0,
        ),
        (
            l("Rust Weekly", "Новости Rust"),
            "",
            l("What's new in this release", "Что нового в этом выпуске"),
            Kind::Channel,
            5,
            0,
        ),
    ];
    for (i, (title, sender, text, kind, unread, mentions)) in rows.into_iter().enumerate() {
        let mut last = tests::post(sender, text);
        last.out = sender == me;
        last.date = at(-(i as i64) * 17);
        let mut chat = tests::chat(i as i64 + 1, title, kind, last);
        chat.info.muted = i == 4;
        chat.unread = unread;
        chat.mentions = mentions;
        chat.read_out = 5;
        chat.opened = 5 - i as u64;
        app.chats.push(chat);
    }
    app.folders = crate::folders::build(&app.chats, &[], &app.scopes, None);
    let reaction = |emoji: &str| Reaction {
        emoji: emoji.into(),
        custom: None,
        count: 1,
        mine: true,
        paid: false,
    };
    let texts = [
        (
            anna,
            l(
                "Look at the view from the hill yesterday",
                "Смотри, какой вчера был вид с холма",
            ),
        ),
        (
            me,
            l(
                "Wow! Shall we go there **on Saturday**?",
                "Ого! Пойдём туда **в субботу**?",
            ),
        ),
        (
            anna,
            l(
                "Yes! Here is the plan:\n- meet at the station\n- walk up before sunset\n- tea from a thermos",
                "Да! План такой:\n- встречаемся на станции\n- поднимаемся до заката\n- чай из термоса",
            ),
        ),
        (
            me,
            l("Great, I'll bring the camera", "Отлично, захвачу камеру"),
        ),
        (anna, l("See you at seven!", "Тогда до семи!")),
    ];
    let mut posts: Vec<_> = texts
        .into_iter()
        .enumerate()
        .map(|(i, (sender, text))| {
            let mut post = tests::post(sender, text);
            post.id = i as i32 + 1;
            post.out = sender == me;
            post.date = at(i as i64 * 3 - 12);
            post
        })
        .collect();
    posts[0].preview = Some(landscape().into());
    posts[0].reactions = vec![reaction("🔥")];
    posts[2].reactions = vec![reaction("👍")];
    posts[3].reply = Some(Some(3));
    posts.reverse();
    app.posts = Some(posts);
    app
}

#[test]
#[ignore = "writes the README screenshots to $SCREENS"]
fn screens() {
    let dir = std::path::PathBuf::from(std::env::var_os("SCREENS").unwrap());
    let save = |name: &str, w, h, draw: &mut dyn FnMut(&mut Frame)| {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(draw).unwrap();
        let buffer = terminal.backend().buffer();
        let (width, height) = size(buffer);
        // docs/screens.sh takes the window size from the file name.
        let file = format!("{name}.{},{}.svg", width as u32, height as u32);
        std::fs::write(dir.join(file), svg(buffer)).unwrap();
    };
    for (lang, code, query) in [(Lang::En, "en", "clb"), (Lang::Ru, "ru", "кл")] {
        let _lang = i18n::scoped(lang);
        let mut app = mock(lang == Lang::Ru);
        save(&format!("chat.{code}"), 124, 36, &mut |f| app.draw(f));
        app.picker.open(app.focus, false, &app.chats, &app.folders);
        app.focus = Focus::Search;
        app.paste(query);
        save(&format!("search.{code}"), 112, 18, &mut |f| app.draw(f));
    }
    let text = "28.12.2026 18:45  ·  local-model  ·  Последние  ·  сообщений 48\n
[Риск] **Прогноз обещает дождь** в субботу после __16:00__.
[Важно] **Верёвку** нужно забрать у Максима до __пятницы__.
[Решение] Встречаемся **на станции** в __10:30__.
[Вопрос] **Кто возьмёт аптечку?**
[Инфо] Вера выложила фотографии с прошлой тренировки.";
    save("summary.ru", 92, 16, &mut |f| {
        summary(
            f,
            "Скалолазание",
            summary_text(text),
            t().hint_summary,
            &mut 0,
        )
    });
}
