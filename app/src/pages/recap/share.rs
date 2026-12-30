//! The pictures to share (9:16 and 1:1): the year's colors and pattern with the main numbers,
//! written as SVG and drawn with the toolkit's SVG renderer. The cover is laid on top afterwards.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::Cursor;
use std::sync::Arc;

use gpui::{
    AssetSource, DevicePixels, RenderImage, SharedString, SvgRenderer, SvgSize, SvgTextFont, size,
};
use image::{ImageFormat, RgbaImage, imageops};
use musify_core::i18n::format::format_number;
use musify_core::i18n::{t, t_with};
use musify_core::recap::RecapData;
use musify_core::recap::palette::{RecapPalette, pattern_for_year};
use musify_core::recap::patterns::{ShapeMode, Tone, pattern_shapes};

use super::slides::personality_name;

const WIDTH: u32 = 1080;
const MARGIN: f32 = 84.;
const INNER: f32 = WIDTH as f32 - MARGIN * 2.;
const COVER_RADIUS: f32 = 28.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Story,
    Square,
}

/// Where things are on a picture. Version 1 let the lists, the chip and the lower edge run into
/// each other, so these places are spread out again.
struct Layout {
    height: u32,
    footer: f32,
    /// Baseline and size.
    title: (f32, f32),
    minutes: (f32, f32),
    minutes_label: (f32, f32),
    song_y: f32,
    cover: f32,
    /// Size, line step, most lines, first baseline below `song_y`.
    song_title: (f32, f32, usize, f32),
    song_artist: f32,
    list_y: f32,
    /// First row below the label, step between rows, size.
    rows: (f32, f32, f32),
    /// How far the second list is below the first; 0 when they are side by side.
    second_list: f32,
    chip_y: f32,
    /// Height and size of the chip's text.
    chip: (f32, f32),
}

impl Format {
    fn layout(self) -> Layout {
        match self {
            Self::Story => Layout {
                height: 1920,
                footer: 150.,
                title: (280., 128.),
                minutes: (560., 230.),
                minutes_label: (630., 50.),
                song_y: 720.,
                cover: 320.,
                song_title: (62., 74., 3, 130.),
                song_artist: 38.,
                list_y: 1130.,
                rows: (62., 62., 40.),
                second_list: 270.,
                chip_y: 1758.,
                chip: (92., 44.),
            },
            Self::Square => Layout {
                height: 1080,
                footer: 120.,
                title: (215., 104.),
                minutes: (430., 170.),
                minutes_label: (486., 42.),
                song_y: 515.,
                cover: 240.,
                song_title: (48., 56., 2, 110.),
                song_artist: 34.,
                list_y: 822.,
                rows: (52., 48., 34.),
                second_list: 0.,
                chip_y: 1042.,
                chip: (68., 32.),
            },
        }
    }
}

/// The translated texts on a picture.
#[derive(Default)]
pub(super) struct Content {
    year: i32,
    title: String,
    minutes: String,
    minutes_label: String,
    song_label: String,
    /// Title and artist.
    song: Option<(String, String)>,
    artists_label: String,
    artists: Vec<String>,
    songs_label: String,
    songs: Vec<String>,
    genre: Option<String>,
    genre_label: String,
    personality: String,
    personality_label: String,
    footer: String,
}

pub(super) fn content(data: &RecapData) -> Content {
    let year = data.year.to_string();
    Content {
        year: data.year,
        title: t_with("recap.title", &[("year", year.into())]),
        minutes: format_number(data.minutes as f64),
        minutes_label: t("recap.share.minutesLabel"),
        song_label: t("recap.share.topSong"),
        song: data.top_songs.first().map(|song| {
            let artist = song.artist.clone().unwrap_or_default();
            (song.title.clone(), artist)
        }),
        artists_label: t("recap.share.topArtists"),
        artists: data.top_artists.iter().map(|r| r.title.clone()).collect(),
        songs_label: t("recap.share.topSongs"),
        songs: data.top_songs.iter().map(|r| r.title.clone()).collect(),
        genre: data.genres.first().map(|g| g.row.title.clone()),
        genre_label: t("recap.share.topGenre"),
        personality: personality_name(data.personality.id),
        personality_label: t("recap.share.personality"),
        footer: t("recap.share.footer"),
    }
}

pub(super) fn file_name(year: i32, format: Format) -> String {
    let format = match format {
        Format::Story => "story",
        Format::Square => "square",
    };
    format!("musify-recap-{year}-{format}.png")
}

/// The width of a text in a weight and size.
type Measure<'a> = dyn Fn(&str, u32, f32) -> f32 + 'a;

/// Shortens `text` with "…" until it fits.
fn ellipsize(fits: &dyn Fn(&str) -> bool, text: &str) -> String {
    if fits(text) {
        return text.to_owned();
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
    let cut = |end: usize| format!("{}…", text[..end].trim_end());
    // The longest beginning that fits; at least one character stays.
    let (mut low, mut high) = (0, ends.len().saturating_sub(1));
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fits(&cut(ends[middle])) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    cut(ends.get(low).copied().unwrap_or(0))
}

/// Breaks `text` into at most `max_lines` lines; what is left over ends in an ellipsis.
fn wrap_text(fits: &dyn Fn(&str) -> bool, text: &str, max_lines: usize) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for (i, word) in words.iter().enumerate() {
        let candidate = match line.is_empty() {
            true => (*word).to_owned(),
            false => format!("{line} {word}"),
        };
        if line.is_empty() || fits(&candidate) {
            line = candidate;
            continue;
        }
        // The last line takes all that remains and gets cut.
        if lines.len() + 1 == max_lines {
            line = format!("{line} {}", words[i..].join(" "));
            break;
        }
        lines.push(std::mem::replace(&mut line, (*word).to_owned()));
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines.iter().map(|line| ellipsize(fits, line)).collect()
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // XML allows no other control characters.
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

struct Page<'a> {
    svg: String,
    measure: &'a Measure<'a>,
}

impl Page<'_> {
    /// One line of text; a text wider than `max` is squeezed, like the canvas did.
    fn text(
        &mut self,
        text: &str,
        (x, y): (f32, f32),
        (weight, size): (u32, f32),
        color: u32,
        max: Option<f32>,
    ) {
        let squeeze = max
            .map(|max| (max, (self.measure)(text, weight, size)))
            .filter(|(max, width)| width > max)
            .map(|(max, width)| {
                let scale = max / width;
                format!(r#" transform="translate({x} 0) scale({scale} 1) translate(-{x} 0)""#)
            })
            .unwrap_or_default();
        let text = escape(text);
        let _ = write!(
            self.svg,
            r##"<text x="{x}" y="{y}" font-family="Figtree" font-weight="{weight}" font-size="{size}" fill="#{color:06x}"{squeeze}>{text}</text>"##
        );
    }

    fn fitting(&self, text: &str, weight: u32, size: f32, max: f32) -> String {
        ellipsize(&|t| (self.measure)(t, weight, size) <= max, text)
    }
}

/// The picture without the cover, which goes into the box at (`MARGIN`, `song_y`).
fn svg(format: Format, palette: &RecapPalette, content: &Content, measure: &Measure) -> String {
    let layout = format.layout();
    let (width, height) = (WIDTH as f32, layout.height as f32);
    let p = palette;
    let mut page = Page {
        svg: String::new(),
        measure,
    };
    let panel = format!(
        r##"fill="#{:06x}" fill-opacity="{}""##,
        p.panel.rgb, p.panel.alpha
    );
    let _ = write!(
        page.svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><defs><linearGradient id="bg" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="{x2}" y2="{height}"><stop offset="0" stop-color="#{from:06x}"/><stop offset="1" stop-color="#{to:06x}"/></linearGradient></defs><rect width="{width}" height="{height}" fill="url(#bg)"/><g transform="scale({scale})">"##,
        x2 = width * 0.45,
        from = p.bg_from,
        to = p.bg_to,
        scale = width / 100.,
    );
    // The same shapes as on screen, 100 units wide.
    let aspect = f64::from(height / width);
    for shape in pattern_shapes(pattern_for_year(content.year), content.year, aspect) {
        let color = match shape.tone {
            Tone::Ink => p.ink,
            Tone::Accent => p.accent,
        };
        let paint = match shape.mode {
            ShapeMode::Fill => format!(r##"fill="#{color:06x}""##),
            ShapeMode::Stroke => format!(
                r##"fill="none" stroke="#{color:06x}" stroke-width="{}" stroke-linecap="round""##,
                shape.width.unwrap_or(0.6)
            ),
        };
        let _ = write!(
            page.svg,
            r#"<path d="{}" {paint} opacity="{}"/>"#,
            shape.d, shape.opacity
        );
    }
    page.svg.push_str("</g>");

    let footer = content.footer.to_uppercase();
    page.text(
        &footer,
        (MARGIN, layout.footer),
        (700, 32.),
        p.ink_soft,
        None,
    );
    let (y, size) = layout.title;
    page.text(&content.title, (MARGIN, y), (800, size), p.ink, Some(INNER));
    let (y, size) = layout.minutes;
    page.text(
        &content.minutes,
        (MARGIN, y),
        (800, size),
        p.accent,
        Some(INNER),
    );
    let (y, size) = layout.minutes_label;
    page.text(
        &content.minutes_label,
        (MARGIN, y),
        (600, size),
        p.ink,
        Some(INNER),
    );

    let (song_y, cover) = (layout.song_y, layout.cover);
    let _ = write!(
        page.svg,
        r#"<rect x="{MARGIN}" y="{song_y}" width="{cover}" height="{cover}" rx="{COVER_RADIUS}" {panel}/>"#
    );
    let x = MARGIN + cover + 48.;
    let room = width - x - MARGIN;
    page.text(
        &content.song_label,
        (x, song_y + 52.),
        (700, 30.),
        p.ink_soft,
        Some(room),
    );
    if let Some((title, artist)) = &content.song {
        let (size, step, most, first) = layout.song_title;
        let lines = wrap_text(&|t| measure(t, 800, size) <= room, title, most);
        for (i, line) in lines.iter().enumerate() {
            let y = song_y + first + i as f32 * step;
            page.text(line, (x, y), (800, size), p.ink, None);
        }
        let y = song_y + first + lines.len() as f32 * step + 14.;
        let artist = page.fitting(artist, 500, layout.song_artist, room);
        page.text(&artist, (x, y), (500, layout.song_artist), p.ink_soft, None);
    }

    let column = match format {
        Format::Story => INNER,
        Format::Square => (INNER - 48.) / 2.,
    };
    let second = match format {
        Format::Story => (MARGIN, layout.list_y + layout.second_list),
        Format::Square => (MARGIN + column + 48., layout.list_y),
    };
    let (first, step, size) = layout.rows;
    for (label, items, (x, y)) in [
        (
            &content.artists_label,
            &content.artists,
            (MARGIN, layout.list_y),
        ),
        (&content.songs_label, &content.songs, second),
    ] {
        page.text(label, (x, y), (700, 32.), p.ink_soft, Some(column));
        for (i, item) in items.iter().take(3).enumerate() {
            let row = y + first + i as f32 * step;
            page.text(&(i + 1).to_string(), (x, row), (800, size), p.accent, None);
            let item = page.fitting(item, 600, size, column - 64.);
            page.text(&item, (x + 56., row), (600, size), p.ink, None);
        }
    }

    let (chip_height, chip_size) = layout.chip;
    let chip_width = (measure(&content.personality, 800, chip_size) + 80.).min(INNER);
    let chip_y = layout.chip_y;
    // The text's baseline sits a bit below the middle.
    let top = chip_y - chip_height / 2. - chip_size * 0.36;
    let _ = write!(
        page.svg,
        r#"<rect x="{MARGIN}" y="{top}" width="{chip_width}" height="{chip_height}" rx="{}" {panel}/>"#,
        chip_height / 2.
    );
    let name = page.fitting(&content.personality, 800, chip_size, chip_width - 80.);
    page.text(&name, (MARGIN + 40., chip_y), (800, chip_size), p.ink, None);
    if format == Format::Story {
        let label = &content.personality_label;
        page.text(
            label,
            (MARGIN, chip_y - 96.),
            (700, 30.),
            p.ink_soft,
            Some(INNER),
        );
        if let Some(genre) = &content.genre {
            let line = format!("{}: {genre}", content.genre_label);
            page.text(
                &line,
                (MARGIN, chip_y + 100.),
                (600, 36.),
                p.ink_soft,
                Some(INNER),
            );
        }
    }
    page.svg.push_str("</svg>");
    page.svg
}

/// The SVG renderer only knows the system's fonts and two files it asks the program for; those two
/// answers bring in the app's font (bold text takes the heavier, the rest the lighter one).
struct Fonts;

impl AssetSource for Fonts {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let font: &'static [u8] = if path.ends_with("IBMPlexSans-Regular.ttf") {
            include_bytes!("../../../../assets/fonts/Figtree-ExtraBold.ttf")
        } else if path.ends_with("Lilex-Regular.ttf") {
            include_bytes!("../../../../assets/fonts/Figtree-SemiBold.ttf")
        } else {
            return Ok(None);
        };
        Ok(Some(Cow::Borrowed(font)))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// Lays the cover into its box: the middle square of it, with round corners.
fn lay_cover(canvas: &mut RgbaImage, cover: &RgbaImage, x: u32, y: u32, edge: u32) {
    let short = cover.width().min(cover.height());
    if short == 0 {
        return;
    }
    let (left, top) = ((cover.width() - short) / 2, (cover.height() - short) / 2);
    let square = imageops::crop_imm(cover, left, top, short, short).to_image();
    let square = imageops::resize(&square, edge, edge, imageops::FilterType::CatmullRom);
    let radius = COVER_RADIUS.min(edge as f32 / 2.);
    for (column, row, pixel) in square.enumerate_pixels() {
        // Distance beyond the centers of the corner circles.
        let beyond = |at: u32| {
            let at = at as f32 + 0.5;
            (radius - at).max(at - (edge as f32 - radius)).max(0.)
        };
        let inside = (radius + 0.5 - beyond(column).hypot(beyond(row))).clamp(0., 1.);
        let alpha = inside * f32::from(pixel[3]) / 255.;
        let Some(under) = canvas.get_pixel_mut_checked(x + column, y + row) else {
            continue;
        };
        for i in 0..3 {
            let mixed = f32::from(under[i]) * (1. - alpha) + f32::from(pixel[i]) * alpha;
            under[i] = mixed.round() as u8;
        }
    }
}

/// The toolkit keeps pictures as BGRA.
fn rgba(image: &RenderImage) -> Option<RgbaImage> {
    let size = image.size(0);
    let mut bytes = image.as_bytes(0)?.to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    RgbaImage::from_raw(
        u32::try_from(size.width.0).ok()?,
        u32::try_from(size.height.0).ok()?,
        bytes,
    )
}

/// The PNG file of a picture; `None` if it can't be made. Takes a moment: not for the UI thread.
pub(super) fn render(
    format: Format,
    palette: &RecapPalette,
    content: &Content,
    cover: Option<Arc<RenderImage>>,
) -> Option<Vec<u8>> {
    let renderer = SvgRenderer::new(Arc::new(Fonts));
    let measure = |text: &str, weight: u32, size: f32| {
        let weight = weight.to_string();
        let font = SvgTextFont {
            family: "Figtree",
            size,
            weight: &weight,
            style: "normal",
        };
        renderer
            .measure_text_width(text, &font)
            .unwrap_or_else(|_| text.chars().count() as f32 * size * 0.55)
    };
    let layout = format.layout();
    let document = svg(format, palette, content, &measure);
    let parsed = renderer
        .parse_svg(document.as_bytes())
        .map_err(|error| log::warn!("cannot read the recap picture: {error}"))
        .ok()?;
    let full = size(
        DevicePixels(WIDTH as i32),
        DevicePixels(layout.height as i32),
    );
    let drawn = renderer
        .render_parsed(&parsed, SvgSize::ExactSize(full))
        .map_err(|error| log::warn!("cannot draw the recap picture: {error}"))
        .ok()?;
    let mut canvas = rgba(&drawn)?;
    if let Some(cover) = cover.as_deref().and_then(rgba) {
        let (x, y) = (MARGIN as u32, layout.song_y as u32);
        lay_cover(&mut canvas, &cover, x, y, layout.cover as u32);
    }
    let mut png = Cursor::new(Vec::new());
    canvas
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|error| log::warn!("cannot encode the recap picture: {error}"))
        .ok()?;
    Some(png.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn narrow(limit: usize) -> impl Fn(&str) -> bool {
        move |text: &str| text.chars().count() <= limit
    }

    #[test]
    fn words_are_kept_whole() {
        // Version 1 split at the letter "s".
        assert_eq!(wrap_text(&narrow(6), "Lost stars", 4), ["Lost", "stars"]);
        assert_eq!(
            wrap_text(&narrow(5), "one two three four", 2),
            ["one", "two…"]
        );
        assert_eq!(wrap_text(&narrow(5), "", 2), Vec::<String>::new());
    }

    #[test]
    fn long_texts_end_in_an_ellipsis() {
        assert_eq!(ellipsize(&narrow(10), "short"), "short");
        assert_eq!(ellipsize(&narrow(5), "Überlänge"), "Über…");
        assert_eq!(ellipsize(&narrow(0), "ab"), "a…");
    }

    #[test]
    fn nothing_runs_into_anything() {
        for format in [Format::Story, Format::Square] {
            let l = format.layout();
            let (size, step, most, first) = l.song_title;
            let artist = l.song_y + first + most as f32 * step + 14.;
            assert!(artist < l.list_y - 30., "{format:?}: song and lists");
            assert!(first - size > 52., "{format:?}: song label and title");
            let last_row = l.list_y + l.second_list + l.rows.0 + 2. * l.rows.1;
            let chip_top = l.chip_y - l.chip.0 / 2. - l.chip.1 * 0.36;
            let above_chip = match format {
                // The story has a label above the chip.
                Format::Story => l.chip_y - 96. - 30.,
                Format::Square => chip_top,
            };
            assert!(last_row + 10. < above_chip, "{format:?}: lists and chip");
            assert!(chip_top + l.chip.0 < l.height as f32, "{format:?}: edge");
        }
    }

    #[test]
    fn texts_are_escaped_and_the_picture_is_complete() {
        let content = Content {
            year: 2026,
            title: "A <&> B".to_owned(),
            song: Some(("Song".to_owned(), "Artist".to_owned())),
            ..Content::default()
        };
        let palette = musify_core::recap::palette::palette_for_year(2026);
        let measure = |text: &str, _: u32, size: f32| text.len() as f32 * size / 2.;
        let out = svg(Format::Square, &palette, &content, &measure);
        assert!(out.contains("A &lt;&amp;&gt; B"));
        assert!(out.ends_with("</svg>"));
        assert_eq!(
            file_name(2026, Format::Story),
            "musify-recap-2026-story.png"
        );
    }
}
