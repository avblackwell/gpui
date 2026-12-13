//! The wire format of Qt's QML debug server, as the QML debugger needs it: packets framed
//! by a little-endian length, `QDataStream` values inside (big-endian, strings as UTF-16),
//! a handshake naming the services, then messages for the `V8Debugger` service holding
//! JSON requests, responses and events. See qpacketprotocol.cpp, qqmldebugconnection.cpp
//! and qv4debugservice.cpp in qtdeclarative.

use serde_json::{json, Value};

pub const SERVER_ID: &str = "QDeclarativeDebugServer";
pub const CLIENT_ID: &str = "QDeclarativeDebugClient";
pub const SERVICE: &str = "V8Debugger";
const PROTOCOL_VERSION: i32 = 1;
/// `QDataStream::Qt_6_0`; the server answers with the version both sides speak.
const DATA_STREAM_VERSION: i32 = 20;

/// Writes `QDataStream` values.
#[derive(Default)]
pub struct Writer(Vec<u8>);

impl Writer {
    pub fn int(mut self, value: i32) -> Self {
        self.0.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn bool(mut self, value: bool) -> Self {
        self.0.push(u8::from(value));
        self
    }

    pub fn string(mut self, value: &str) -> Self {
        let units: Vec<u8> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        self.0
            .extend_from_slice(&(units.len() as u32).to_be_bytes());
        self.0.extend_from_slice(&units);
        self
    }

    pub fn strings(mut self, values: &[&str]) -> Self {
        self.0
            .extend_from_slice(&(values.len() as u32).to_be_bytes());
        values.iter().fold(self, |w, v| w.string(v))
    }

    pub fn bytes(mut self, value: &[u8]) -> Self {
        self.0
            .extend_from_slice(&(value.len() as u32).to_be_bytes());
        self.0.extend_from_slice(value);
        self
    }

    pub fn finish(self) -> Vec<u8> {
        self.0
    }
}

/// Reads `QDataStream` values.
pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub fn at_end(&self) -> bool {
        self.at >= self.data.len()
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let slice = self.data.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(slice)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    pub fn int(&mut self) -> Option<i32> {
        Some(i32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    pub fn string(&mut self) -> Option<String> {
        let len = self.u32()?;
        if len == u32::MAX {
            return Some(String::new());
        }
        let raw = self.take(len as usize)?;
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        String::from_utf16(&units).ok()
    }

    pub fn strings(&mut self) -> Option<Vec<String>> {
        let count = self.u32()?;
        (0..count).map(|_| self.string()).collect()
    }

    pub fn bytes(&mut self) -> Option<Vec<u8>> {
        let len = self.u32()?;
        if len == u32::MAX {
            return Some(Vec::new());
        }
        Some(self.take(len as usize)?.to_vec())
    }
}

/// A packet with its length header: the length counts the header's own four bytes.
pub fn frame(payload: &[u8]) -> Vec<u8> {
    let mut out = ((payload.len() + 4) as i32).to_le_bytes().to_vec();
    out.extend_from_slice(payload);
    out
}

/// Splits a byte stream into packets.
#[derive(Default)]
pub struct Deframer {
    buffer: Vec<u8>,
}

impl Deframer {
    /// Adds `data` and returns the packets now complete. `None` if the stream is broken.
    pub fn push(&mut self, data: &[u8]) -> Option<Vec<Vec<u8>>> {
        self.buffer.extend_from_slice(data);
        let mut packets = Vec::new();
        loop {
            if self.buffer.len() < 4 {
                return Some(packets);
            }
            let size = i32::from_le_bytes(self.buffer[..4].try_into().ok()?);
            if size < 4 {
                return None;
            }
            let size = size as usize;
            if self.buffer.len() < size {
                return Some(packets);
            }
            packets.push(self.buffer[4..size].to_vec());
            self.buffer.drain(..size);
        }
    }
}

/// The client's handshake, asking for the debugger service.
pub fn hello() -> Vec<u8> {
    Writer::default()
        .string(SERVER_ID)
        .int(0)
        .int(PROTOCOL_VERSION)
        .strings(&[SERVICE])
        .int(DATA_STREAM_VERSION)
        // Several messages may share a packet.
        .bool(true)
        .finish()
}

/// The services the server offers, from its handshake answer.
pub fn parse_hello(packet: &[u8]) -> Option<Vec<String>> {
    let mut reader = Reader::new(packet);
    if reader.string()? != CLIENT_ID || reader.int()? != 0 || reader.int()? != PROTOCOL_VERSION {
        return None;
    }
    reader.strings()
}

/// A packet for the debugger service holding one message of `kind` ("connect",
/// "v8request", "interrupt" or "disconnect") with a JSON `payload`.
pub fn service_message(kind: &str, payload: &[u8]) -> Vec<u8> {
    let message = Writer::default()
        .bytes(b"V8DEBUG")
        .bytes(kind.as_bytes())
        .bytes(payload)
        .finish();
    Writer::default().string(SERVICE).bytes(&message).finish()
}

/// What the server sent on the debugger service, one entry per message: its kind
/// ("v8message", "connect", ...) and payload. Packets for other services give nothing.
pub fn parse_service_packet(packet: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let mut reader = Reader::new(packet);
    if reader.string()? != SERVICE {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    while !reader.at_end() {
        let message = reader.bytes()?;
        let mut inner = Reader::new(&message);
        if inner.bytes()? != b"V8DEBUG" {
            continue;
        }
        let kind = String::from_utf8(inner.bytes()?).ok()?;
        let payload = if inner.at_end() {
            Vec::new()
        } else {
            inner.bytes()?
        };
        out.push((kind, payload));
    }
    Some(out)
}

/// A request's JSON.
pub fn request(seq: u64, command: &str, arguments: Option<Value>) -> Vec<u8> {
    let mut value = json!({"seq": seq, "type": "request", "command": command});
    if let Some(arguments) = arguments {
        value["arguments"] = arguments;
    }
    serde_json::to_vec(&value).expect("JSON values serialize")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip() {
        let data = Writer::default()
            .string("héllo")
            .int(-3)
            .strings(&["a", "bc"])
            .bytes(b"xyz")
            .bool(true)
            .finish();
        let mut reader = Reader::new(&data);
        assert_eq!(reader.string().as_deref(), Some("héllo"));
        assert_eq!(reader.int(), Some(-3));
        assert_eq!(reader.strings(), Some(vec!["a".into(), "bc".into()]));
        assert_eq!(reader.bytes(), Some(b"xyz".to_vec()));
        assert_eq!(data.last(), Some(&1));
        // A short packet reads as nothing rather than panicking.
        assert_eq!(Reader::new(&[0, 0, 0, 9, 0]).string(), None);
    }

    #[test]
    fn packets_are_framed_and_split() {
        let one = frame(b"abc");
        assert_eq!(&one[..4], &7i32.to_le_bytes());
        let mut stream = one.clone();
        stream.extend(frame(b""));
        stream.extend(frame(b"defg"));
        let mut deframer = Deframer::default();
        // Arriving in pieces.
        assert_eq!(deframer.push(&stream[..5]), Some(vec![]));
        assert_eq!(
            deframer.push(&stream[5..]),
            Some(vec![b"abc".to_vec(), vec![], b"defg".to_vec()])
        );
        assert_eq!(Deframer::default().push(&[1, 0, 0, 0]), None);
    }

    #[test]
    fn the_handshake_and_service_messages_read_back() {
        // The server's answer, as qqmldebugserver.cpp writes it.
        let answer = Writer::default()
            .string(CLIENT_ID)
            .int(0)
            .int(1)
            .strings(&["V8Debugger", "QmlInspector"])
            .finish();
        assert_eq!(
            parse_hello(&answer),
            Some(vec!["V8Debugger".into(), "QmlInspector".into()])
        );
        assert_eq!(parse_hello(&hello()), None, "not an answer");

        let packet = service_message("v8request", br#"{"seq":1}"#);
        let mut reader = Reader::new(&packet);
        assert_eq!(reader.string().as_deref(), Some(SERVICE));
        let message = reader.bytes().unwrap();
        let mut inner = Reader::new(&message);
        assert_eq!(inner.bytes(), Some(b"V8DEBUG".to_vec()));
        assert_eq!(inner.bytes(), Some(b"v8request".to_vec()));

        // Two messages in one packet, and one with no payload.
        let first = Writer::default()
            .bytes(b"V8DEBUG")
            .bytes(b"v8message")
            .bytes(b"{}")
            .finish();
        let second = Writer::default()
            .bytes(b"V8DEBUG")
            .bytes(b"connect")
            .finish();
        let both = Writer::default()
            .string(SERVICE)
            .bytes(&first)
            .bytes(&second)
            .finish();
        assert_eq!(
            parse_service_packet(&both),
            Some(vec![
                ("v8message".into(), b"{}".to_vec()),
                ("connect".into(), vec![]),
            ])
        );
        let other = Writer::default()
            .string("QmlInspector")
            .bytes(b"x")
            .finish();
        assert_eq!(parse_service_packet(&other), Some(vec![]));

        let json: Value =
            serde_json::from_slice(&request(4, "continue", Some(json!({"stepaction": "next"}))))
                .unwrap();
        assert_eq!(json["command"], "continue");
        assert_eq!(json["arguments"]["stepaction"], "next");
        assert_eq!(json["seq"], 4);
    }
}
