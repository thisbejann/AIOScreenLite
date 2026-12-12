//! A scripted stand-in for the LCD, for tests of anything that drives it.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io;
use std::time::Duration;

use crate::Transport;

/// One thing the driver did to the transport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Write(Vec<u8>),
    Pause(Duration),
}

/// Records every write and pause, and answers reads from a script of
/// chunks. An empty script reads as a timeout.
#[derive(Default)]
pub struct FakeTransport {
    pub events: Vec<Event>,
    replies: VecDeque<Vec<u8>>,
}

impl FakeTransport {
    /// A fake whose reads return `chunks` in order, one chunk per read.
    pub fn replying(chunks: impl IntoIterator<Item = Vec<u8>>) -> Self {
        Self {
            events: Vec::new(),
            replies: chunks.into_iter().collect(),
        }
    }

    /// The events as text, one per line: `write <hex bytes>` or
    /// `pause <ms>ms`. Writes over 64 bytes show head and tail around the
    /// length, so frame transcripts stay readable.
    pub fn transcript(&self) -> String {
        let mut out = String::new();
        for event in &self.events {
            match event {
                Event::Pause(d) => writeln!(out, "pause {}ms", d.as_millis()).unwrap(),
                Event::Write(bytes) if bytes.len() > 64 => writeln!(
                    out,
                    "write {} .. ({} bytes) .. {}",
                    hex(&bytes[..16]),
                    bytes.len(),
                    hex(&bytes[bytes.len() - 16..])
                )
                .unwrap(),
                Event::Write(bytes) => writeln!(out, "write {}", hex(bytes)).unwrap(),
            }
        }
        out
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

impl Transport for FakeTransport {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.events.push(Event::Write(bytes.to_vec()));
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(mut chunk) = self.replies.pop_front() else {
            return Err(io::ErrorKind::TimedOut.into());
        };
        let n = chunk.len().min(buf.len());
        buf[..n].copy_from_slice(&chunk[..n]);
        if n < chunk.len() {
            self.replies.push_front(chunk.split_off(n));
        }
        Ok(n)
    }

    fn pause(&mut self, duration: Duration) {
        self.events.push(Event::Pause(duration));
    }
}
