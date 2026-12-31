//! `job.ai.image` (ai.rs's doc says who pays, and how a paid step is kept):
//! from words alone, FLUX.1 [schnell] on the model route's transport
//! (fragment_core::media); from pictures, or at a shape named, FLUX.2
//! [klein], whose input is a form, so it goes as an icon's drawing does,
//! through the binding without the gateway (fragment_core::picture). Each
//! picture it is drawn from is the fragment's own, a file at `main` or one
//! of its blobs, read before anything is spent; one the model would refuse
//! is fitted by the Images binding, a transformation charged beside the
//! drawing.

use fragment_core::picture::{self, Call, PictureCall, Source};

use super::*;

/// A drawing, and what it cost: the model's own usage, the pictures
/// fitted for it, and its gateway's log line.
struct Drawn {
    image: media::Image,
    usage: Usage,
    fitted: u64,
    log_id: Option<String>,
}

/// Where a picture's bytes are, whatever moves meanwhile: a blob, or a
/// file at the commit `main` was at when the step looked.
enum Place {
    Blob(String),
    At { pin: String, path: String },
}

impl FragmentCell {
    /// The step: a drawing kept is written again from its bytes; else it is
    /// checked, its pictures read, gated, drawn, kept with its charges,
    /// and written to `main`.
    pub(super) async fn step_image(&self, run: &RunRow, index: u32, step: &AiImage) -> Result<Value, StepFail> {
        let call = picture::call(step).map_err(|why| permanent(why.message()))?;
        let p = self.paying(run, index)?;
        if let Some(kept) = self.kept(&p.key)? {
            self.reused(&p, &kept);
            let sha = kept.result["sha256"].as_str().ok_or_else(|| retry(CellError::host("a kept image names its bytes")))?.to_string();
            let bytes = self.kept_bytes(&sha).await?;
            return self.written(run, index, &step.path, bytes, &kept.result).await;
        }
        let drawn = match &call {
            Call::Words(words) => self.draw_words(&p, words).await?,
            Call::Pictures(from) => self.draw_pictures(&p, from).await?,
        };
        let image = drawn.image;
        let sha = blob::sha256_hex(&image.bytes);
        // the bytes first, then the note of them: a step tried again finds both
        self.put_blob_bytes(&sha, image.bytes.clone()).await.map_err(retry)?;
        let kept = json!({ "sha256": sha, "size": image.bytes.len(), "mediaType": media::IMAGE_MEDIA_TYPE, "width": image.width, "height": image.height });
        let fitted = (drawn.fitted > 0).then_some(("/fit", Usage::Images { count: drawn.fitted }));
        self.keep_beside(&p, &kept, Some(drawn.usage), fitted, drawn.log_id.as_deref()).await?;
        // test fleets: a failure after the paid call (bug 2's), which the retry survives
        self.test_countdown(MetaKey::TestFailAfterPaid, "the step failed after its paid call").map_err(retry)?;
        self.written(run, index, &step.path, image.bytes, &kept).await
    }

    /// The step's answer: the file as it was written, and what the image is.
    async fn written(&self, run: &RunRow, index: u32, path: &str, bytes: Vec<u8>, kept: &Value) -> Result<Value, StepFail> {
        let mut out = self.store_media(run, index, path, bytes).await?;
        for fact in ["mediaType", "width", "height"] {
            out[fact] = kept[fact].clone();
        }
        Ok(out)
    }

    async fn draw_words(&self, p: &Paying, call: &media::ImageCall) -> Result<Drawn, StepFail> {
        self.gate(p).await?;
        let (status, bytes, log_id) = crate::models::run(&self.env, media::IMAGE_MODEL, &call.input, &p.bill.payer, p.bill.agent.as_deref()).await.map_err(retry)?;
        let image = self.image_in(p, status, &bytes, log_id.as_deref())?;
        Ok(Drawn { usage: call.usage(image.width, image.height), image, fitted: 0, log_id })
    }

    async fn draw_pictures(&self, p: &Paying, call: &PictureCall) -> Result<Drawn, StepFail> {
        // each is looked at before anything is spent, and only what fits is
        // kept: a large one is read again when it is fitted, so the isolate
        // holds one of them at a time
        let places = call.sources.iter().map(|source| self.place(source)).collect::<Result<Vec<_>, _>>()?;
        let mut fits = Vec::with_capacity(places.len());
        // bounded: picture::SOURCES_MAX
        for place in &places {
            let bytes = self.picture_at(place).await?;
            fits.push(picture::fits(&bytes).map_err(|why| permanent(why.message()))?.then_some(bytes));
        }
        self.gate(p).await?;
        let (mut sent, mut sizes, mut fitted) = (Vec::with_capacity(fits.len()), Vec::with_capacity(fits.len()), 0u64);
        for (n, (place, fits)) in places.iter().zip(fits).enumerate() {
            let bytes = match fits {
                Some(bytes) => bytes,
                None => {
                    fitted += 1;
                    let large = self.picture_at(place).await?;
                    crate::js::images(self.env.as_ref(), &large, &[picture::fit()], media::IMAGE_MEDIA_TYPE).await.map_err(retry)?
                }
            };
            sizes.push(media::jpeg_size(&bytes).ok_or_else(|| retry(CellError::host("a fitted picture is a JPEG")))?);
            sent.push((picture::field(n), bytes));
        }
        let form = call.form(call.size(sizes.first().copied()));
        let (status, bytes, neurons) = crate::models::run_form(&self.env, picture::MODEL, &form, sent, &p.bill.payer).await.map_err(retry)?;
        let image = self.image_in(p, status, &bytes, None)?;
        Ok(Drawn { usage: picture::usage(neurons.as_deref(), (image.width, image.height), &sizes), image, fitted, log_id: None })
    }

    /// The image a model answered with; or its refusal, the step's to try
    /// again when it passes. An answer that is no image costs what is
    /// unknown: charged nothing, said aloud.
    fn image_in(&self, p: &Paying, status: u16, bytes: &[u8], log_id: Option<&str>) -> Result<media::Image, StepFail> {
        if status != 200 {
            return Err(model_failure(status, bytes));
        }
        media::image_of(bytes).map_err(|fault| {
            self.event("ai.image-refused", &format!("{}: {}; charged nothing", p.reference, fault.message()), json!({ "ref": p.reference, "logId": log_id }));
            console_error!("{}", json!({ "event": "ledger.unknown-usage", "ref": p.reference, "logId": log_id, "why": "the image's answer was no image: charged nothing" }));
            permanent(fault.message())
        })
    }

    /// Where a picture an image is drawn from is: a file at `main` (its
    /// blob's, when it is a pointer), or one of the fragment's blobs.
    fn place(&self, source: &Source) -> Result<Place, StepFail> {
        let gone = || permanent(picture::Refusal::Gone.message());
        let path = match source {
            Source::Blob(sha) => return Ok(Place::Blob(sha.clone())),
            Source::File(path) => path,
        };
        if let Some((sha, _)) = self.pointer("main", path).map_err(retry)? {
            return Ok(Place::Blob(sha));
        }
        let pin = self.pin("main").map_err(retry)?.ok_or_else(gone)?;
        let file = self.tree_row("main", path).map_err(retry)?.ok_or_else(gone)?;
        if file.size > picture::SOURCE_MAX_BYTES {
            return Err(permanent(picture::Refusal::TooLarge.message()));
        }
        Ok(Place::At { pin, path: path.clone() })
    }

    /// Its bytes, sized before they are read (another fragment's hash is
    /// not found).
    async fn picture_at(&self, place: &Place) -> Result<Vec<u8>, StepFail> {
        let gone = || permanent(picture::Refusal::Gone.message());
        match place {
            Place::At { pin, path } => {
                let repo = self.must(MetaKey::Repo).map_err(retry)?;
                let read = self.cs().map_err(retry)?.read(&repo, pin, path, picture::SOURCE_MAX_BYTES as usize).await.map_err(retry)?;
                read.ok_or_else(gone)
            }
            Place::Blob(sha) => {
                let found = self.blob(sha).await?.ok_or_else(gone)?;
                if found.size > picture::SOURCE_MAX_BYTES {
                    return Err(permanent(picture::Refusal::TooLarge.message()));
                }
                read_blob(found).await
            }
        }
    }
}
