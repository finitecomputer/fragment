//! A fragment on a phone's home screen (FIN-870, a prototype): the page of
//! its own origin that a person adds it from (`__add`), the manifest that
//! page names (`__app.webmanifest`), and the icon the phone shows
//! (`__app-icon-<px>.png`).
//!
//! The icon is made here, whole and opaque: a phone fills a transparent
//! one's nothing with its own colour. The fragment's icon (icon.rs, an
//! object on nothing) sits on a plain tile; without one, the shell's glyph
//! in its colour (cell/shell/icons.js `appIcon`, whose colours these are).
//! The page carries iOS's inline (`data:`): asked for as a file of a
//! members-only fragment, iOS showed a letter instead.

use crate::site::html_escape;
use serde_json::{json, Value};

/// iOS's home-screen icon, and the two a manifest is asked to hold.
pub const APPLE_PX: u32 = 180;
pub const MANIFEST_PX: [u32; 2] = [192, 512];
/// What a page of the fragment's origin may ask an icon's size to be.
pub fn icon_px(path: &str) -> Option<u32> {
    let px: u32 = path.strip_prefix("__app-icon-")?.strip_suffix(".png")?.parse().ok()?;
    (px == APPLE_PX || MANIFEST_PX.contains(&px)).then_some(px)
}

/// The tile an icon's object sits on.
const TILE: [u8; 3] = [0xf6, 0xf4, 0xef];
/// The object's side, of the tile's: inside a maskable icon's safe circle
/// but for the corners an object rarely fills.
const OBJECT: f32 = 0.68;
/// cell/shell/icons.js `COLORS`, chosen by the same hash of the label.
const COLORS: [[u8; 3]; 6] = [[0xb1, 0x8a, 0x30], [0x5d, 0x7b, 0xc3], [0xc9, 0x62, 0x5e], [0x4f, 0x9a, 0x7a], [0x8f, 0x88, 0xbc], [0xc4, 0x74, 0x3d]];

fn color_of(label: &str) -> [u8; 3] {
    let h = label.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    COLORS[h as usize % COLORS.len()]
}

/// An image's pixels: RGBA, 8 bits each.
struct Pixels {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

/// A PNG's pixels, when it is one within `icon::EXAMINE_MAX_PX`.
fn pixels_of(bytes: &[u8]) -> Option<Pixels> {
    let limit = crate::icon::EXAMINE_MAX_PX;
    let mut decoder = png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: 4 * (limit as usize).pow(2) });
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width == 0 || height == 0 || width > limit || height > limit {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buf).ok()?;
    let (width, height) = (width as usize, height as usize);
    let mut rgba = Vec::with_capacity(width * height * 4);
    // bounded: width × height ≤ EXAMINE_MAX_PX²
    for y in 0..height {
        let row = &buf[y * frame.line_size..(y + 1) * frame.line_size];
        match frame.color_type {
            png::ColorType::Rgba => rgba.extend_from_slice(&row[..width * 4]),
            png::ColorType::GrayscaleAlpha => rgba.extend(row[..width * 2].as_chunks::<2>().0.iter().flat_map(|&[l, a]| [l, l, l, a])),
            _ => return None,
        }
    }
    Some(Pixels { width, height, rgba })
}

impl Pixels {
    /// The colour at (`x`, `y`), between pixels, its alpha multiplied in.
    fn at(&self, x: f32, y: f32) -> [f32; 4] {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let mut out = [0.0; 4];
        for (dx, dy, weight) in [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)] {
            let (px, py) = (x0 as i64 + dx, y0 as i64 + dy);
            if px < 0 || py < 0 || px >= self.width as i64 || py >= self.height as i64 {
                continue;
            }
            let i = (py as usize * self.width + px as usize) * 4;
            let alpha = self.rgba[i + 3] as f32 / 255.0;
            for (c, out) in out.iter_mut().take(3).enumerate() {
                *out += self.rgba[i + c] as f32 * alpha * weight;
            }
            out[3] += alpha * weight;
        }
        out
    }
}

/// Samples a side within one pixel, so an icon made smaller stays smooth.
const SAMPLES: usize = 3;

/// The icon a phone shows: a `px` PNG, opaque. `icon`: the fragment's own,
/// when it has one that reads; `label`: its name's, which colours the glyph.
pub fn icon_png(icon: Option<&[u8]>, label: &str, px: u32) -> Vec<u8> {
    assert!(icon_px(&format!("__app-icon-{px}.png")).is_some(), "an icon's size is one of the platform's");
    let side = px as usize;
    let object = icon.and_then(pixels_of);
    let color = color_of(label);
    let mut rgb = Vec::with_capacity(side * side * 3);
    // bounded: px² × SAMPLES² (512² × 9)
    for y in 0..side {
        for x in 0..side {
            let mut sum = [0.0f32; 3];
            for sample in 0..SAMPLES * SAMPLES {
                let offset = |i: usize| (i as f32 + 0.5) / SAMPLES as f32;
                let (u, v) = ((x as f32 + offset(sample % SAMPLES)) / px as f32, (y as f32 + offset(sample / SAMPLES)) / px as f32);
                let got = match &object {
                    Some(object) => on_tile(object, u, v),
                    None => glyph(color, u, v),
                };
                sum.iter_mut().zip(got).for_each(|(s, g)| *s += g);
            }
            rgb.extend(sum.map(|s| (s / (SAMPLES * SAMPLES) as f32).round().clamp(0.0, 255.0) as u8));
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, px, px);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().and_then(|mut w| w.write_image_data(&rgb)).expect("a PNG written to memory");
    out
}

/// The object on its tile, at (`u`, `v`) of it (0 to 1), its longer side
/// `OBJECT` of the tile's.
fn on_tile(object: &Pixels, u: f32, v: f32) -> [f32; 3] {
    let longer = object.width.max(object.height) as f32;
    let at = |t: f32, length: usize| (t - 0.5) / OBJECT * longer + length as f32 / 2.0 - 0.5;
    let [r, g, b, alpha] = object.at(at(u, object.width), at(v, object.height));
    let tile = TILE.map(|c| c as f32 * (1.0 - alpha));
    [r + tile[0], g + tile[1], b + tile[2]]
}

/// The shell's glyph (a window: a rounded square, a line under its top) on
/// its colour, lighter at the top left as the dock's is.
fn glyph(color: [u8; 3], u: f32, v: f32) -> [f32; 3] {
    let lift = 0.26 * (1.0 - (u * 0.42 + v * 0.58)).clamp(0.0, 1.0);
    // the glyph's 24-unit grid, across the tile's middle three fifths
    let (x, y) = ((u - 0.2) / 0.6 * 24.0, (v - 0.2) / 0.6 * 24.0);
    let (dx, dy) = ((x - 12.0).abs() - 4.0, (y - 12.0).abs() - 4.0);
    let edge = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - 3.0;
    let bar = (5.0..=19.0).contains(&x) && (y - 10.0).abs() <= 1.0;
    if edge.abs() <= 1.0 || bar {
        return [255.0; 3];
    }
    color.map(|c| c as f32 + (255.0 - c as f32) * lift)
}

/// The manifest its add page names: the app, opened full screen at its
/// first page. `version` names the icon's bytes, so a new icon is a new
/// address.
pub fn manifest(title: &str, version: &str) -> Value {
    let icons: Vec<Value> = ["any", "maskable"]
        .iter()
        .flat_map(|purpose| MANIFEST_PX.map(|px| json!({ "src": format!("./__app-icon-{px}.png?v={version}"), "sizes": format!("{px}x{px}"), "type": "image/png", "purpose": purpose })))
        .collect();
    // the icon's tile: it opens on its own ground, and a page's own
    // theme-color says otherwise of its bar
    let [r, g, b] = TILE;
    let ground = format!("#{r:02x}{g:02x}{b:02x}");
    json!({
        "id": "/", "name": title, "short_name": title, "start_url": "/", "scope": "/", "display": "standalone",
        "background_color": ground, "theme_color": ground, "icons": icons,
    })
}

/// The page a person adds the fragment from (cell/add.mjs draws it).
/// `icon`: iOS's, as base64.
pub fn page(name: &str, title: &str, icon: &str) -> String {
    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="mobile-web-app-capable" content="yes">
<meta name="apple-mobile-web-app-capable" content="yes">
<meta name="apple-mobile-web-app-title" content="{t}">
<meta name="theme-color" content="#f7f6f3" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="#212121" media="(prefers-color-scheme: dark)">
<title>{t}</title>
<link rel="manifest" href="./__app.webmanifest" crossorigin="use-credentials">
<link rel="apple-touch-icon" href="data:image/png;base64,{icon}">
<link rel="icon" href="data:image/png;base64,{icon}">
<link rel="stylesheet" href="./__add.css">
</head>
<body data-fragment="{n}" data-title="{t}">
<main id="add"></main>
<script type="module" src="./__add.js"></script>
</body>
</html>"##,
        n = html_escape(name),
        t = html_escape(title),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, width, height);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(rgba).unwrap();
        out
    }

    fn read(bytes: &[u8]) -> (u32, png::ColorType, Vec<u8>) {
        let mut r = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let f = r.next_frame(&mut buf).unwrap();
        (f.width, f.color_type, buf)
    }

    fn at(buf: &[u8], px: u32, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * px + x) * 3) as usize;
        [buf[i], buf[i + 1], buf[i + 2]]
    }

    /// Goal: a phone's icon is the size asked and opaque, its object inside
    /// the tile. Method: a solid red icon, read back at its middle and corner.
    #[test]
    fn an_icon_sits_on_its_tile() {
        let red = png(256, 256, &[255, 0, 0, 255].repeat(256 * 256));
        for px in [APPLE_PX, MANIFEST_PX[0], MANIFEST_PX[1]] {
            let (width, color, buf) = read(&icon_png(Some(&red), "todo", px));
            assert_eq!((width, color), (px, png::ColorType::Rgb), "no alpha: a phone would fill it");
            assert_eq!(at(&buf, px, px / 2, px / 2), [255, 0, 0]);
            assert_eq!(at(&buf, px, 1, 1), TILE);
        }
    }

    /// Goal: nothing shows through. Method: a wholly transparent icon is the
    /// bare tile, and bytes that are no PNG are the glyph, as none is.
    #[test]
    fn a_transparent_icon_is_its_tile_and_an_unreadable_one_the_glyph() {
        let clear = png(4, 4, &[0; 64]);
        assert_eq!(at(&read(&icon_png(Some(&clear), "todo", 192)).2, 192, 96, 96), TILE);
        assert!(icon_png(Some(b"not a png"), "todo", 192) == icon_png(None, "todo", 192));
        assert!(color_of("todo") != color_of("notes"), "a label's own colour");
    }

    /// Goal: only the platform's sizes are made. Method: each, and others.
    #[test]
    fn an_icons_address_names_a_size_of_the_platforms() {
        for (path, want) in [("__app-icon-180.png", Some(180)), ("__app-icon-512.png", Some(512)), ("__app-icon-100000.png", None), ("__app-icon-.png", None), ("app-icon-180.png", None)] {
            assert_eq!(icon_px(path), want, "{path}");
        }
    }

    /// Goal: a title is text in its page and its manifest. Method: one with
    /// markup and a quote.
    #[test]
    fn a_title_is_text() {
        let page = page("x--abcd", "A \"<b>\" app", "AAAA");
        assert!(page.contains("data-title=\"A &quot;&lt;b&gt;&quot; app\"") && !page.contains("<b>"));
        assert!(page.contains("crossorigin=\"use-credentials\""), "a members-only fragment's manifest is asked for signed in");
        let m = manifest("A \"<b>\" app", "abc");
        assert_eq!((m["name"].as_str(), m["display"].as_str(), m["icons"].as_array().map(Vec::len)), (Some("A \"<b>\" app"), Some("standalone"), Some(4)));
    }
}
