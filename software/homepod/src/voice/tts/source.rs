//! A Symphonia media source fed by a channel, so audio can be decoded while it downloads.

use std::io;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{mpsc as std_mpsc, Mutex};

use symphonia::core::io::MediaSource;

/// Non-seekable blocking byte-stream adapter for Symphonia's `MediaSourceStream`.
pub(super) struct ChannelMediaSource {
    rx: Mutex<std_mpsc::Receiver<Vec<u8>>>,
    cur: Vec<u8>,
    pos: usize,
    eof: bool,
}

impl ChannelMediaSource {
    pub(super) fn new(rx: std_mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            rx: Mutex::new(rx),
            cur: Vec::new(),
            pos: 0,
            eof: false,
        }
    }
}

impl Read for ChannelMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.pos >= self.cur.len() {
            if self.eof {
                return Ok(0);
            }
            let recv_res = self.rx.lock().unwrap().recv();
            match recv_res {
                Ok(chunk) if chunk.is_empty() => continue,
                Ok(chunk) => {
                    self.cur = chunk;
                    self.pos = 0;
                }
                Err(_) => {
                    self.eof = true;
                    return Ok(0);
                }
            }
        }
        let avail = &self.cur[self.pos..];
        let n = avail.len().min(buf.len());
        buf[..n].copy_from_slice(&avail[..n]);
        self.pos += n;
        Ok(n)
    }
}

impl Seek for ChannelMediaSource {
    fn seek(&mut self, _pos: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "streaming source is not seekable",
        ))
    }
}

impl MediaSource for ChannelMediaSource {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}
