//! A voice memo that is digital silence (FIN-750), told from its
//! container's frame sizes without decoding it: a codec codes digital
//! silence in frames of a few bytes, and any sound in tens.
//!
//! Why: Whisper writes words over silence, and the private slot's server
//! has no voice-activity filter and does not report Whisper's no-speech
//! probability. Tinfoil's is vLLM 0.24 (tinfoilsh/confidential-small-models),
//! whose `no_speech_prob` is always null. Its confidence does not tell either:
//! on 2026-12-01, vLLM 0.24 with Tinfoil's model revision heard 3 s of
//! digital silence as "Thank you." at an average log-probability of -0.34,
//! and a spoken "Thank you." at -0.59. So a memo of digital silence is
//! answered with no words and sent to no model (cell/src/models.rs).
//!
//! The frames are read, not decoded. Their sizes are in the container
//! (WebM's blocks, Ogg's lacing, MP4's sample sizes), and these few readers
//! cost a few KB of Wasm. Decoders for Opus and AAC would cost about 270 KB,
//! and the maintained demuxers (`ogg`, `matroska-demuxer`, `mp4`) about
//! 265 KB together (measured 2026-12-01).
//!
//! Anything else is sent on as before: a WAV, a container these do not
//! read, a laced block, or a constant-bitrate encoder's silence, which is
//! padded to its bitrate. Near-silence (room noise, a quiet tone) is sound:
//! its frames are full, and only a voice detector can tell it from quiet
//! speech.

use std::ops::Range;

use crate::media::mp4_box;

/// The largest frame that carries no sound. Digital silence is 3 bytes a
/// frame in libopus (Chrome's, Firefox's, FFmpeg's) and 4 in AAC (FFmpeg's
/// and Apple's encoders), measured 2026-12-01. Any sound, even noise at
/// -80 dBFS, takes tens: Opus's lowest bitrate, 6 kbps, is 15 bytes per
/// 20 ms frame.
pub const SILENT_FRAME_MAX_BYTES: u64 = 8;

/// Whether `audio` is digital silence: a WebM (Matroska), Ogg or MP4 file
/// whose frames all read, at least one of them silence, with no two frames
/// of sound (larger than `SILENT_FRAME_MAX_BYTES`) in a row. A frame of
/// sound alone is an encoder's: FFmpeg's AAC writes one of 21 bytes every
/// 255 frames of silence. A frame is at most 128 ms (1,024 AAC samples at
/// 8 kHz; Opus's longest packet is 120 ms), too short for a word.
pub fn silent(audio: &[u8]) -> bool {
    let frames = match audio {
        [0x1A, 0x45, 0xDF, 0xA3, ..] => matroska(audio),
        [b'O', b'g', b'g', b'S', ..] => ogg(audio),
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => mp4(audio),
        _ => None,
    };
    frames.is_some_and(|f| f.silence > 0 && f.longest < 2)
}

/// A file's frames, in order: how many are silence, and the longest run of
/// frames of sound.
#[derive(Default)]
struct Frames {
    silence: u64,
    run: u64,
    longest: u64,
}

impl Frames {
    /// `n` frames of `size` bytes each, next in the file.
    fn note(&mut self, size: u64, n: u64) {
        if size > SILENT_FRAME_MAX_BYTES {
            self.run = self.run.saturating_add(n);
            self.longest = self.longest.max(self.run);
        } else {
            self.silence = self.silence.saturating_add(n);
            self.run = 0;
        }
    }
}

/// An EBML variable-length integer at `at`, as written (its length's
/// marker kept), and its length.
fn vint(b: &[u8], at: usize) -> Option<(u64, usize)> {
    let len = b.get(at)?.leading_zeros() as usize + 1;
    let v = b.get(at..at.checked_add(len)?)?.iter().fold(0u64, |v, &x| v << 8 | u64::from(x));
    (len <= 8).then_some((v, len))
}

/// A WebM's frames: its blocks' (`SimpleBlock`, `Block`), read through the
/// elements that hold them (`Segment`, `Cluster`, `BlockGroup`, which a
/// recorder writing live leaves unsized), past every other.
fn matroska(b: &[u8]) -> Option<Frames> {
    const HOLDERS: [u64; 3] = [0x1853_8067, 0x1F43_B675, 0xA0];
    let (mut at, mut frames) = (0, Frames::default());
    // bounded: each element read moves `at` past its header at least
    while at < b.len() {
        let (id, n) = vint(b, at)?;
        let (raw, m) = vint(b, at + n)?;
        at += n + m;
        if HOLDERS.contains(&id) {
            continue;
        }
        // an unsized element that holds no blocks is not read past
        let size = raw ^ 1 << (7 * m);
        let body = b.get(at..at.checked_add(usize::try_from(size).ok()?)?)?;
        at += body.len();
        if id == 0xA3 || id == 0xA1 {
            // its track, its time (2 bytes) and its flags, then its frame;
            // laced frames are not read one by one
            let (_, t) = vint(body, 0)?;
            if body.get(t + 2)? & 0x06 != 0 {
                return None;
            }
            frames.note(body.len().checked_sub(t + 3)? as u64, 1);
        }
    }
    Some(frames)
}

/// An Ogg Opus file's frames: its packets, read from its pages' lacing,
/// after its two headers (`OpusHead`, `OpusTags`); none for another
/// codec's.
fn ogg(b: &[u8]) -> Option<Frames> {
    let (mut at, mut start, mut size, mut seen, mut frames) = (0, None, 0u64, 0, Frames::default());
    while at < b.len() {
        let head = b.get(at..at + 27)?;
        if &head[..4] != b"OggS" {
            return None;
        }
        let lacing = b.get(at + 27..at + 27 + usize::from(head[26]))?;
        at += 27 + lacing.len();
        for &lace in lacing {
            let first = *start.get_or_insert(at);
            size += u64::from(lace);
            at += usize::from(lace);
            // a packet goes on past a lace of 255
            if lace == 255 {
                continue;
            }
            let packet = b.get(first..)?;
            match seen {
                0 if packet.starts_with(b"OpusHead") => {}
                1 if packet.starts_with(b"OpusTags") => {}
                0 | 1 => return None,
                _ => frames.note(size, 1),
            }
            (seen, start, size) = (seen + 1, None, 0);
        }
    }
    // its last page whole
    (at == b.len()).then_some(frames)
}

/// What an MP4's boxes say of its samples.
#[derive(Default)]
struct Samples {
    tracks: u32,
    /// `trex`'s default size, and the fragment's own (`tfhd`)
    default: Option<u64>,
    fragment: Option<u64>,
    frames: Frames,
}

/// An MP4's frames: its samples' sizes, as its sample table (`stsz`) lists
/// them or a fragmented one's runs (`trun`) do, with their defaults
/// (`tfhd`, else `trex`). None for other than one track.
fn mp4(b: &[u8]) -> Option<Frames> {
    let mut s = Samples::default();
    boxes(b, 0..b.len(), 0, &mut s)?;
    (s.tracks == 1).then_some(s.frames)
}

/// The boxes in `within`, read into `s`: those that hold others, at most
/// six deep, and those that size samples.
fn boxes(b: &[u8], within: Range<usize>, depth: u8, s: &mut Samples) -> Option<()> {
    let mut at = within.start;
    // bounded: each box read moves `at` past its 8-byte header at least
    while at < within.end {
        let (kind, body) = mp4_box(b, at, within.end)?;
        at = body.end;
        let d = b.get(body.clone())?;
        let word = |i: usize| Some(u64::from(u32::from_be_bytes(d.get(i..i.checked_add(4)?)?.try_into().ok()?)));
        let flags = || Some(word(0)? & 0xFF_FFFF);
        match &kind {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"mvex" | b"moof" | b"traf" if depth < 6 => {
                s.tracks += u32::from(&kind == b"trak");
                boxes(b, body, depth + 1, s)?;
            }
            // its size for every sample, or none and each one's
            b"stsz" => match (word(4)?, word(8)?) {
                (_, 0) => {}
                (0, n) => {
                    for i in 0..n as usize {
                        s.frames.note(word(12 + 4 * i)?, 1);
                    }
                }
                (size, n) => s.frames.note(size, n),
            },
            b"trex" => s.default = Some(word(16)?),
            // after its track: a base offset (8), a description (4) and a
            // duration (4), each when its flag says so, then the size
            b"tfhd" => {
                let f = flags()?;
                let size_at = 8 + [(0x1u64, 8usize), (0x2, 4), (0x8, 4)].iter().filter(|(bit, _)| f & bit != 0).map(|(_, n)| n).sum::<usize>();
                s.fragment = if f & 0x10 != 0 { Some(word(size_at)?) } else { None };
            }
            // its count, then a data offset and first flags when flagged,
            // then each sample's duration, size, flags and offset, those
            // its flags name
            b"trun" => {
                let (f, n) = (flags()?, word(4)? as usize);
                let first = 8 + [0x1u64, 0x4].iter().filter(|&&bit| f & bit != 0).count() * 4;
                let stride = [0x100u64, 0x200, 0x400, 0x800].iter().filter(|&&bit| f & bit != 0).count() * 4;
                let skip = usize::from(f & 0x100 != 0) * 4;
                if f & 0x200 != 0 {
                    // bounded by the box: a size past it does not read
                    for i in 0..n {
                        s.frames.note(word(first + i * stride + skip)?, 1);
                    }
                } else if n > 0 {
                    s.frames.note(s.fragment.or(s.default)?, n as u64);
                }
            }
            // compact sizes, rare: not read
            b"stz2" => return None,
            _ => {}
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two seconds of digital silence as each recorder writes a memo (the
    /// chat template's `MEMO_TYPES`; crates/e2e's `BROWSER_MEMOS`), made
    /// with FFmpeg 9.1 from `anullsrc`, and by Apple's encoder
    /// (`afconvert -d aac`); and eight seconds, past FFmpeg's second frame
    /// of sound.
    const SILENT: [(&str, &[u8]); 6] = [
        ("WebM/Opus, live", include_bytes!("../../e2e/fixtures/memo-silent-chrome.webm")),
        ("fragmented MP4/AAC", include_bytes!("../../e2e/fixtures/memo-silent-safari.m4a")),
        ("Ogg/Opus", include_bytes!("../../e2e/fixtures/memo-silent-opus.ogg")),
        ("MP4/AAC at 16 kHz", include_bytes!("../../e2e/fixtures/memo-silent-simplex.m4a")),
        ("MP4/AAC, Apple's encoder", include_bytes!("../../e2e/fixtures/memo-silent-apple.m4a")),
        ("MP4/AAC, 8 s: two frames of sound apart, FFmpeg's", include_bytes!("../../e2e/fixtures/memo-silent-long.m4a")),
    ];
    /// Sound, which is never silent: the e2e's quiet tones in each format;
    /// "Thank you." spoken (macOS `say`) 30 dB down, between digital
    /// silence; and pink noise whose loudest 20 ms is -80 dBFS.
    const SOUND: [(&str, &[u8]); 6] = [
        ("WebM/Opus tone", include_bytes!("../../e2e/fixtures/memo-chrome.webm")),
        ("fragmented MP4/AAC tone", include_bytes!("../../e2e/fixtures/memo-safari.m4a")),
        ("Ogg/Opus tone", include_bytes!("../../e2e/fixtures/memo-opus.ogg")),
        ("MP4/AAC tone at 16 kHz", include_bytes!("../../e2e/fixtures/memo-simplex.m4a")),
        ("quiet speech", include_bytes!("../../e2e/fixtures/memo-quiet-thank-you.webm")),
        ("near-silent noise", include_bytes!("../../e2e/fixtures/memo-noise.webm")),
    ];

    /// Goal: a memo of digital silence is silent, in each recorder's
    /// container; a memo with any sound (a quiet tone, quiet speech,
    /// noise at -80 dBFS) never is.
    #[test]
    fn digital_silence_is_silent_and_any_sound_is_not() {
        for (what, audio) in SILENT {
            assert!(silent(audio), "{what}");
        }
        for (what, audio) in SOUND {
            assert!(!silent(audio), "{what}");
        }
    }

    /// Invalid: what does not read is not silent (sent on as before): no
    /// frames, a WAV, a file cut short, laced blocks, another codec in Ogg,
    /// an MP4 of no track, compact MP4 sizes, and bytes that are no audio.
    #[test]
    fn what_does_not_read_is_not_silent() {
        let (webm, ogg, mp4) = (SILENT[0].1, SILENT[2].1, SILENT[3].1);
        assert!(!silent(&webm[..64]), "WebM cut before its first block");
        assert!(!silent(&ogg[..ogg.len() - 3]), "Ogg cut inside its last page");
        assert!(!silent(&mp4[..mp4.len() / 2]), "MP4 cut inside its boxes");
        let wav = [b"RIFF".as_slice(), &[0; 4], b"WAVEfmt ", &[0; 64]].concat();
        assert!(!silent(&wav), "a WAV is not read");
        assert!(!silent(b""), "nothing");
        assert!(!silent(&[0x1A, 0x45, 0xDF, 0xA3]), "an EBML header alone");
        let block = |flags: u8, frame: &[u8]| [&[0xA3, 0x80 | (4 + frame.len() as u8), 0x81, 0, 0, flags][..], frame].concat();
        let webm = |blocks: &[Vec<u8>]| [&[0x1A, 0x45, 0xDF, 0xA3, 0x80][..], &blocks.concat()].concat();
        let (hush, sound) = (block(0x80, &[0xFC]), block(0x80, &[0xFC; 20]));
        assert!(silent(&webm(&[hush.clone(), hush.clone()])), "1-byte frames, unlaced");
        assert!(silent(&webm(&[sound.clone(), hush.clone(), sound.clone(), hush.clone()])), "frames of sound apart: an encoder's");
        assert!(!silent(&webm(&[hush.clone(), sound.clone(), sound.clone()])), "two frames of sound in a row");
        assert!(!silent(&webm(std::slice::from_ref(&sound))), "sound alone");
        assert!(!silent(&webm(&[block(0x82, &[0xFC])])), "laced");
        let mut vorbis = ogg.to_vec();
        let head = vorbis.windows(8).position(|w| w == b"OpusHead").unwrap();
        vorbis[head..head + 8].copy_from_slice(b"\x01vorbis\0");
        assert!(!silent(&vorbis), "Ogg of another codec");
        let mut two = mp4.to_vec();
        let trak = two.windows(4).position(|w| w == b"trak").unwrap();
        two[trak..trak + 4].copy_from_slice(b"free");
        assert!(!silent(&two), "no track");
        let mut stz2 = mp4.to_vec();
        let stsz = stz2.windows(4).position(|w| w == b"stsz").unwrap();
        stz2[stsz..stsz + 4].copy_from_slice(b"stz2");
        assert!(!silent(&stz2), "compact sizes");
    }
}
