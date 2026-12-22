//! Reads small pieces of a media file and counts how much was read.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

const BLOCK: usize = 64 * 1024;
/// No header needs more than this. It also bounds the work a damaged file can cause.
const MAX_READ: u64 = 16 * 1024 * 1024;

trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// A file seen through one small cached block, so that hopping between nearby
/// headers costs one read and skipping over picture data costs none.
pub struct Source<'a> {
    inner: Box<dyn ReadSeek + 'a>,
    len: u64,
    block: Vec<u8>,
    block_start: u64,
    bytes_read: u64,
}

impl<'a> Source<'a> {
    pub fn from_file(file: File) -> io::Result<Source<'static>> {
        let len = file.metadata()?.len();
        Ok(Source::new(file, len))
    }

    pub fn from_bytes(bytes: &'a [u8]) -> Source<'a> {
        Source::new(io::Cursor::new(bytes), bytes.len() as u64)
    }

    fn new<'b>(inner: impl Read + Seek + 'b, len: u64) -> Source<'b> {
        Source {
            inner: Box::new(inner),
            len,
            block: Vec::new(),
            block_start: 0,
            bytes_read: 0,
        }
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Bytes fetched from the file so far.
    pub fn bytes_read(&self) -> u64 {
        self.bytes_read
    }

    /// Up to `want` bytes at `offset`. Shorter at the end of the file, and empty past it.
    pub fn read_up_to(&mut self, offset: u64, want: usize) -> io::Result<&[u8]> {
        let want = want.min(BLOCK);
        let cached_end = self.block_start + self.block.len() as u64;
        let wanted_end = offset.saturating_add(want as u64).min(self.len);
        if offset >= self.len {
            return Ok(&[]);
        }
        if offset < self.block_start || wanted_end > cached_end {
            self.fill(offset)?;
        }
        let from = (offset - self.block_start) as usize;
        let to = (from + want).min(self.block.len());
        Ok(self.block.get(from..to).unwrap_or(&[]))
    }

    /// Exactly `N` bytes at `offset`, or `None` when the file ends first.
    pub fn array<const N: usize>(&mut self, offset: u64) -> io::Result<Option<[u8; N]>> {
        Ok(self.read_up_to(offset, N)?.try_into().ok())
    }

    fn fill(&mut self, offset: u64) -> io::Result<()> {
        if self.bytes_read >= MAX_READ {
            // Reads as the end of the file, so a parser gives up instead of failing.
            self.block.clear();
            self.block_start = offset;
            return Ok(());
        }
        self.inner.seek(SeekFrom::Start(offset))?;
        self.block.resize(BLOCK, 0);
        let mut filled = 0;
        while filled < BLOCK {
            match self.inner.read(&mut self.block[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => {
                    self.block.clear();
                    return Err(e);
                }
            }
        }
        self.block.truncate(filled);
        self.block_start = offset;
        self.bytes_read += filled as u64;
        Ok(())
    }
}
