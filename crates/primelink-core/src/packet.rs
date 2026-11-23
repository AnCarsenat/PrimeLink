//! Framing: split a message into HID reports and reassemble replies.
//!
//! Each report is `[seq, payload(63 bytes)]`. `seq` starts at 0 for every message and
//! counts 0..=0xFE then wraps to 0 (0xFF is reserved). Reports starting with 0xFF coming
//! from the calculator are out-of-band (status/ack) and are skipped during reassembly.
//!
//! Most messages start with a 6-byte header: `cmd, 0x01, size(u32 BE)` where `size` counts
//! the bytes after the header.

use crate::error::{Error, Result};
use crate::transport::{timeout_err, Transport, REPORT_SIZE};
use std::time::Duration;

pub const PAYLOAD_PER_REPORT: usize = REPORT_SIZE - 1;
pub const HEADER_LEN: usize = 6;

fn next_seq(seq: u8) -> u8 {
    if seq >= 0xFE { 0 } else { seq + 1 }
}

/// Build a message with the standard 6-byte header.
pub fn with_header(cmd: u8, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(HEADER_LEN + body.len());
    v.push(cmd);
    v.push(0x01);
    v.extend_from_slice(&(body.len() as u32).to_be_bytes());
    v.extend_from_slice(body);
    v
}

pub fn send_message(t: &mut dyn Transport, msg: &[u8]) -> Result<()> {
    let mut seq = 0u8;
    let mut report = Vec::with_capacity(REPORT_SIZE);
    let mut chunks = msg.chunks(PAYLOAD_PER_REPORT).peekable();
    if chunks.peek().is_none() {
        return t.write_report(&[0]);
    }
    for chunk in chunks {
        report.clear();
        report.push(seq);
        report.extend_from_slice(chunk);
        t.write_report(&report)?;
        seq = next_seq(seq);
    }
    Ok(())
}

/// How to know when a reply is complete.
#[derive(Debug, Clone, Copy)]
pub enum Expect {
    /// Reply carries the standard header; read `size + 6` bytes.
    Header,
    /// Reply is exactly this many bytes.
    Fixed(usize),
}

pub fn recv_message(t: &mut dyn Transport, expect: Expect, timeout: Duration) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut count: u32 = 0;
    let mut expected: Option<usize> = match expect {
        Expect::Fixed(n) => Some(n),
        Expect::Header => None,
    };
    loop {
        let report = timeout_err(t.read_report(timeout)?)?;
        if report.is_empty() {
            continue;
        }
        if report[0] == 0xFF {
            log::debug!("skipping out-of-band report {:02x?}", &report[..report.len().min(8)]);
            continue;
        }
        let want_seq = ((count + count / 0xFF) & 0xFF) as u8;
        if report[0] != want_seq {
            return Err(Error::Protocol(format!(
                "report out of sequence: got {:02x}, expected {:02x}",
                report[0], want_seq
            )));
        }
        count += 1;
        out.extend_from_slice(&report[1..]);

        if expected.is_none() && out.len() >= HEADER_LEN {
            if out[1] == 0x01 {
                let size = u32::from_be_bytes([out[2], out[3], out[4], out[5]]) as usize;
                expected = Some(size + HEADER_LEN);
            } else {
                log::warn!("reply has no standard header ({:02x?}), reading until short report", &out[..HEADER_LEN]);
                expected = Some(usize::MAX);
            }
        }

        let short = report.len() < REPORT_SIZE;
        if short || expected.is_some_and(|e| out.len() >= e) {
            if let Some(e) = expected.filter(|&e| e != usize::MAX) {
                if out.len() < e {
                    return Err(Error::Protocol(format!("reply truncated: {} of {} bytes", out.len(), e)));
                }
                out.truncate(e);
            }
            return Ok(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockTransport;

    #[test]
    fn split_long_message() {
        let mut t = MockTransport::default();
        let msg: Vec<u8> = (0..200u32).map(|i| i as u8).collect();
        send_message(&mut t, &msg).unwrap();
        assert_eq!(t.written.len(), 4); // 63 + 63 + 63 + 11
        assert_eq!(t.written[0][0], 0);
        assert_eq!(t.written[3][0], 3);
        assert_eq!(&t.written[1][1..4], &[63, 64, 65]);
        assert_eq!(t.written[3].len(), 12);
    }

    #[test]
    fn seq_skips_ff() {
        assert_eq!(next_seq(0xFD), 0xFE);
        assert_eq!(next_seq(0xFE), 0);
    }

    #[test]
    fn reassemble_header_reply() {
        let mut t = MockTransport::default();
        let body: Vec<u8> = (0..100u8).collect();
        let msg = with_header(0xFA, &body);
        // Simulate the calc: chunk into reports, inject a 0xFF status report.
        t.to_read.push_back(vec![0xFF, 0x00]);
        for (i, c) in msg.chunks(63).enumerate() {
            let mut r = vec![i as u8];
            r.extend_from_slice(c);
            r.resize(64, 0xEE); // padding must be stripped
            t.to_read.push_back(r);
        }
        let got = recv_message(&mut t, Expect::Header, Duration::from_secs(1)).unwrap();
        assert_eq!(got, msg);
    }

    #[test]
    fn out_of_sequence_is_error() {
        let mut t = MockTransport::default();
        t.to_read.push_back(vec![5, 0xFF]);
        assert!(recv_message(&mut t, Expect::Fixed(1), Duration::from_secs(1)).is_err());
    }
}
