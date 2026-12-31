//! What the image fakes draw when a page, or a pixel check, will read it: a
//! real JPEG at the size asked, made from the prompt, and from the picture
//! it was sent when there is one. No likeness of the model's work: enough
//! of its shape that a test can tell a drawing from what it was made of.
//!
//! From words, a sky, a sun and hills in the prompt's colour. From a
//! picture, that picture scaled to the size and washed all over with the
//! prompt's colour, as the model draws the whole picture afresh; its flat
//! magenta, where it has any (templates/studio paints out a spot with it),
//! becomes the prompt's colour whole, or, asked to remove it, what is
//! around the spot.

use image::imageops::{resize, FilterType};
use image::{ImageFormat, Rgb, RgbImage};

/// The largest side of a picture the model takes (its catalog: "must be
/// smaller than 512x512").
const SOURCE_SIDE_MAX: u32 = 511;
/// How much of the prompt's colour washes over a picture drawn from
/// another: more than a JPEG's own noise, by far.
const WASH: f64 = 0.3;
const QUALITY: u8 = 90;
/// The colours a prompt may name, and those it gets by its words when it
/// names none.
const COLOURS: [(&str, [u8; 3]); 6] = [
    ("red", [196, 62, 54]),
    ("blue", [58, 110, 184]),
    ("green", [70, 140, 92]),
    ("yellow", [226, 178, 64]),
    ("violet", [122, 96, 176]),
    ("orange", [218, 122, 58]),
];

/// The first colour `prompt` names, as a word, or one picked by its bytes.
pub fn colour(prompt: &str) -> Rgb<u8> {
    let named = prompt.split(|c: char| !c.is_ascii_alphabetic()).find_map(|word| COLOURS.iter().find(|(name, _)| word.eq_ignore_ascii_case(name)));
    let picked = || &COLOURS[prompt.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(usize::from(b))) % COLOURS.len()];
    Rgb(named.unwrap_or_else(picked).1)
}

/// The magenta a page paints a spot out with, as a JPEG gives it back.
pub fn painted_out(p: Rgb<u8>) -> bool {
    p[0] > 170 && p[1] < 110 && p[2] > 170
}

fn mixed(a: Rgb<u8>, b: Rgb<u8>, of_b: f64) -> Rgb<u8> {
    let mix = |a: u8, b: u8| (f64::from(a) * (1.0 - of_b) + f64::from(b) * of_b).round() as u8;
    Rgb([mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2])])
}

/// A drawing from words: `width` by `height`.
fn scene(prompt: &str, width: u32, height: u32) -> RgbImage {
    let hill = colour(prompt);
    let (w, h) = (f64::from(width), f64::from(height));
    let (sky, light, sun) = (Rgb([178, 206, 222]), Rgb([246, 234, 214]), Rgb([252, 244, 226]));
    let bend = f64::from(prompt.bytes().fold(0u8, u8::wrapping_add)) / 40.0;
    RgbImage::from_fn(width, height, |x, y| {
        let (x, y) = (f64::from(x) / w, f64::from(y) / h);
        let ridge = |base: f64, high: f64, waves: f64| base + high * (x * waves + bend).sin();
        if y > ridge(0.80, 0.05, 5.0) {
            return mixed(hill, Rgb([20, 24, 32]), 0.35);
        }
        if y > ridge(0.64, 0.07, 3.0) {
            return mixed(hill, light, 0.15);
        }
        if ((x - 0.68) * w / h.max(1.0)).hypot(y - 0.30) < 0.11 {
            return sun;
        }
        mixed(sky, light, (y / 0.7).min(1.0))
    })
}

/// A drawing from `source`: the module's doc.
fn redrawn(prompt: &str, source: &RgbImage, width: u32, height: u32) -> RgbImage {
    let ink = colour(prompt);
    let removes = prompt.contains("Remove");
    // the mean of what is not painted out stands for what is around a spot
    let kept = source.pixels().filter(|p| !painted_out(**p));
    let (sum, n) = kept.fold(([0u64; 3], 0u64), |(s, n), p| ([s[0] + u64::from(p[0]), s[1] + u64::from(p[1]), s[2] + u64::from(p[2])], n + 1));
    let around = Rgb(sum.map(|c| (c / n.max(1)) as u8));
    let scaled = resize(source, width, height, FilterType::Triangle);
    RgbImage::from_fn(width, height, |x, y| match *scaled.get_pixel(x, y) {
        p if !painted_out(p) => mixed(p, ink, WASH),
        _ if removes => around,
        _ => ink,
    })
}

/// The JPEG the model answers `prompt` with, `source` its first picture's
/// bytes; or why it refuses it.
pub fn drawn(prompt: &str, width: u32, height: u32, source: Option<&[u8]>) -> Result<Vec<u8>, &'static str> {
    let picture = match source {
        None => scene(prompt, width, height),
        Some(bytes) => {
            let source = image::load_from_memory_with_format(bytes, ImageFormat::Jpeg).map_err(|_| "an input image that does not decode")?.into_rgb8();
            if source.width() > SOURCE_SIDE_MAX || source.height() > SOURCE_SIDE_MAX {
                return Err("All input images must be smaller than 512x512");
            }
            redrawn(prompt, &source, width, height)
        }
    };
    Ok(jpeg(&picture))
}

/// `picture`'s JPEG.
pub fn jpeg(picture: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY).encode_image(picture).expect("a JPEG writes to memory");
    out
}

/// A photograph's stand-in, its grain making it as large as one: past a
/// megabyte from about four megapixels.
pub fn photograph(width: u32, height: u32) -> Vec<u8> {
    let mut noise = 0x9e37_79b9u32;
    let mut picture = scene("a green valley", width, height);
    for p in picture.pixels_mut() {
        // xorshift: grain a JPEG cannot smooth away
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        let grain = (noise % 25) as i16 - 12;
        p.0 = p.0.map(|c| (i16::from(c) + grain).clamp(0, 255) as u8);
    }
    jpeg(&picture)
}

/// A JPEG's pixels, for a check that reads them.
pub fn pixels(jpeg: &[u8]) -> Result<RgbImage, image::ImageError> {
    Ok(image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg)?.into_rgb8())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Rgb<u8>, b: Rgb<u8>, within: u8) -> bool {
        (0..3).all(|i| a[i].abs_diff(b[i]) <= within)
    }

    /// Goal: words are drawn as a JPEG at the size asked, another prompt
    /// another picture, the same one the same.
    #[test]
    fn words_draw_a_picture_of_their_own() {
        let kite = drawn("a red kite", 1184, 880, None).unwrap();
        assert_eq!(pixels(&kite).unwrap().dimensions(), (1184, 880));
        assert_eq!(fragment_core::media::jpeg_size(&kite), Some((1184, 880)), "as the cell reads it");
        assert_eq!(kite, drawn("a red kite", 1184, 880, None).unwrap());
        assert_ne!(kite, drawn("a blue kite", 1184, 880, None).unwrap());
        assert_eq!((colour("a Red kite"), colour("a tired kite") == colour("a tired kite")), (Rgb(COLOURS[0].1), true), "a colour is a word of its own");
    }

    /// Goal: a picture is redrawn whole at the size asked; its painted-out
    /// spot becomes what was asked for, or what is around it.
    #[test]
    fn a_picture_is_redrawn_and_its_spot_filled() {
        let grey = Rgb([120, 124, 118]);
        let spot = |x: u32, y: u32| (40..80).contains(&x) && (30..60).contains(&y);
        let source = jpeg(&RgbImage::from_fn(120, 90, |x, y| if spot(x, y) { Rgb([255, 0, 255]) } else { grey }));
        let put = pixels(&drawn("Replace the flat magenta area with: a blue cup.", 480, 368, Some(&source)).unwrap()).unwrap();
        let blue = colour("a blue cup");
        assert_eq!(put.dimensions(), (480, 368));
        assert!(near(*put.get_pixel(240, 184), blue, 6), "the spot is the cup: {:?}", put.get_pixel(240, 184));
        assert!(near(*put.get_pixel(20, 20), mixed(grey, blue, WASH), 6), "and all else is drawn afresh: {:?}", put.get_pixel(20, 20));
        let gone = pixels(&drawn("Remove the flat magenta area completely.", 480, 368, Some(&source)).unwrap()).unwrap();
        assert!(near(*gone.get_pixel(240, 184), grey, 8), "the spot is what was around it: {:?}", gone.get_pixel(240, 184));
        assert!(!pixels(&source).unwrap().pixels().all(|p| !painted_out(*p)) && put.pixels().chain(gone.pixels()).all(|p| !painted_out(*p)), "no magenta left");
    }

    #[test]
    fn what_the_model_refuses_is_refused() {
        assert!(drawn("a kite", 512, 512, Some(b"no picture")).is_err());
        let large = |w, h| jpeg(&RgbImage::from_pixel(w, h, Rgb([9, 9, 9])));
        assert!(drawn("a kite", 512, 512, Some(&large(512, 40))).is_err());
        assert!(drawn("a kite", 512, 512, Some(&large(511, 40))).is_ok());
    }
}
