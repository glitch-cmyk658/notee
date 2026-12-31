//! JSON-RPC framing shared by the NoteE LSP server and its Python language
//! server proxy. LSP messages are `Content-Length` framed JSON on a byte
//! stream; header names are case-insensitive.

use std::io::{BufRead, Write};

use serde_json::Value;

pub(crate) enum Frame {
    Message(Value),
    ParseError,
}

pub(crate) fn read_message(reader: &mut impl BufRead) -> std::io::Result<Option<Frame>> {
    let mut length: Option<usize> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let header = line.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                length = value.trim().parse().ok();
            }
        }
    }
    let Some(length) = length else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            tr!(
                "缺少 Content-Length 请求头",
                "missing Content-Length header"
            ),
        ));
    };
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    match serde_json::from_slice(&body) {
        Ok(message) => Ok(Some(Frame::Message(message))),
        Err(_) => Ok(Some(Frame::ParseError)),
    }
}

pub(crate) fn write_message(writer: &mut impl Write, message: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(message)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}
