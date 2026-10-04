//! LSP's base protocol: `Content-Length: n\r\n\r\n` and n bytes of JSON.

use serde_json::Value;
use std::io::{self, BufRead, Write};

/// Biggest message accepted; a peer is not trusted with more memory.
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
/// Longest header line accepted.
const MAX_HEADER_LINE: usize = 1024;
/// Most header lines in one message.
const MAX_HEADERS: usize = 16;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

/// One header line without its line break; `None` at the end of the input.
fn read_header_line(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err(invalid("the input ended inside a header"))
            };
        }
        let newline = available.iter().position(|&byte| byte == b'\n');
        let take = newline.map_or(available.len(), |at| at + 1);
        if line.len() + take > MAX_HEADER_LINE {
            return Err(invalid("a header line is too long"));
        }
        line.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline.is_some() {
            break;
        }
    }
    let text = String::from_utf8(line).map_err(|_| invalid("a header is not UTF-8"))?;
    Ok(Some(text.trim_end_matches(['\r', '\n']).to_string()))
}

/// The next message, or `None` when the peer closed the connection between
/// two messages.
pub fn read_message(reader: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    for _ in 0..MAX_HEADERS {
        let Some(line) = read_header_line(reader)? else {
            return if length.is_none() {
                Ok(None)
            } else {
                Err(invalid("the input ended inside a header"))
            };
        };
        if line.is_empty() {
            let length = length.ok_or_else(|| invalid("a message without Content-Length"))?;
            if length > MAX_MESSAGE_BYTES {
                return Err(invalid("a message is too long"));
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body)?;
            return serde_json::from_slice(&body)
                .map(Some)
                .map_err(|error| invalid(&format!("a message is not JSON: {error}")));
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                length = Some(
                    value
                        .trim()
                        .parse::<usize>()
                        .map_err(|_| invalid("Content-Length is not a number"))?,
                );
            }
        }
    }
    Err(invalid("too many headers"))
}

/// `message` as the bytes to write: header and body.
pub fn frame(message: &Value) -> io::Result<Vec<u8>> {
    let body = serde_json::to_vec(message)?;
    let mut bytes = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    bytes.extend_from_slice(&body);
    Ok(bytes)
}

pub fn write_message(writer: &mut impl Write, message: &Value) -> io::Result<()> {
    writer.write_all(&frame(message)?)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_message_survives_a_round_trip_and_the_end_is_none() {
        let mut bytes = Vec::new();
        write_message(&mut bytes, &json!({ "id": 1, "méthode": "é" })).unwrap();
        write_message(&mut bytes, &json!(2)).unwrap();
        let mut reader = io::Cursor::new(bytes);
        assert_eq!(
            read_message(&mut reader).unwrap(),
            Some(json!({ "id": 1, "méthode": "é" }))
        );
        assert_eq!(read_message(&mut reader).unwrap(), Some(json!(2)));
        assert_eq!(read_message(&mut reader).unwrap(), None);
    }

    #[test]
    fn other_headers_and_any_case_are_accepted() {
        let body = br#"{"a":1}"#;
        let mut input =
            format!("content-length: {}\r\nContent-Type: x\r\n\r\n", body.len()).into_bytes();
        input.extend_from_slice(body);
        assert_eq!(
            read_message(&mut io::Cursor::new(input)).unwrap(),
            Some(json!({ "a": 1 }))
        );
    }

    #[test]
    fn hostile_input_is_an_error_not_an_allocation() {
        let read = |text: &str| read_message(&mut io::Cursor::new(text.as_bytes().to_vec()));
        assert!(read("Content-Length: 99999999999\r\n\r\n").is_err());
        assert!(read("Content-Length: abc\r\n\r\n").is_err());
        assert!(read("X: y\r\n\r\n{}").is_err(), "no length");
        assert!(read(&format!("X: {}\r\n\r\n", "a".repeat(5000))).is_err());
        assert!(
            read("Content-Length: 10\r\n\r\n{}").is_err(),
            "truncated body"
        );
        assert!(read("Content-Length: 2\r\n\r\n{x").is_err(), "not JSON");
        let many = "X: y\r\n".repeat(40);
        assert!(read(&format!("{many}Content-Length: 2\r\n\r\n{{}}")).is_err());
    }
}
