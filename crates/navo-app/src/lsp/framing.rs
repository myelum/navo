//! Bounded stdio JSON-RPC framing (`Content-Length` headers + JSON payloads) for the opt-in
//! LSP bridge. Caps header line length, header count and body size before allocating memory.

use std::io::{self, BufRead, Write};

use serde_json::Value;

/// Maximum JSON-RPC message payload accepted from a language server (8 MiB).
pub const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;

/// Maximum bytes read for a single header line before rejecting the stream.
const MAX_HEADER_LINE_BYTES: usize = 4096;

/// Maximum header lines allowed before the blank separator line.
const MAX_HEADERS: usize = 32;

/// Why reading or writing a framed JSON-RPC message failed.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("I/O error on LSP stream: {0}")]
    Io(#[from] io::Error),
    #[error("LSP header line exceeded {MAX_HEADER_LINE_BYTES} bytes")]
    HeaderTooLong,
    #[error("LSP message exceeded {MAX_HEADERS} headers")]
    TooManyHeaders,
    #[error("LSP message missing Content-Length header")]
    MissingContentLength,
    #[error("LSP message contained duplicate Content-Length headers")]
    DuplicateContentLength,
    #[error("invalid LSP Content-Length header: {0}")]
    InvalidContentLength(String),
    #[error("LSP message size {len} bytes exceeds cap of {cap} bytes")]
    MessageTooLarge { len: usize, cap: usize },
    #[error("unexpected EOF while reading LSP message body")]
    UnexpectedEof,
    #[error("invalid JSON in LSP payload: {0}")]
    Json(#[from] serde_json::Error),
}

/// Reads one `\n`-terminated header line up to `limit` bytes. Returns `Ok(None)` on clean EOF
/// before any byte was read; returns `Err(HeaderTooLong)` if no newline arrives within `limit`.
fn read_header_line<R: BufRead>(
    reader: &mut R,
    limit: usize,
) -> Result<Option<Vec<u8>>, FrameError> {
    let mut line = Vec::new();
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err(FrameError::UnexpectedEof)
            };
        }
        if let Some(pos) = buf.iter().position(|&byte| byte == b'\n') {
            let take = pos + 1;
            if line.len() + take > limit {
                return Err(FrameError::HeaderTooLong);
            }
            line.extend_from_slice(&buf[..take]);
            reader.consume(take);
            return Ok(Some(line));
        }
        let available = buf.len();
        if line.len() + available > limit {
            return Err(FrameError::HeaderTooLong);
        }
        line.extend_from_slice(buf);
        reader.consume(available);
    }
}

/// Reads one `Content-Length`-framed payload from `reader`, enforcing `max_bytes` before
/// allocating the body buffer. Returns `Ok(None)` on clean EOF between messages.
pub fn read_frame<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, FrameError> {
    let mut content_length: Option<usize> = None;
    let mut headers_seen = 0usize;

    loop {
        let Some(raw_line) = read_header_line(reader, MAX_HEADER_LINE_BYTES)? else {
            return if headers_seen == 0 {
                Ok(None)
            } else {
                Err(FrameError::UnexpectedEof)
            };
        };
        let text = std::str::from_utf8(&raw_line)
            .map_err(|_| FrameError::InvalidContentLength("non-UTF-8 header".to_owned()))?;
        let trimmed = text.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        headers_seen += 1;
        if headers_seen > MAX_HEADERS {
            return Err(FrameError::TooManyHeaders);
        }
        if let Some((name, value)) = trimmed.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            if content_length.is_some() {
                return Err(FrameError::DuplicateContentLength);
            }
            let value = value.trim();
            let parsed = value
                .parse::<usize>()
                .map_err(|_| FrameError::InvalidContentLength(value.to_owned()))?;
            content_length = Some(parsed);
        }
    }

    let len = content_length.ok_or(FrameError::MissingContentLength)?;
    if len > max_bytes {
        return Err(FrameError::MessageTooLarge {
            len,
            cap: max_bytes,
        });
    }
    let mut body = vec![0_u8; len];
    reader.read_exact(&mut body).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            FrameError::UnexpectedEof
        } else {
            FrameError::Io(error)
        }
    })?;
    Ok(Some(body))
}

/// Reads and parses one framed JSON-RPC message from `reader`, returning `Ok(None)` at clean EOF.
pub fn read_json<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<Value>, FrameError> {
    let Some(bytes) = read_frame(reader, max_bytes)? else {
        return Ok(None);
    };
    Ok(Some(serde_json::from_slice(&bytes)?))
}

/// Writes one `Content-Length`-framed byte payload to `writer` and flushes.
pub fn write_frame<W: Write>(writer: &mut W, payload: &[u8]) -> io::Result<()> {
    writer.write_all(b"Content-Length: ")?;
    write!(writer, "{}\r\n\r\n", payload.len())?;
    writer.write_all(payload)?;
    writer.flush()
}

/// Serializes `value` as JSON and writes it as a `Content-Length`-framed message.
#[cfg(test)]
pub fn write_json<W: Write>(writer: &mut W, value: &Value) -> Result<(), FrameError> {
    let bytes = serde_json::to_vec(value)?;
    write_frame(writer, &bytes)?;
    Ok(())
}
