//! An in-memory pipe between two threads.
//!
//! Unlike a plain channel, a writer that goes away without [`PipeWriter::close`]
//! makes the reader fail instead of reporting a clean end. A stream that was
//! cut off by an error must never be mistaken for a complete one.

use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

/// Kind of the error a reader gets when the writer was dropped unfinished.
pub(crate) const ABORTED: io::ErrorKind = io::ErrorKind::ConnectionAborted;

/// Chunks buffered between the two ends.
const DEPTH: usize = 16;

pub(crate) fn pipe() -> (PipeWriter, PipeReader) {
    let (tx, rx) = sync_channel(DEPTH);
    (PipeWriter { tx, closed: false }, PipeReader { rx, chunk: Vec::new(), at: 0 })
}

pub(crate) struct PipeWriter {
    tx: SyncSender<io::Result<Vec<u8>>>,
    closed: bool,
}

impl PipeWriter {
    /// Mark the stream as complete.
    pub(crate) fn close(mut self) {
        self.closed = true;
    }
}

impl Write for PipeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tx.send(Ok(buf.to_vec())).map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for PipeWriter {
    fn drop(&mut self) {
        if !self.closed {
            // If the reader is gone too there is nobody left to tell.
            let _ = self.tx.send(Err(io::Error::new(ABORTED, "the data source stopped early")));
        }
    }
}

pub(crate) struct PipeReader {
    rx: Receiver<io::Result<Vec<u8>>>,
    chunk: Vec<u8>,
    at: usize,
}

impl Read for PipeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.at == self.chunk.len() {
            match self.rx.recv() {
                Ok(Ok(chunk)) => {
                    self.chunk = chunk;
                    self.at = 0;
                }
                Ok(Err(error)) => return Err(error),
                Err(_) => return Ok(0),
            }
        }
        let rest = &self.chunk[self.at..];
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        self.at += n;
        Ok(n)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn closed_pipe_delivers_everything_then_ends() {
        let (mut writer, mut reader) = pipe();
        let sender = thread::spawn(move || {
            for i in 0..100u8 {
                writer.write_all(&[i; 1000]).unwrap();
            }
            writer.close();
        });
        let mut all = Vec::new();
        reader.read_to_end(&mut all).unwrap();
        sender.join().unwrap();
        assert_eq!(all.len(), 100_000);
        assert_eq!(all[99_999], 99);
    }

    #[test]
    fn a_writer_dropped_without_close_is_an_error_not_an_end() {
        let (mut writer, mut reader) = pipe();
        writer.write_all(b"partial").unwrap();
        drop(writer);
        let mut all = Vec::new();
        assert!(reader.read_to_end(&mut all).is_err());
    }

    #[test]
    fn writing_after_the_reader_left_is_a_broken_pipe() {
        let (mut writer, reader) = pipe();
        drop(reader);
        assert_eq!(writer.write(b"x").unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    }
}
