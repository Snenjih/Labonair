// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Content-Length framing for LSP stdio transports.

const DEFAULT_MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// Longest header block accepted before its separator; independent of the body limit.
const MAX_HEADER_BYTES: usize = 16 * 1024;

/// Errors produced while recovering Content-Length framed messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameError {
    MissingContentLength,
    InvalidContentLength,
    BodyTooLarge(usize),
    HeaderTooLarge,
    TruncatedInput,
}

/// Incremental, recoverable LSP Content-Length framer. An oversized body is
/// discarded as it arrives, without buffering it, so the next frame parses.
#[derive(Debug)]
pub struct ContentLengthFramer {
    buffer: Vec<u8>,
    max_body_size: usize,
    skip_remaining: usize,
}

impl ContentLengthFramer {
    pub fn new(max_body_size: usize) -> Self {
        Self {
            buffer: Vec::new(),
            max_body_size,
            skip_remaining: 0,
        }
    }

    /// Adds bytes and returns every complete frame or recoverable frame error.
    /// A malformed header is discarded through its separator, and the body of
    /// an oversized frame is skipped, so a subsequent valid message can still
    /// be processed.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Result<Vec<u8>, FrameError>> {
        let skipped = self.skip_remaining.min(bytes.len());
        self.skip_remaining -= skipped;
        self.buffer.extend_from_slice(&bytes[skipped..]);
        let mut frames = Vec::new();
        loop {
            if find_header_separator(&self.buffer).is_none() && self.buffer.len() > MAX_HEADER_BYTES
            {
                self.buffer.clear();
                frames.push(Err(FrameError::HeaderTooLarge));
                break;
            }
            let Some((separator, separator_len)) = find_header_separator(&self.buffer) else {
                break;
            };
            let body_start = separator + separator_len;
            let headers = &self.buffer[..separator];
            let Some(length_header) = headers.split(|byte| *byte == b'\n').find_map(|line| {
                let colon = line.iter().position(|byte| *byte == b':')?;
                let (name, value) = line.split_at(colon);
                if name.eq_ignore_ascii_case(b"content-length") {
                    Some(&value[1..])
                } else {
                    None
                }
            }) else {
                self.buffer.drain(..body_start);
                frames.push(Err(FrameError::MissingContentLength));
                continue;
            };
            let Ok(length_text) = std::str::from_utf8(length_header) else {
                self.buffer.drain(..body_start);
                frames.push(Err(FrameError::InvalidContentLength));
                continue;
            };
            let Ok(length) = length_text.trim().parse::<usize>() else {
                self.buffer.drain(..body_start);
                frames.push(Err(FrameError::InvalidContentLength));
                continue;
            };
            if length > self.max_body_size {
                let available = self.buffer.len() - body_start;
                let skipped = length.min(available);
                self.buffer.drain(..body_start + skipped);
                self.skip_remaining = length - skipped;
                frames.push(Err(FrameError::BodyTooLarge(length)));
                continue;
            }
            if self.buffer.len() < body_start.saturating_add(length) {
                break;
            }
            let body = self.buffer[body_start..body_start + length].to_vec();
            self.buffer.drain(..body_start + length);
            frames.push(Ok(body));
        }
        frames
    }

    /// Reports an incomplete header or body when the transport reaches EOF.
    pub fn finish(&mut self) -> Option<FrameError> {
        let truncated = !self.buffer.is_empty() || self.skip_remaining > 0;
        self.buffer.clear();
        self.skip_remaining = 0;
        truncated.then_some(FrameError::TruncatedInput)
    }
}

impl Default for ContentLengthFramer {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_FRAME_BYTES)
    }
}

fn find_header_separator(bytes: &[u8]) -> Option<(usize, usize)> {
    let crlf = bytes.windows(4).position(|window| window == b"\r\n\r\n");
    let lf = bytes.windows(2).position(|window| window == b"\n\n");
    match (crlf, lf) {
        (Some(a), Some(b)) if a + 2 <= b => Some((a, 4)),
        (Some(a), _) => Some((a, 4)),
        (_, Some(b)) => Some((b, 2)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_split_across_pushes_survives_a_small_body_limit() {
        let mut framer = ContentLengthFramer::new(4);
        assert!(framer.push(b"Content-Length").is_empty());
        assert_eq!(framer.push(b": 2\r\n\r\n{}"), vec![Ok(b"{}".to_vec())]);
    }

    #[test]
    fn an_oversized_header_block_is_rejected() {
        let mut framer = ContentLengthFramer::default();
        let frames = framer.push(&vec![b'a'; MAX_HEADER_BYTES + 1]);
        assert_eq!(frames, vec![Err(FrameError::HeaderTooLarge)]);
    }

    #[test]
    fn eof_while_skipping_an_oversized_body_is_truncated_input() {
        let mut framer = ContentLengthFramer::new(4);
        let frames = framer.push(b"Content-Length: 10\r\n\r\nabc");
        assert_eq!(frames, vec![Err(FrameError::BodyTooLarge(10))]);
        assert_eq!(framer.finish(), Some(FrameError::TruncatedInput));
        assert_eq!(framer.finish(), None);
    }

    #[test]
    fn eof_between_frames_is_clean() {
        let mut framer = ContentLengthFramer::default();
        assert_eq!(framer.push(b"Content-Length: 2\r\n\r\n{}").len(), 1);
        assert_eq!(framer.finish(), None);
    }
}
