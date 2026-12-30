use base64::{Engine, engine::general_purpose::STANDARD};
use grammers_client::{
    Client,
    media::{Downloadable, Media, PhotoSize},
};
use image::{DynamicImage, ImageReader, Limits};
use ratatui::prelude::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Cursor, Write},
};

/// Largest preview in the chat, in cells.
pub const COLUMNS: u16 = 38;
pub const ROWS: u16 = 9;

pub fn supported(media: &Media) -> bool {
    match media {
        Media::Photo(_) => true,
        Media::Document(doc) => matches!(
            doc.mime_type(),
            Some("image/jpeg" | "image/png" | "image/webp")
        ),
        _ => false,
    }
}

pub fn preview(media: &Media) -> Option<DynamicImage> {
    let thumbs = match media {
        Media::Photo(p) if !p.is_spoiler() && p.ttl_seconds().is_none() => p.thumbs(),
        Media::Document(d) if !d.is_spoiler() && d.raw.ttl_seconds.is_none() => d.thumbs(),
        _ => return None,
    };
    thumbs
        .iter()
        .filter(|t| matches!(t, PhotoSize::Cached(_) | PhotoSize::Stripped(_)))
        .filter_map(Downloadable::to_data)
        .find_map(|bytes| decode(bytes).ok())
        .map(|image| image.thumbnail(96, 96))
}

pub fn id(media: &Media) -> Option<i64> {
    match media {
        Media::Photo(p) => Some(p.id()),
        Media::Document(d) => Some(d.id()),
        _ => None,
    }
}

/// Downloads a preview sharp enough for native graphics. The one inside the message is 40 px wide.
pub async fn sharp(client: Client, media: Media) -> super::Result<DynamicImage> {
    let thumbs = match &media {
        Media::Photo(p) => p.thumbs(),
        Media::Document(d) => d.thumbs(),
        _ => vec![],
    };
    let thumb = ["x", "m"]
        .iter()
        .find_map(|kind| {
            thumbs.iter().find(|t| {
                matches!(t, PhotoSize::Size(_) | PhotoSize::Progressive(_))
                    && t.photo_type() == *kind
            })
        })
        .ok_or(crate::i18n::t().thumbnail_only)?;
    Ok(shrink(&load(&client, thumb).await?))
}

/// Keeps only the pixels a preview can show.
pub fn shrink(image: &DynamicImage) -> DynamicImage {
    let (cw, ch) = kitty_size().map_or((2, 10), |s| cell(&s));
    let (w, h) = (u32::from(COLUMNS) * cw, u32::from(ROWS) * ch);
    if image.width() <= w && image.height() <= h {
        return image.clone();
    }
    image.thumbnail(w, h)
}

pub async fn load(client: &Client, media: &impl Downloadable) -> super::Result<DynamicImage> {
    const MAX: usize = 12 * 1024 * 1024;
    let mut chunks = client.iter_download(media);
    let mut bytes = Vec::new();
    while let Some(chunk) = chunks.next().await? {
        if bytes.len() + chunk.len() > MAX {
            return Err(crate::i18n::t().image_too_big.into());
        }
        bytes.extend(chunk);
    }
    Ok(tokio::task::spawn_blocking(move || decode(bytes)).await??)
}

fn decode(bytes: Vec<u8>) -> image::ImageResult<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader.decode()
}

pub fn lines(photo: &DynamicImage, width: u16, height: u16) -> Vec<Line<'static>> {
    if width == 0 || height == 0 {
        return vec![];
    }
    if let Some(lines) = INLINE.with_borrow_mut(|inline| {
        // A failed write also fails the frame that follows it.
        inline.lines(&mut io::stdout().lock(), photo, width, height)
    }) {
        return lines;
    }
    let pixels = photo
        .thumbnail(width.into(), u32::from(height) * 2)
        .into_rgb8();
    (0..pixels.height())
        .step_by(2)
        .map(|y| {
            Line::from(
                (0..pixels.width())
                    .map(|x| {
                        let color = |row| {
                            let [r, g, b] = pixels.get_pixel(x, row).0;
                            Color::Rgb(r, g, b)
                        };
                        "▀".fg(color(y)).bg(color((y + 1).min(pixels.height() - 1)))
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

pub fn draw(frame: &mut Frame, area: Rect, photo: &DynamicImage) {
    let lines = lines(photo, area.width, area.height);
    let top = area.y + (area.height - lines.len() as u16) / 2;
    for (i, line) in lines.into_iter().enumerate() {
        frame.render_widget(
            line.centered(),
            Rect::new(area.x, top + i as u16, area.width, 1),
        )
    }
}

/// herdr hides Kitty's `TERM` from its panes but passes the graphics through.
// shortcut: herdr with `kitty_graphics = false` shows no photo, query the terminal if that matters.
fn native(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    var("TMUX").is_none()
        && (var("TERM").is_some_and(|term| term == "xterm-kitty")
            || var("HERDR_ENV").is_some() && var("KITTY_PID").is_some())
}

pub fn kitty_size() -> Option<crossterm::terminal::WindowSize> {
    if !native(|name| std::env::var_os(name)) {
        return None;
    }
    crossterm::terminal::window_size()
        .ok()
        .filter(|s| s.columns > 0 && s.rows > 1 && s.width >= s.columns && s.height >= s.rows)
}

/// Width and height of a cell in pixels.
fn cell(size: &crossterm::terminal::WindowSize) -> (u32, u32) {
    (
        u32::from(size.width / size.columns),
        u32::from(size.height / size.rows),
    )
}

/// Kitty's row and column marks, the start of its `rowcolumn-diacritics.txt`.
const MARKS: [char; COLUMNS as usize] = [
    '\u{305}', '\u{30d}', '\u{30e}', '\u{310}', '\u{312}', '\u{33d}', '\u{33e}', '\u{33f}',
    '\u{346}', '\u{34a}', '\u{34b}', '\u{34c}', '\u{350}', '\u{351}', '\u{352}', '\u{357}',
    '\u{35b}', '\u{363}', '\u{364}', '\u{365}', '\u{366}', '\u{367}', '\u{368}', '\u{369}',
    '\u{36a}', '\u{36b}', '\u{36c}', '\u{36d}', '\u{36e}', '\u{36f}', '\u{483}', '\u{484}',
    '\u{485}', '\u{486}', '\u{487}', '\u{592}', '\u{593}', '\u{594}',
];

/// Previews inside the text: Kitty puts a picture in place of special characters,
/// so scrolling, clipping and popups treat it as ordinary cells.
#[derive(Default)]
struct Inline {
    /// Cell size, or nothing in a terminal without native graphics.
    cell: Option<(u32, u32)>,
    /// Pictures the terminal holds: size in cells and whether this frame uses them.
    sent: HashMap<u32, (u16, u16, bool)>,
}

thread_local! {
    // Drawing never leaves the main thread.
    static INLINE: RefCell<Inline> = RefCell::default();
}

impl Inline {
    fn lines(
        &mut self,
        out: &mut impl Write,
        photo: &DynamicImage,
        width: u16,
        height: u16,
    ) -> Option<Vec<Line<'static>>> {
        let (cw, ch) = self.cell?;
        let (width, height) = (width.min(COLUMNS), height.min(COLUMNS));
        let (w, h) = (photo.width() as f32, photo.height() as f32);
        let (cw32, ch32) = (cw as f32, ch as f32);
        let scale = (f32::from(width) * cw32 / w).min(f32::from(height) * ch32 / h);
        let columns = ((w * scale / cw32).round() as u16).clamp(1, width);
        let rows = ((h * scale / ch32).round() as u16).clamp(1, height);
        let mut hash = DefaultHasher::new();
        photo.as_bytes().hash(&mut hash);
        // The text color carries 24 bits. The high bit keeps clear of the full screen photo's id.
        let id = hash.finish() as u32 & 0xff_ffff | 0x80_0000;
        if !matches!(self.sent.get(&id), Some(&(c, r, _)) if (c, r) == (columns, rows)) {
            let pixels = photo
                .resize_exact(
                    u32::from(columns) * cw,
                    u32::from(rows) * ch,
                    image::imageops::FilterType::Triangle,
                )
                .into_rgb8();
            let place = format!("i={id},U=1,c={columns},r={rows}");
            let _ = transmit(out, &place, &pixels);
        }
        self.sent.insert(id, (columns, rows, true));
        let color = Color::from_u32(id);
        let mark = |i: u16| MARKS[usize::from(i)];
        Some(
            (0..rows)
                .map(|y| {
                    (0..columns)
                        .map(|x| format!("\u{10eeee}{}{}", mark(y), mark(x)).fg(color))
                        .collect()
                })
                .collect(),
        )
    }

    /// Frees the pictures the last frame did not use.
    fn sweep(&mut self, out: &mut impl Write) -> io::Result<()> {
        for (id, _) in self.sent.extract_if(|_, sent| !sent.2) {
            write!(out, "\x1b_Ga=d,d=I,i={id},q=2;\x1b\\")?;
        }
        out.flush()
    }
}

/// Call before drawing a frame, with the window size if the terminal has native graphics.
pub fn begin(size: Option<&crossterm::terminal::WindowSize>) {
    INLINE.with_borrow_mut(|inline| {
        inline.cell = size.map(cell);
        inline.sent.values_mut().for_each(|sent| sent.2 = false);
    })
}

/// Call after drawing a frame.
pub fn sweep() -> io::Result<()> {
    INLINE.with_borrow_mut(|inline| inline.sweep(&mut io::stdout().lock()))
}

pub fn kitty(
    out: &mut impl Write,
    photo: &DynamicImage,
    size: crossterm::terminal::WindowSize,
) -> io::Result<()> {
    let (cw, ch) = cell(&size);
    let pixels = photo
        .thumbnail(u32::from(size.columns) * cw, u32::from(size.rows - 1) * ch)
        .into_rgb8();
    let (w, h) = pixels.dimensions();
    let x = (u32::from(size.columns) - w.div_ceil(cw)) / 2;
    let y = (u32::from(size.rows - 1) - h.div_ceil(ch)) / 2;
    write!(out, "\x1b7\x1b[{};{}H", y + 1, x + 1)?;
    transmit(out, "i=7419", &pixels)?;
    out.write_all(b"\x1b8")?;
    out.flush()
}

/// Sends the picture and shows it as `place` says.
fn transmit(out: &mut impl Write, place: &str, pixels: &image::RgbImage) -> io::Result<()> {
    let (w, h) = pixels.dimensions();
    // Kitty accepts up to 4096 base64 characters per chunk.
    let mut chunks = pixels.as_raw().chunks(3072).peekable();
    let mut head = format!("a=T,f=24,{place},q=2,C=1,s={w},v={h},");
    while let Some(data) = chunks.next() {
        let more = u8::from(chunks.peek().is_some());
        write!(out, "\x1b_G{head}m={more};{}\x1b\\", STANDARD.encode(data))?;
        head.clear();
    }
    out.flush()
}

pub fn clear_kitty() -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(b"\x1b_Ga=d,d=I,i=7419,q=2;\x1b\\")?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_terminals() {
        let check = |vars: &[(&str, &str)]| {
            native(|name| vars.iter().find(|v| v.0 == name).map(|v| v.1.into()))
        };
        let term = ("TERM", "xterm-256color");
        assert!(check(&[("TERM", "xterm-kitty")]));
        assert!(!check(&[("TERM", "xterm-kitty"), ("TMUX", "x")]));
        assert!(check(&[term, ("HERDR_ENV", "1"), ("KITTY_PID", "1")]));
        assert!(!check(&[term, ("HERDR_ENV", "1")]));
        assert!(!check(&[term, ("KITTY_PID", "1")]));
    }

    #[test]
    fn inline_previews() {
        let mut inline = Inline::default();
        let photo = DynamicImage::new_rgb8(400, 200);
        let mut out = Vec::new();
        assert!(inline.lines(&mut out, &photo, 38, 9).is_none() && out.is_empty());

        inline.cell = Some((10, 20));
        let lines = inline.lines(&mut out, &photo, 38, 9).unwrap();
        assert_eq!((lines.len(), lines[0].width()), (9, 36));
        let sent = String::from_utf8_lossy(&out).into_owned();
        assert!(sent.contains("U=1,c=36,r=9") && sent.contains("s=360,v=180"));
        // Wrapping keeps every cell with its marks.
        let mut term = Terminal::new(ratatui::backend::TestBackend::new(36, 9)).unwrap();
        let text =
            ratatui::widgets::Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: false });
        term.draw(|f| f.render_widget(text, f.area())).unwrap();
        let last = &term.backend().buffer()[(35, 8)];
        assert_eq!(
            last.symbol(),
            format!("\u{10eeee}{}{}", MARKS[8], MARKS[35])
        );
        let id = *inline.sent.keys().next().unwrap();
        assert_eq!(last.fg, Color::from_u32(id));

        // The same picture is sent once and freed when a frame goes without it.
        out.clear();
        inline.lines(&mut out, &photo, 38, 9).unwrap();
        inline.sweep(&mut out).unwrap();
        assert!(out.is_empty());
        inline.sent.get_mut(&id).unwrap().2 = false;
        inline.sweep(&mut out).unwrap();
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains(&format!("d=I,i={id}"))
        );
        assert!(inline.sent.is_empty());
    }

    #[test]
    fn kitty_chunks() {
        let size = crossterm::terminal::WindowSize {
            columns: 80,
            rows: 25,
            width: 640,
            height: 400,
        };
        let mut out = Vec::new();
        let image = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            64,
            64,
            image::Rgb([12, 34, 56]),
        ));
        kitty(&mut out, &image, size).unwrap();
        let data = String::from_utf8(out).unwrap();
        let mut bytes = Vec::new();
        for part in data.split("\x1b_G").skip(1) {
            let payload = part
                .split_once(';')
                .unwrap()
                .1
                .split_once("\x1b\\")
                .unwrap()
                .0;
            assert!(payload.len() <= 4096);
            bytes.extend(STANDARD.decode(payload).unwrap());
        }
        assert_eq!(bytes.len(), 384 * 384 * 3);
        assert!(bytes == image.thumbnail(640, 384).into_rgb8().into_raw());
    }

    #[test]
    fn png_uses_both_halves_of_cell() {
        let mut bytes = Cursor::new(Vec::new());
        let pixels = image::RgbImage::from_raw(1, 2, vec![255, 0, 0, 0, 0, 255]).unwrap();
        pixels
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let photo = decode(bytes.into_inner()).unwrap();
        let mut term = Terminal::new(ratatui::backend::TestBackend::new(1, 1)).unwrap();
        term.draw(|f| draw(f, f.area(), &photo)).unwrap();
        let cell = &term.backend().buffer()[(0, 0)];
        assert_eq!(cell.symbol(), "▀");
        assert_eq!(cell.fg, Color::Rgb(255, 0, 0));
        assert_eq!(cell.bg, Color::Rgb(0, 0, 255));
    }
}
