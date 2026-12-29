//! What the app and the recognizer's process say to each other: frames of
//! one kind byte, a length and a body, over the process's own pipes.

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

const MESSAGE: u8 = b'm';
const AUDIO: u8 = b'a';
/// More than any frame the app sends; a larger length is a broken pipe.
const MAX_FRAME: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Ask {
    /// The first message, once: the files to load.
    Load {
        model: String,
        /// Finds the pauses; dictation works without it.
        silence: Option<String>,
        /// Keep off the graphics chip.
        cpu: bool,
    },
    /// Audio that follows belongs to a new dictation.
    Begin {
        language: Option<String>,
        words: Vec<String>,
    },
    /// No more audio: answer with the final text.
    Finish,
    /// Drop the dictation; nothing more is said about it.
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Say {
    /// A step of loading is done; the next may take a while too.
    Loading,
    Loaded {
        backend: String,
        /// The model is told the person's words, so they need no mending.
        takes_words: bool,
    },
    /// Everything heard so far in this dictation.
    Partial { text: String },
    Final { text: String },
    /// The cancelled dictation is gone; the next may begin.
    Cancelled,
    Failed { error: String },
}

pub enum Frame<T> {
    Message(T),
    /// Only the recognizer is sent any.
    #[cfg_attr(not(feature = "engine"), allow(dead_code))]
    Audio(Vec<f32>),
}

pub fn send<T: Serialize>(out: &mut impl Write, message: &T) -> io::Result<()> {
    let body = serde_json::to_vec(message)?;
    write_frame(out, MESSAGE, &body)
}

/// Mono samples at `crate::RATE`.
pub fn send_audio(out: &mut impl Write, samples: &[f32]) -> io::Result<()> {
    for part in samples.chunks(MAX_FRAME / 4) {
        let mut body = Vec::with_capacity(part.len() * 4);
        for sample in part {
            body.extend_from_slice(&sample.to_le_bytes());
        }
        write_frame(out, AUDIO, &body)?;
    }
    Ok(())
}

fn write_frame(out: &mut impl Write, kind: u8, body: &[u8]) -> io::Result<()> {
    out.write_all(&[kind])?;
    out.write_all(&(body.len() as u32).to_le_bytes())?;
    out.write_all(body)?;
    out.flush()
}

/// `None` when the other side closed between two frames.
pub fn read<T: for<'a> Deserialize<'a>>(from: &mut impl Read) -> io::Result<Option<Frame<T>>> {
    let mut kind = [0u8; 1];
    if from.read(&mut kind)? == 0 {
        return Ok(None);
    }
    let mut length = [0u8; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "speech frame is too large"));
    }
    let mut body = vec![0u8; length];
    from.read_exact(&mut body)?;
    match kind[0] {
        MESSAGE => Ok(Some(Frame::Message(serde_json::from_slice(&body)?))),
        AUDIO => Ok(Some(Frame::Audio(
            body.chunks_exact(4)
                .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                .collect(),
        ))),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unknown speech frame {other}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_come_back_as_they_went() {
        let mut pipe = Vec::new();
        let begin = Ask::Begin { language: Some("fr".into()), words: vec!["Dragent".into()] };
        send(&mut pipe, &begin).unwrap();
        send_audio(&mut pipe, &[0.0, -1.0, 0.25]).unwrap();
        let mut from = pipe.as_slice();
        assert!(matches!(read::<Ask>(&mut from).unwrap(), Some(Frame::Message(ask)) if ask == begin));
        assert!(
            matches!(read::<Ask>(&mut from).unwrap(), Some(Frame::Audio(a)) if a == [0.0, -1.0, 0.25])
        );
        assert!(read::<Ask>(&mut from).unwrap().is_none());
    }

    #[test]
    fn a_broken_pipe_is_an_error_not_a_huge_wait() {
        let mut cut = Vec::new();
        send_audio(&mut cut, &[0.5; 8]).unwrap();
        cut.truncate(12);
        assert!(read::<Ask>(&mut cut.as_slice()).is_err());
        let huge = [MESSAGE, 0xff, 0xff, 0xff, 0xff];
        assert!(read::<Ask>(&mut huge.as_slice()).is_err());
    }
}
