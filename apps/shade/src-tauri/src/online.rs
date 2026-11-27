//! RustDesk online status, queried directly from the ID (rendezvous) server.
//!
//! This is the same request the stock client sends (vendor/rustdesk `src/client.rs`, `peer_online`):
//! - TCP connection to `<id server>:<port - 1>`, which is 21115 by default.
//! - Send one frame: `RendezvousMessage { online_request(23): OnlineRequest { id(1), peers(2)... } }`.
//! - Read `RendezvousMessage { online_response(24): OnlineResponse { states(1): bytes } }`.
//!   `states` is a bitmask, one bit per requested peer, MSB first.
//! - Frames use RustDesk's BytesCodec: a 1–4 byte little-endian header. The low 2 bits hold
//!   (header length - 1), and the remaining bits hold the payload length.
//!
//! Verified by hand against rs-ny.rustdesk.com on 2026-11-27. An empty
//! caller `id` is accepted.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub const PUBLIC_ID_SERVER: &str = "rs-ny.rustdesk.com";
const RENDEZVOUS_PORT: u16 = 21116;
const FIELD_ONLINE_REQUEST: u32 = 23;
const FIELD_ONLINE_RESPONSE: u32 = 24;
const FIELD_KEY_EXCHANGE: u32 = 25;

/// `host` or `host:port` (the rendezvous port) -> the online-query address (`port - 1`).
pub fn online_addr(id_server: &str) -> String {
    let s = id_server.trim();
    let s = if s.is_empty() { PUBLIC_ID_SERVER } else { s };
    match s.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') || host.starts_with('[') => {
            let port: u16 = port.parse().unwrap_or(RENDEZVOUS_PORT);
            format!("{host}:{}", port.saturating_sub(1))
        }
        _ => format!("{s}:{}", RENDEZVOUS_PORT - 1),
    }
}

fn put_varint(out: &mut Vec<u8>, mut n: u64) {
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn put_len_delim(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    put_varint(out, ((field as u64) << 3) | 2);
    put_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

/// Encode one framed `RendezvousMessage{online_request}`.
pub fn encode_request(my_id: &str, peers: &[String]) -> Vec<u8> {
    let mut req = Vec::new();
    put_len_delim(&mut req, 1, my_id.as_bytes());
    for p in peers {
        put_len_delim(&mut req, 2, p.as_bytes());
    }
    let mut msg = Vec::new();
    put_len_delim(&mut msg, FIELD_ONLINE_REQUEST, &req);
    frame(&msg)
}

fn frame(payload: &[u8]) -> Vec<u8> {
    let n = payload.len();
    let mut out = Vec::with_capacity(n + 4);
    if n <= 0x3f {
        out.push((n << 2) as u8);
    } else if n <= 0x3fff {
        out.extend_from_slice(&(((n << 2) as u16) | 1).to_le_bytes());
    } else if n <= 0x3f_ffff {
        let h = ((n << 2) as u32) | 2;
        out.extend_from_slice(&h.to_le_bytes()[..3]);
    } else {
        out.extend_from_slice(&(((n << 2) as u32) | 3).to_le_bytes());
    }
    out.extend_from_slice(payload);
    out
}

/// Split one frame off the front of `buf`. Returns (payload, bytes consumed).
fn unframe(buf: &[u8]) -> Option<(&[u8], usize)> {
    let first = *buf.first()?;
    let head = ((first & 3) + 1) as usize;
    if buf.len() < head {
        return None;
    }
    let mut n = 0usize;
    for (i, b) in buf[..head].iter().enumerate() {
        n |= (*b as usize) << (8 * i);
    }
    n >>= 2;
    let end = head.checked_add(n)?;
    (buf.len() >= end).then(|| (&buf[head..end], end))
}

fn get_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let b = *buf.get(*pos)?;
        *pos += 1;
        v |= ((b & 0x7f) as u64) << shift;
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Iterate (field, wire_type, value bytes for length-delimited) over a protobuf message.
fn fields(buf: &[u8]) -> Vec<(u32, &[u8])> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < buf.len() {
        let Some(tag) = get_varint(buf, &mut pos) else { break };
        let (field, wire) = ((tag >> 3) as u32, tag & 7);
        match wire {
            0 => {
                if get_varint(buf, &mut pos).is_none() {
                    break;
                }
            }
            1 => pos += 8,
            5 => pos += 4,
            2 => {
                let Some(len) = get_varint(buf, &mut pos) else { break };
                let end = pos + len as usize;
                if end > buf.len() {
                    break;
                }
                out.push((field, &buf[pos..end]));
                pos = end;
            }
            _ => break,
        }
    }
    out
}

#[derive(Debug, PartialEq)]
enum Reply {
    States(Vec<u8>),
    KeyExchange,
    Other,
}

fn decode_reply(msg: &[u8]) -> Reply {
    for (field, value) in fields(msg) {
        match field {
            FIELD_ONLINE_RESPONSE => {
                let states = fields(value)
                    .into_iter()
                    .find(|(f, _)| *f == 1)
                    .map(|(_, v)| v.to_vec())
                    .unwrap_or_default();
                return Reply::States(states);
            }
            FIELD_KEY_EXCHANGE => return Reply::KeyExchange,
            _ => {}
        }
    }
    Reply::Other
}

/// Some(true/false) per peer, in order. Err if the server can't be reached.
pub fn query(id_server: &str, peers: &[String], timeout: Duration) -> Result<Vec<bool>, String> {
    if peers.is_empty() {
        return Ok(vec![]);
    }
    let addr = online_addr(id_server);
    let sock = addr
        .to_socket_addrs()
        .map_err(|e| format!("{addr}: {e}"))?
        .next()
        .ok_or_else(|| format!("{addr}: no address"))?;
    let mut stream = TcpStream::connect_timeout(&sock, timeout).map_err(|e| format!("{addr}: {e}"))?;
    stream.set_read_timeout(Some(timeout)).ok();
    stream.set_write_timeout(Some(timeout)).ok();
    stream
        .write_all(&encode_request("", peers))
        .map_err(|e| format!("{addr}: {e}"))?;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        // Consume every complete frame in the buffer, skipping KeyExchange like the stock client.
        while let Some((payload, used)) = unframe(&buf) {
            let reply = decode_reply(payload);
            buf.drain(..used);
            if let Reply::States(states) = reply {
                return Ok((0..peers.len())
                    .map(|i| states.get(i / 8).is_some_and(|b| b & (0x80 >> (i % 8)) != 0))
                    .collect());
            }
        }
        let n = stream.read(&mut chunk).map_err(|e| format!("{addr}: {e}"))?;
        if n == 0 {
            return Err(format!("{addr}: closed without a reply"));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addr_defaults_and_ports() {
        assert_eq!(online_addr(""), "rs-ny.rustdesk.com:21115");
        assert_eq!(online_addr("example.org"), "example.org:21115");
        assert_eq!(online_addr("example.org:31116"), "example.org:31115");
        assert_eq!(online_addr("10.0.0.2:21116"), "10.0.0.2:21115");
    }

    #[test]
    fn request_has_varint_tag_for_field_23() {
        let f = encode_request("", &["123456789".into()]);
        // header, then tag 23<<3|2 = 186 = varint [0xba, 0x01]
        assert_eq!(&f[1..3], &[0xba, 0x01]);
        let (payload, used) = unframe(&f).unwrap();
        assert_eq!(used, f.len());
        assert_eq!(payload.len(), f.len() - 1);
    }

    #[test]
    fn decodes_real_server_reply() {
        // Captured from rs-ny.rustdesk.com: first peer online.
        let reply = [0x18, 0xc2, 0x01, 0x03, 0x0a, 0x01, 0x80];
        let (payload, _) = unframe(&reply).unwrap();
        assert_eq!(decode_reply(payload), Reply::States(vec![0x80]));
    }

    #[test]
    fn long_frames_roundtrip() {
        let peers: Vec<String> = (0..40).map(|i| format!("{:09}", i)).collect();
        let f = encode_request("me", &peers);
        let (payload, used) = unframe(&f).unwrap();
        assert_eq!(used, f.len());
        assert!(payload.len() > 0x3f);
    }
}
