//! `job.ai.image` drawn from pictures, or at a chosen shape (docs/api.md,
//! AI): FLUX.2 [klein] 4B on Workers AI, the model a fragment's icon is
//! drawn by (crate::icon). FLUX.1 [schnell] draws from words alone
//! (crate::media), and is still what a step naming neither gets.
//!
//! This is its pure part; the cell (cell/src/ai.rs) reads each picture
//! (`Source`: a file at `main`, or one of the fragment's blobs), fits what
//! the model would refuse (`fits`, `FIT`: its input pictures are each
//! smaller than 512×512) and sends the form (`PictureCall::form`). What
//! comes back is about a megapixel, at the shape named or the first
//! picture's own (`Size`), and is never over one, which the model's price
//! counts whole.

use fragment_proto::RepoPath;
use serde_json::{json, Value};

use crate::face::picture_type;
use crate::media::{self, ImageCall, ASPECT_RATIOS};
use crate::price::Usage;
use crate::steps::AiImage;
use crate::{blob, icon};

/// The model, by its Workers AI catalog id: one id, the icons'.
pub const MODEL: &str = icon::IMAGE_MODEL;
/// How many pictures it draws from: its form's `input_image_0` to `_3`
/// (its catalog entry, 2026-12-30: developers.cloudflare.com/workers-ai/
/// models/flux-2-klein-4b).
pub const SOURCES_MAX: usize = 4;
/// The longest side of a picture it takes ("All input images must be
/// smaller than 512x512", the same entry).
pub const SOURCE_PX: u16 = 511;
/// The largest picture read for one: past a phone's photograph, and one at
/// a time in the isolate's memory.
pub const SOURCE_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// The largest sent to the model as it is. One of its size is far under
/// this; one over it (all metadata) is fitted, which leaves that behind.
pub const SENT_MAX_BYTES: usize = 1024 * 1024;
/// What it draws, at most, and its price's first megapixel, which a
/// smaller drawing pays whole.
const MEGAPIXEL: u32 = 1024 * 1024;
/// Its drawing's sides (its catalog's `width` and `height`), and the grid
/// they are drawn on: the model's 16 pixel patches.
const SIDE_MIN: u32 = 256;
const SIDE_MAX: u32 = 1920;
const SIDE_STEP: u32 = 16;
/// Its price (Workers AI's pricing page, 2026-12-30), in thousandths of a
/// neuron: 104.20 for a drawing's first megapixel and for each after it,
/// 21.48 for a megapixel of the pictures it is drawn from. Counted when
/// its answer does not say (`cf-ai-neurons`).
const OUT_MILLI_NEURONS: u64 = 104_200;
const IN_MILLI_NEURONS: u64 = 21_480;

/// Why such a step is refused, before it draws anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// What any image step is refused for: its prompt, its path, its steps.
    Image(media::Refusal),
    /// No picture in its list, or more than `SOURCES_MAX`.
    Count,
    /// A picture that is neither a file's path nor `{sha256}`.
    Item,
    /// A ratio outside `ASPECT_RATIOS`.
    AspectRatio,
    /// `steps`, which this model has none of.
    Steps,
    /// A picture that is not in the fragment.
    Gone,
    /// A picture over `SOURCE_MAX_BYTES`.
    TooLarge,
    /// A file that is no PNG, JPEG, WebP or GIF by its bytes.
    NotAPicture,
}

impl Refusal {
    /// The refusal for people (and the job, which may catch it).
    pub fn message(self) -> String {
        match self {
            Refusal::Image(why) => why.message(),
            Refusal::Count => format!("ai.image's images is a list of 1 to {SOURCES_MAX} pictures"),
            Refusal::Item => "each of ai.image's images is a file's path at main, or one of the fragment's blobs: {sha256}, as fragment.blob(file) answers".into(),
            Refusal::AspectRatio => format!("ai.image's aspect_ratio is one of {}", ASPECT_RATIOS.join(", ")),
            Refusal::Steps => "ai.image takes steps only of words alone: leave it out with images or aspect_ratio".into(),
            Refusal::Gone => "a picture ai.image draws from is not in this fragment: no file at that path, or no such blob".into(),
            Refusal::TooLarge => format!("a picture ai.image draws from is at most {SOURCE_MAX_BYTES} bytes"),
            Refusal::NotAPicture => "a picture ai.image draws from is a PNG, JPEG, WebP or GIF".into(),
        }
    }
}

/// An image step, checked: which model draws it, and from what.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    /// Words alone, on `media::IMAGE_MODEL`.
    Words(ImageCall),
    /// Pictures or a shape, on `MODEL`.
    Pictures(PictureCall),
}

/// One picture a drawing is made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A file at `main`, by its path.
    File(String),
    /// One of the fragment's blobs, by its SHA-256.
    Blob(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureCall {
    prompt: String,
    pub sources: Vec<Source>,
    ratio: Option<(u32, u32)>,
}

/// The call an image step makes, or why it is refused.
pub fn call(step: &AiImage) -> Result<Call, Refusal> {
    if step.images.is_none() && step.aspect_ratio.is_none() {
        return media::image_call(step).map(Call::Words).map_err(Refusal::Image);
    }
    media::prompt_and_path(step).map_err(Refusal::Image)?;
    if step.steps.is_some() {
        return Err(Refusal::Steps);
    }
    let sources = match step.images.as_deref() {
        None => vec![],
        Some(listed) if (1..=SOURCES_MAX).contains(&listed.len()) => listed.iter().map(source).collect::<Option<Vec<_>>>().ok_or(Refusal::Item)?,
        Some(_) => return Err(Refusal::Count),
    };
    let ratio = step.aspect_ratio.as_deref().map(|r| ratio(r).ok_or(Refusal::AspectRatio)).transpose()?;
    Ok(Call::Pictures(PictureCall { prompt: step.prompt.clone(), sources, ratio }))
}

/// A picture as a step names it: a path, or a blob in the shape
/// `fragment.blob(file)` answers it in (its size, type and name unread:
/// its bytes say them).
fn source(named: &Value) -> Option<Source> {
    match named {
        Value::String(path) => RepoPath::parse(path).ok().map(|p| Source::File(p.to_string())),
        Value::Object(o) if o.keys().all(|k| matches!(k.as_str(), "sha256" | "type" | "size" | "name")) => {
            o.get("sha256").and_then(Value::as_str).filter(|s| blob::valid_sha(s)).map(|s| Source::Blob(s.to_string()))
        }
        _ => None,
    }
}

fn ratio(said: &str) -> Option<(u32, u32)> {
    let (w, h) = ASPECT_RATIOS.iter().find(|r| **r == said)?.split_once(':')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// Whether a picture goes to the model as it is: a JPEG of at most
/// `SENT_MAX_BYTES`, no side of which passes `SOURCE_PX`; or why it is no picture. Any other is fitted first
/// (`fit`).
pub fn fits(bytes: &[u8]) -> Result<bool, Refusal> {
    let kind = picture_type(bytes).ok_or(Refusal::NotAPicture)?;
    Ok(kind == media::IMAGE_MEDIA_TYPE && bytes.len() <= SENT_MAX_BYTES && media::jpeg_size(bytes).is_some_and(|(w, h)| w <= SOURCE_PX && h <= SOURCE_PX))
}

/// The Images binding's step that fits one: whole, inside `SOURCE_PX`
/// each way, never enlarged, on white where it is see-through.
pub fn fit() -> Value {
    json!({ "width": SOURCE_PX, "height": SOURCE_PX, "fit": "scale-down", "background": "#ffffff" })
}

/// A drawing's size, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// The largest size within a megapixel at `w` to `h`, its sides on the
/// model's grid and within its bounds (a shape past them is drawn as near
/// as they allow).
pub fn size(w: u32, h: u32) -> Size {
    assert!(w > 0 && h > 0, "a shape has two sides");
    let side = |a: u32, b: u32| {
        let exact = (f64::from(MEGAPIXEL) * f64::from(a) / f64::from(b)).sqrt();
        ((exact as u32) / SIDE_STEP * SIDE_STEP).clamp(SIDE_MIN, SIDE_MAX)
    };
    let size = Size { width: side(w, h), height: side(h, w) };
    assert!(size.width * size.height <= MEGAPIXEL, "a drawing is within its price's first megapixel: {size:?}");
    size
}

impl PictureCall {
    /// The size it is drawn at: the shape named, else the first picture's
    /// (`first`, its JPEG's own size, as sent), else a square.
    pub fn size(&self, first: Option<(u16, u16)>) -> Size {
        let (w, h) = self.ratio.or(first.map(|(w, h)| (u32::from(w), u32::from(h)))).unwrap_or((1, 1));
        size(w, h)
    }

    /// The form's text fields: the model's input less its pictures, which
    /// go beside them as `input_image_<n>`.
    pub fn form(&self, size: Size) -> Value {
        json!({ "prompt": self.prompt, "width": size.width, "height": size.height })
    }
}

/// The name of the form's field that holds picture `n`.
pub fn field(n: usize) -> String {
    assert!(n < SOURCES_MAX, "a form's pictures are at most {SOURCES_MAX}");
    format!("input_image_{n}")
}

/// What a drawing cost: what Workers AI said (`cf-ai-neurons`), else its
/// price for the size it drew and those of the pictures it was sent.
pub fn usage(said: Option<&str>, drawn: (u16, u16), sent: &[(u16, u16)]) -> Usage {
    let pixels = |(w, h): (u16, u16)| u64::from(w) * u64::from(h);
    let megapixel = u64::from(MEGAPIXEL);
    let milli = icon::said_milli_neurons(said).unwrap_or_else(|| {
        let out = pixels(drawn).max(megapixel) * OUT_MILLI_NEURONS;
        let into = sent.iter().copied().map(pixels).sum::<u64>() * IN_MILLI_NEURONS;
        (out + into).div_ceil(megapixel)
    });
    Usage::Neurons { milli }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::price::PriceBook;

    const SHA: &str = "4d7a214614ab2935c943f9e0ff69d22eadbb8f32b1258daaa5e2ca24d17e2393";

    fn step(more: Value) -> AiImage {
        let mut args = json!({ "prompt": "a hat on the cat", "path": "hat.jpg" });
        for (k, v) in more.as_object().unwrap() {
            args[k] = v.clone();
        }
        serde_json::from_value(args).unwrap()
    }

    fn pictures(more: Value) -> PictureCall {
        match call(&step(more)) {
            Ok(Call::Pictures(c)) => c,
            other => panic!("{other:?}"),
        }
    }

    fn jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 8];
        b.extend(height.to_be_bytes());
        b.extend(width.to_be_bytes());
        b.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        b
    }

    /// Valid: words alone are drawn as they always were; a picture, or a
    /// shape, goes to the model that takes one, its pictures in order, by
    /// path or as a page's upload answers a blob.
    #[test]
    fn words_alone_keep_their_model_and_pictures_or_a_shape_name_the_other() {
        assert_eq!(call(&step(json!({ "steps": 8 }))), Ok(Call::Words(media::image_call(&step(json!({ "steps": 8 }))).unwrap())));
        let c = pictures(json!({ "images": ["pictures/cat.jpg", { "sha256": SHA, "size": 9, "type": "image/png", "name": "hat.png" }] }));
        assert_eq!(c.sources, [Source::File("pictures/cat.jpg".into()), Source::Blob(SHA.into())]);
        let c = pictures(json!({ "aspect_ratio": "16:9" }));
        assert_eq!((c.sources.len(), c.form(c.size(None))), (0, json!({ "prompt": "a hat on the cat", "width": 1360, "height": 768 })));
    }

    /// Invalid: each shape that is no such step's is refused, saying why.
    #[test]
    fn what_no_drawing_takes_is_refused_saying_why() {
        let refused = |more: Value, why: Refusal| assert_eq!(call(&step(more.clone())), Err(why), "{more}");
        refused(json!({ "images": [] }), Refusal::Count);
        refused(json!({ "images": vec!["a.jpg"; SOURCES_MAX + 1] }), Refusal::Count);
        for item in [json!("../a.jpg"), json!(""), json!(7), json!({}), json!({ "sha256": "ab" }), json!({ "sha256": SHA, "data": "x" }), json!({ "type": "image/png" })] {
            refused(json!({ "images": [item] }), Refusal::Item);
        }
        refused(json!({ "aspect_ratio": "2:1" }), Refusal::AspectRatio);
        refused(json!({ "aspect_ratio": "1:1", "steps": 4 }), Refusal::Steps);
        refused(json!({ "images": ["a.jpg"], "prompt": "" }), Refusal::Image(media::Refusal::Prompt));
        refused(json!({ "aspect_ratio": "1:1", "path": "a.png" }), Refusal::Image(media::Refusal::Path));
        refused(json!({ "steps": 9 }), Refusal::Image(media::Refusal::Steps));
        for why in [Refusal::Count, Refusal::Item, Refusal::AspectRatio, Refusal::Steps, Refusal::Gone, Refusal::TooLarge, Refusal::NotAPicture] {
            assert!(why.message().contains("ai.image"), "{why:?} names the step");
        }
    }

    /// Every size is one the model takes and its first megapixel covers:
    /// each ratio's, a picture's own, and the longest strips' (drawn as
    /// near as the sides allow). A drawing keeps its shape when it is
    /// drawn from again, however often.
    #[test]
    fn a_drawing_is_a_megapixel_at_its_shape() {
        let of = |r: &str| {
            let (w, h) = ratio(r).unwrap();
            let s = size(w, h);
            (s.width, s.height)
        };
        assert_eq!(ASPECT_RATIOS.map(of), [(1360, 768), (768, 1360), (1024, 1024), (1168, 880), (880, 1168)]);
        assert_eq!(size(1, 511), Size { width: SIDE_MIN, height: SIDE_MAX });
        assert_eq!(size(511, 1), Size { width: SIDE_MAX, height: SIDE_MIN });
        for (w, h) in (1..=511).flat_map(|w| [1, 100, 255, 256, 400, 511].map(|h| (w, h))) {
            let s = size(w, h);
            assert!([s.width, s.height].iter().all(|n| n % SIDE_STEP == 0 && (SIDE_MIN..=SIDE_MAX).contains(n)), "{w}×{h}: {s:?}");
        }
        for r in ASPECT_RATIOS {
            let (w, h) = of(r);
            // as the cell sends it: fitted inside SOURCE_PX
            let scale = f64::from(SOURCE_PX) / f64::from(w.max(h));
            let sent = ((f64::from(w) * scale).round() as u16, (f64::from(h) * scale).round() as u16);
            assert_eq!(pictures(json!({ "images": ["a.jpg"] })).size(Some(sent)), Size { width: w, height: h }, "{r}");
        }
        let named = pictures(json!({ "images": ["a.jpg"], "aspect_ratio": "9:16" }));
        assert_eq!(named.size(Some((511, 383))), Size { width: 768, height: 1360 }, "a shape named wins over the picture's");
        assert_eq!(pictures(json!({ "images": ["a.jpg"] })).size(None), Size { width: 1024, height: 1024 });
    }

    #[test]
    fn a_small_jpeg_is_sent_as_it_is_and_what_is_no_picture_is_refused() {
        assert_eq!(fits(&jpeg(511, 340)), Ok(true));
        assert_eq!(fits(&jpeg(512, 340)), Ok(false), "its limit is under 512");
        assert_eq!(fits(&jpeg(340, 4000)), Ok(false));
        let heavy = |bytes: usize| fits(&[jpeg(400, 300), vec![0; bytes - jpeg(400, 300).len()]].concat());
        assert_eq!((heavy(SENT_MAX_BYTES), heavy(SENT_MAX_BYTES + 1)), (Ok(true), Ok(false)), "one all metadata is fitted, whatever its size in pixels");
        assert_eq!(fits(b"\x89PNG\r\n\x1a\n"), Ok(false), "any other kind is made a JPEG");
        assert_eq!(fits(&[0xFF, 0xD8, 0xFF]), Ok(false), "a JPEG whose size does not read is Images' to refuse");
        for not in [&b""[..], b"<svg/>", b"%PDF"] {
            assert_eq!(fits(not), Err(Refusal::NotAPicture));
        }
    }

    /// Charged what Workers AI said; else its price's figures, its first
    /// megapixel whole and the pictures it was sent by their size.
    #[test]
    fn a_drawing_costs_what_its_model_said_or_its_sizes() {
        let milli = |u: Usage| match u {
            Usage::Neurons { milli } => milli,
            other => panic!("{other:?}"),
        };
        assert_eq!(milli(usage(Some("109.57"), (1024, 1024), &[])), 109_570);
        assert_eq!(milli(usage(None, (1168, 880), &[])), OUT_MILLI_NEURONS, "a megapixel at least");
        assert_eq!(milli(usage(Some("free"), (1024, 1024), &[(512, 512), (512, 512)])), OUT_MILLI_NEURONS + IN_MILLI_NEURONS / 2);
        let priced = PriceBook::defaults().price(&usage(None, (1360, 768), &[(511, 511); SOURCES_MAX])).unwrap();
        assert!(priced.charge > 0 && priced.charge < 10_000, "well under a cent: {priced:?}");
        assert_eq!((0..SOURCES_MAX).map(field).collect::<Vec<_>>(), ["input_image_0", "input_image_1", "input_image_2", "input_image_3"]);
    }
}
