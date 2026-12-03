//! MTProto transports: the wire formats and a blocking connection.
//!
//! Three formats are defined by the protocol:
//!
//! | transport     | header        | length prefix                                   |
//! |---------------|---------------|-------------------------------------------------|
//! | abridged      | `ef`          | one byte (`len / 4`), or `7f` + three bytes LE  |
//! | intermediate  | `eeeeeeee`    | four bytes LE                                    |
//! | full          | none          | four bytes LE, the length includes itself        |
//!
//! In every format the top bit of the length marks a quick acknowledgement
//! instead of a packet: the remaining bits are the id of the message that is
//! being acknowledged.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::error::ClientError;

/// The largest packet a transport accepts, as in the reference client.
pub const MAX_PACKET: usize = 2 * 1024 * 1024;

/// A bidirectional byte stream: a TCP socket, a TLS stream or a test pipe.
pub trait ByteStream {
    /// Reads up to `buf.len()` bytes. Returns 0 at the end of the stream and
    /// [`io::ErrorKind::WouldBlock`] (or `TimedOut`) when nothing arrived
    /// within the read timeout.
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize>;

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()>;

    /// Limits how long [`ByteStream::read_some`] waits.
    fn set_read_timeout(&mut self, _timeout: Option<Duration>) -> io::Result<()> {
        Ok(())
    }
}

impl<T: ByteStream + ?Sized> ByteStream for &mut T {
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (**self).read_some(buf)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        (**self).write_all(buf)
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        (**self).set_read_timeout(timeout)
    }
}

impl ByteStream for TcpStream {
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        Read::read(self, buf)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        Write::write_all(self, buf)
    }

    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        TcpStream::set_read_timeout(self, timeout)
    }
}

// ---------------------------------------------------------------------------
// In-memory stream
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct Pipe {
    data: Arc<Mutex<VecDeque<u8>>>,
    closed: Arc<Mutex<bool>>,
}

/// One end of an in-memory connection. Reads never block: an empty pipe
/// reports [`io::ErrorKind::WouldBlock`], which the connection turns into
/// [`ClientError::Timeout`].
pub struct MemoryStream {
    rx: Pipe,
    tx: Pipe,
}

impl MemoryStream {
    /// Closes this end: the peer reads 0 bytes from now on.
    pub fn close(&mut self) {
        *self.tx.closed.lock().expect("pipe lock") = true;
    }
}

/// Creates the two ends of an in-memory connection.
pub fn memory_pair() -> (MemoryStream, MemoryStream) {
    let a = Pipe::default();
    let b = Pipe::default();
    (
        MemoryStream { rx: a.clone(), tx: b.clone() },
        MemoryStream { rx: b, tx: a },
    )
}

impl ByteStream for MemoryStream {
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut rx = self.rx.data.lock().expect("pipe lock");
        if rx.is_empty() {
            if *self.rx.closed.lock().expect("pipe lock") {
                return Ok(0);
            }
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "the pipe is empty"));
        }
        let n = buf.len().min(rx.len());
        for byte in buf.iter_mut().take(n) {
            *byte = rx.pop_front().expect("checked above");
        }
        Ok(n)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.tx.data.lock().expect("pipe lock").extend(buf);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Framing
// ---------------------------------------------------------------------------

/// A frame taken from the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    Packet(Vec<u8>),
    /// The server acknowledged a message without answering it.
    QuickAck(u32),
}

/// One of the MTProto wire formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportKind {
    Abridged,
    Intermediate,
    Full,
}

impl TransportKind {
    /// The bytes that select this transport, sent once when connecting.
    pub fn header(self) -> &'static [u8] {
        match self {
            TransportKind::Abridged => &[0xef],
            TransportKind::Intermediate => &[0xee, 0xee, 0xee, 0xee],
            TransportKind::Full => &[],
        }
    }

    /// Appends one packet in this format to `out`.
    pub fn write_frame(self, data: &[u8], out: &mut Vec<u8>) -> Result<(), ClientError> {
        if data.is_empty() || data.len() > MAX_PACKET {
            return Err(ClientError::Transport("packet size out of range"));
        }
        // Every MTProto packet is padded to a multiple of four bytes; the
        // reference rejects anything else in both directions.
        if data.len() % 4 != 0 {
            return Err(ClientError::Transport(
                "packets must be a multiple of four bytes",
            ));
        }
        match self {
            TransportKind::Abridged => {
                let words = (data.len() / 4) as u32;
                if words < 0x7f {
                    out.push(words as u8);
                } else {
                    out.push(0x7f);
                    out.extend_from_slice(&words.to_le_bytes()[..3]);
                }
            }
            TransportKind::Intermediate => {
                out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            }
            TransportKind::Full => {
                out.extend_from_slice(&((data.len() + 4) as u32).to_le_bytes());
            }
        }
        out.extend_from_slice(data);
        Ok(())
    }

    /// Takes one frame from the start of `input`.
    ///
    /// Returns `Ok(None)` when more bytes are needed. On success the frame
    /// and the number of bytes it occupies are returned.
    pub fn read_frame(self, input: &[u8]) -> Result<Option<(Frame, usize)>, ClientError> {
        match self {
            TransportKind::Abridged => {
                let first = match input.first() {
                    Some(byte) => *byte,
                    None => return Ok(None),
                };
                if first & 0x80 != 0 {
                    if input.len() < 4 {
                        return Ok(None);
                    }
                    let id = u32::from_be_bytes([input[0], input[1], input[2], input[3]]);
                    return Ok(Some((Frame::QuickAck(id & 0x7fff_ffff), 4)));
                }
                let (prefix, length) = if first != 0x7f {
                    (1, first as usize * 4)
                } else {
                    if input.len() < 4 {
                        return Ok(None);
                    }
                    let words = u32::from_le_bytes([input[1], input[2], input[3], 0]);
                    (4, words as usize * 4)
                };
                if length == 0 || length > MAX_PACKET {
                    return Err(ClientError::Transport("invalid packet length"));
                }
                if input.len() < prefix + length {
                    return Ok(None);
                }
                Ok(Some((Frame::Packet(input[prefix..prefix + length].to_vec()), prefix + length)))
            }
            TransportKind::Intermediate | TransportKind::Full => {
                if input.len() < 4 {
                    return Ok(None);
                }
                let raw = u32::from_le_bytes([input[0], input[1], input[2], input[3]]);
                if raw & 0x8000_0000 != 0 {
                    return Ok(Some((Frame::QuickAck(raw & 0x7fff_ffff), 4)));
                }
                let length = if self == TransportKind::Full {
                    match (raw as usize).checked_sub(4) {
                        Some(length) => length,
                        None => return Err(ClientError::Transport("invalid packet length")),
                    }
                } else {
                    raw as usize
                };
                if length == 0 || length > MAX_PACKET {
                    return Err(ClientError::Transport("invalid packet length"));
                }
                // Connection.cpp:225: `currentPacketLength % 4 != 0` is an
                // invalid packet.
                if length % 4 != 0 {
                    return Err(ClientError::Transport(
                        "packet length is not a multiple of four",
                    ));
                }
                if input.len() < 4 + length {
                    return Ok(None);
                }
                Ok(Some((Frame::Packet(input[4..4 + length].to_vec()), 4 + length)))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Connection
// ---------------------------------------------------------------------------

/// A blocking connection that frames packets with one transport.
pub struct Connection<S: ByteStream> {
    stream: S,
    kind: TransportKind,
    /// Bytes that were received but do not form a whole frame yet.
    input: Vec<u8>,
    scratch: Vec<u8>,
}

impl<S: ByteStream> Connection<S> {
    /// Wraps a stream and sends the transport header, as a client does.
    pub fn new(mut stream: S, kind: TransportKind) -> Result<Self, ClientError> {
        let header = kind.header();
        if !header.is_empty() {
            stream.write_all(header)?;
        }
        Ok(Self::passive(stream, kind))
    }

    /// Wraps a stream without announcing the transport. A server (or a
    /// simulated one) does not send a header; the client does, and the
    /// server skips it with [`Connection::skip`].
    pub fn passive(stream: S, kind: TransportKind) -> Self {
        Connection {
            stream,
            kind,
            input: Vec::new(),
            scratch: vec![0u8; 16 * 1024],
        }
    }

    /// Discards `bytes` bytes from the input, reading them if necessary.
    pub fn skip(&mut self, mut bytes: usize) -> Result<(), ClientError> {
        while bytes > 0 {
            if self.input.is_empty() {
                let n = self.stream.read_some(&mut self.scratch)?;
                if n == 0 {
                    return Err(ClientError::Closed);
                }
                self.input.extend_from_slice(&self.scratch[..n]);
            }
            let take = bytes.min(self.input.len());
            self.input.drain(..take);
            bytes -= take;
        }
        Ok(())
    }

    pub fn kind(&self) -> TransportKind {
        self.kind
    }

    /// Frames and sends one packet.
    pub fn send(&mut self, packet: &[u8]) -> Result<(), ClientError> {
        let mut frame = Vec::with_capacity(packet.len() + 4);
        self.kind.write_frame(packet, &mut frame)?;
        self.stream.write_all(&frame)?;
        Ok(())
    }

    /// Receives the next packet. Quick acknowledgements are consumed and
    /// skipped. Returns [`ClientError::Timeout`] when nothing arrived within
    /// the read timeout and [`ClientError::Closed`] at the end of the stream.
    pub fn receive(&mut self) -> Result<Vec<u8>, ClientError> {
        loop {
            if let Some((frame, used)) = self.kind.read_frame(&self.input)? {
                self.input.drain(..used);
                if let Frame::Packet(packet) = frame {
                    return Ok(packet);
                }
                continue;
            }
            let n = self.stream.read_some(&mut self.scratch)?;
            if n == 0 {
                return Err(ClientError::Closed);
            }
            self.input.extend_from_slice(&self.scratch[..n]);
        }
    }

    pub fn set_timeout(&mut self, timeout: Option<Duration>) -> Result<(), ClientError> {
        self.stream.set_read_timeout(timeout)?;
        Ok(())
    }

    pub fn into_inner(self) -> S {
        self.stream
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + 1) as u8).collect()
    }

    #[test]
    fn headers_identify_the_transport() {
        assert_eq!(TransportKind::Abridged.header(), &[0xef]);
        assert_eq!(TransportKind::Intermediate.header(), &[0xee, 0xee, 0xee, 0xee]);
        assert!(TransportKind::Full.header().is_empty());
    }

    #[test]
    fn frames_round_trip_in_every_transport() {
        for kind in [TransportKind::Abridged, TransportKind::Intermediate, TransportKind::Full] {
            for len in [4usize, 16, 20, 508, 512, 1024] {
                let data = packet(len);
                let mut wire = Vec::new();
                kind.write_frame(&data, &mut wire).unwrap();
                let (frame, used) = kind.read_frame(&wire).unwrap().unwrap();
                assert_eq!(frame, Frame::Packet(data.clone()), "{:?} {}", kind, len);
                assert_eq!(used, wire.len());
            }
        }
    }

    #[test]
    fn abridged_uses_the_long_form_for_big_packets() {
        let data = packet(508);
        let mut wire = Vec::new();
        TransportKind::Abridged.write_frame(&data, &mut wire).unwrap();
        assert_eq!(&wire[..4], &[0x7f, 0x7f, 0x00, 0x00]);
        assert_eq!(wire.len(), 4 + 508);

        let mut short = Vec::new();
        TransportKind::Abridged.write_frame(&packet(504), &mut short).unwrap();
        assert_eq!(short[0], 126);
        assert_eq!(short.len(), 1 + 504);
    }

    #[test]
    fn full_length_includes_itself() {
        let data = packet(20);
        let mut wire = Vec::new();
        TransportKind::Full.write_frame(&data, &mut wire).unwrap();
        assert_eq!(&wire[..4], &24u32.to_le_bytes());
        let mut intermediate = Vec::new();
        TransportKind::Intermediate.write_frame(&data, &mut intermediate).unwrap();
        assert_eq!(&intermediate[..4], &20u32.to_le_bytes());
    }

    #[test]
    fn quick_acknowledgements_are_recognised() {
        // Abridged: the top bit of the first byte is set.
        let (frame, used) =
            TransportKind::Abridged.read_frame(&[0x80, 0x12, 0x34, 0x56, 0x00])
                .unwrap()
                .unwrap();
        assert_eq!(frame, Frame::QuickAck(0x0012_3456));
        assert_eq!(used, 4);
        // Intermediate: the top bit of the little endian length is set.
        let (frame, used) =
            TransportKind::Intermediate.read_frame(&[0x78, 0x56, 0x34, 0x92])
                .unwrap()
                .unwrap();
        assert_eq!(frame, Frame::QuickAck(0x1234_5678));
        assert_eq!(used, 4);
    }

    #[test]
    fn partial_frames_need_more_bytes() {
        for kind in [TransportKind::Abridged, TransportKind::Intermediate, TransportKind::Full] {
            let mut wire = Vec::new();
            kind.write_frame(&packet(64), &mut wire).unwrap();
            for cut in 0..wire.len() {
                assert_eq!(kind.read_frame(&wire[..cut]).unwrap(), None, "{:?} cut {}", kind, cut);
            }
        }
        assert_eq!(TransportKind::Abridged.read_frame(&[]).unwrap(), None);
        assert_eq!(TransportKind::Intermediate.read_frame(&[1, 2]).unwrap(), None);
    }

    #[test]
    fn invalid_lengths_are_rejected() {
        assert!(TransportKind::Abridged.read_frame(&[0x00]).is_err());
        assert!(TransportKind::Abridged.write_frame(&[1, 2, 3], &mut Vec::new()).is_err());
        assert!(TransportKind::Intermediate.write_frame(&[1, 2, 3], &mut Vec::new()).is_err());
        assert!(TransportKind::Full.write_frame(&[1, 2, 3], &mut Vec::new()).is_err());
        assert!(TransportKind::Abridged.write_frame(&[], &mut Vec::new()).is_err());
        // The full length counts its own four bytes as well: nine bytes
        // leave five, which is not a multiple of four.
        assert!(TransportKind::Full.read_frame(&[9, 0, 0, 0, 1, 2, 3, 4, 5]).is_err());
        assert!(TransportKind::Full.read_frame(&[8, 0, 0, 0, 1, 2, 3, 4]).is_ok());
        assert!(TransportKind::Intermediate.read_frame(&[0, 0, 0, 0]).is_err());
        assert!(TransportKind::Intermediate.read_frame(&[3, 0, 0, 0, 1, 2, 3]).is_err());
        assert!(TransportKind::Full.read_frame(&[4, 0, 0, 0]).is_err());
        assert!(TransportKind::Full.read_frame(&[3, 0, 0, 0]).is_err());
        // 0x7f with a zero length.
        assert!(TransportKind::Abridged.read_frame(&[0x7f, 0, 0, 0]).is_err());
    }

    #[test]
    fn several_frames_in_one_read() {
        let (mut a, mut b) = memory_pair();
        let mut conn = Connection::new(&mut a, TransportKind::Intermediate).unwrap();
        conn.send(&packet(8)).unwrap();
        conn.send(&packet(12)).unwrap();
        assert_eq!(conn.receive(), Err(ClientError::Timeout));
        // The header plus both frames arrive at once.
        let mut raw = [0u8; 64];
        let n = b.read_some(&mut raw).unwrap();
        assert_eq!(&raw[..4], &[0xee, 0xee, 0xee, 0xee]);
        let mut conn = Connection::new(b, TransportKind::Intermediate).unwrap();
        // Feed what was already read (the header is consumed by `new`).
        conn.input.extend_from_slice(&raw[4..n]);
        assert_eq!(conn.receive().unwrap(), packet(8));
        assert_eq!(conn.receive().unwrap(), packet(12));
        assert_eq!(conn.receive(), Err(ClientError::Timeout));
    }

    #[test]
    fn a_passive_connection_skips_the_peer_header() {
        let (mut a, mut b) = memory_pair();
        let mut client = Connection::new(&mut a, TransportKind::Abridged).unwrap();
        client.send(&packet(8)).unwrap();
        client.send(&packet(12)).unwrap();

        let mut server = Connection::passive(b, TransportKind::Abridged);
        server.skip(TransportKind::Abridged.header().len()).unwrap();
        assert_eq!(server.receive().unwrap(), packet(8));
        assert_eq!(server.receive().unwrap(), packet(12));
        assert_eq!(server.receive(), Err(ClientError::Timeout));
        // Nothing to skip any more.
        server.skip(0).unwrap();
    }

    #[test]
    fn skipping_on_a_closed_stream_fails() {
        let (mut a, mut b) = memory_pair();
        let mut conn = Connection::passive(&mut a, TransportKind::Abridged);
        b.close();
        assert_eq!(conn.skip(1).unwrap_err(), ClientError::Closed);
    }

    #[test]
    fn a_closed_stream_reports_the_end() {
        let (mut a, mut b) = memory_pair();
        let mut conn = Connection::new(&mut a, TransportKind::Abridged).unwrap();
        b.close();
        assert_eq!(conn.receive(), Err(ClientError::Closed));
    }
}
