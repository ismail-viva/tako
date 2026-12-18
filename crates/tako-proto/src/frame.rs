//! Length-delimited frames: a 4-byte big-endian payload length, then the payload (one UTF-8
//! JSON-RPC message). Empty frames and frames over [`MAX_FRAME`] are errors, and the connection
//! that sent one is closed, since the stream can't be trusted after it.

/// The largest payload accepted, in bytes (16 MiB). Step 8.3 raised it from 1 MiB: the task
/// board for 5,000 tasks is about 1.5 MB.
pub const MAX_FRAME: usize = 16 << 20;

/// Bytes in the length prefix.
pub const HEADER: usize = 4;

/// Why a frame was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// The length prefix is zero.
    #[error("empty frame")]
    Empty,
    /// The length prefix is over the limit.
    #[error("frame of {0} bytes is over the {MAX_FRAME} byte limit")]
    TooLarge(usize),
}

/// Encodes one payload as a frame.
///
/// # Errors
///
/// [`FrameError`] when the payload is empty or over [`MAX_FRAME`].
pub fn encode(payload: &[u8]) -> Result<Vec<u8>, FrameError> {
    let len = check(payload.len())?;
    let mut out = Vec::with_capacity(HEADER + payload.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

fn check(len: usize) -> Result<u32, FrameError> {
    if len == 0 {
        return Err(FrameError::Empty);
    }
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge(len));
    }
    u32::try_from(len).map_err(|_| FrameError::TooLarge(len))
}

/// Splits a byte stream into frames, however the bytes arrive.
#[derive(Debug, Default)]
pub struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    /// An empty decoder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds bytes read from the stream.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next complete payload, `None` when more bytes are needed. A frame's length is
    /// checked as soon as its header is in, so an oversize frame is refused before its body is
    /// read.
    ///
    /// # Errors
    ///
    /// [`FrameError`] for an empty or oversize frame; the decoder should then be dropped.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, FrameError> {
        let Some(header) = self.buf.first_chunk::<HEADER>() else {
            return Ok(None);
        };
        let len = u32::from_be_bytes(*header) as usize;
        check(len)?;
        if self.buf.len() < HEADER + len {
            return Ok(None);
        }
        let payload = self.buf[HEADER..HEADER + len].to_vec();
        self.buf.drain(..HEADER + len);
        Ok(Some(payload))
    }

    /// Bytes held that don't make a whole frame yet.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.buf.len()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn round_trip() {
        let mut d = Decoder::new();
        d.push(&encode(b"{}").unwrap());
        d.push(&encode(b"[1]").unwrap());
        assert_eq!(d.next_frame().unwrap().unwrap(), b"{}");
        assert_eq!(d.next_frame().unwrap().unwrap(), b"[1]");
        assert_eq!(d.next_frame().unwrap(), None);
        assert_eq!(d.pending(), 0);
    }

    #[test]
    fn bad_lengths_are_refused() {
        assert_eq!(encode(b""), Err(FrameError::Empty));
        assert_eq!(
            encode(&vec![b'x'; MAX_FRAME + 1]),
            Err(FrameError::TooLarge(MAX_FRAME + 1))
        );
        assert!(encode(&vec![b'x'; MAX_FRAME]).is_ok());
        let mut d = Decoder::new();
        d.push(&[0, 0, 0, 0]);
        assert_eq!(d.next_frame(), Err(FrameError::Empty));
        let mut d = Decoder::new();
        d.push(&[0xff, 0xff, 0xff, 0xff]);
        assert_eq!(d.next_frame(), Err(FrameError::TooLarge(0xffff_ffff)));
        let mut d = Decoder::new();
        d.push(&[0, 0, 0]);
        assert_eq!(d.next_frame(), Ok(None));
    }

    proptest! {
        #[test]
        fn any_split_gives_the_same_frames(
            payloads in prop::collection::vec(prop::collection::vec(any::<u8>(), 1..64), 1..8),
            cuts in prop::collection::vec(1usize..16, 1..32),
        ) {
            let stream: Vec<u8> = payloads.iter().flat_map(|p| encode(p).unwrap()).collect();
            let mut d = Decoder::new();
            let mut got = Vec::new();
            let mut at = 0;
            for cut in cuts.iter().cycle() {
                if at >= stream.len() { break; }
                let end = (at + cut).min(stream.len());
                d.push(&stream[at..end]);
                at = end;
                while let Some(p) = d.next_frame().unwrap() { got.push(p); }
            }
            prop_assert_eq!(got, payloads);
        }

        #[test]
        fn random_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..256)) {
            let mut d = Decoder::new();
            d.push(&bytes);
            while let Ok(Some(_)) = d.next_frame() {}
        }
    }
}
