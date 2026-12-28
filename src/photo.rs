use base64::{Engine, engine::general_purpose::STANDARD};
use grammers_client::{
    Client,
    media::{Downloadable, Media, PhotoSize},
};
use image::{DynamicImage, ImageReader, Limits};
use ratatui::prelude::*;
use std::io::{self, Cursor, Write};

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

pub async fn load(client: &Client, media: Media) -> super::Result<DynamicImage> {
    const MAX: usize = 12 * 1024 * 1024;
    let mut chunks = client.iter_download(&media);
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

pub fn kitty(
    out: &mut impl Write,
    photo: &DynamicImage,
    size: crossterm::terminal::WindowSize,
) -> io::Result<()> {
    let cw = u32::from(size.width / size.columns);
    let ch = u32::from(size.height / size.rows);
    let pixels = photo
        .thumbnail(u32::from(size.columns) * cw, u32::from(size.rows - 1) * ch)
        .into_rgb8();
    let (w, h) = pixels.dimensions();
    let x = (u32::from(size.columns) - w.div_ceil(cw)) / 2;
    let y = (u32::from(size.rows - 1) - h.div_ceil(ch)) / 2;
    write!(out, "\x1b7\x1b[{};{}H", y + 1, x + 1)?;
    // Kitty accepts up to 4096 base64 characters per chunk.
    let mut chunks = pixels.as_raw().chunks(3072).peekable();
    let mut first = true;
    while let Some(data) = chunks.next() {
        write!(out, "\x1b_G")?;
        if first {
            write!(out, "a=T,f=24,i=7419,q=2,C=1,s={w},v={h},")?;
            first = false;
        }
        write!(
            out,
            "m={};{}\x1b\\",
            u8::from(chunks.peek().is_some()),
            STANDARD.encode(data)
        )?;
    }
    out.write_all(b"\x1b8")?;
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
