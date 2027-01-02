//! The reader behind the tokenizer: html5gum's string reader, with a deadline check every
//! `READ_CHECK_BYTES` bytes handed out, so a run that yields no token still reaches `Call::check`.

use html5gum::{Readable, Reader};

use crate::cancel::Call;
use crate::error::ExtractError;

/// Bytes the reader hands out between two `Call::check` calls. The slowest token-less page of the
/// phase 18 final measure is the run of `<` on the byte path, 67,108,800 bytes in 1,701 ms for the whole
/// call (release, linux/x86_64): about 26.6 ms per MiB, so 256 KiB take about 6.6 ms, and the
/// fast path takes about 0.8 ms. Large against one atomic load and one `Instant::now()`, small
/// against a deadline.
pub(crate) const READ_CHECK_BYTES: usize = 256 * 1024;

/// The needles html5gum 0.9 passes to `read_until` in its data and RCDATA states, and in no other. Both
/// emit a chunk that is not one of the first three bytes alone as text, unchanged.
const TEXT_NEEDLES: &[u8] = b"&<\0\r";

/// The references `CheckedReader` decodes by itself. With the `;`, each stands for its byte whatever
/// follows and raises no parse error.
const REFERENCES: [(&[u8], u8); 4] = [
    (b"&lt;", b'<'),
    (b"&gt;", b'>'),
    (b"&amp;", b'&'),
    (b"&quot;", b'"'),
];

/// Decoded bytes of one chunk of `REFERENCES`.
const DECODED_BYTES: usize = 256;

#[cfg(test)]
thread_local! {
    /// Decoded chunks handed out on this thread.
    pub(super) static DECODED_CHUNKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// html5gum's `StringReader` over the remaining input, plus the byte count that schedules the checks.
pub(super) struct CheckedReader<'a, 'c> {
    input: &'a [u8],
    call: &'c Call<'c>,
    /// Bytes handed out since the last check. A decoded run can take it past `READ_CHECK_BYTES`, by at
    /// most 1,536 bytes (`DECODED_BYTES` times `&quot;`); the next read then checks.
    since_check: usize,
    /// The chunk of the last decoded run of references.
    decoded: [u8; DECODED_BYTES],
}

impl<'a, 'c> CheckedReader<'a, 'c> {
    pub(super) fn new(html: &'a str, call: &'c Call<'c>) -> Self {
        Self {
            input: html.as_bytes(),
            call,
            since_check: 0,
            decoded: [0; DECODED_BYTES],
        }
    }

    /// Checks the call once the budget has passed, then starts a new budget.
    #[inline(always)]
    fn check_if_due(&mut self) -> Result<(), ExtractError> {
        if self.since_check < READ_CHECK_BYTES {
            return Ok(());
        }
        self.since_check = 0;
        self.call.check()
    }

    fn count(&mut self, bytes: usize) {
        self.since_check = self.since_check.saturating_add(bytes);
    }

    /// Consumes a run of two or more `REFERENCES` and returns its decoded length; `None`, with
    /// nothing consumed, on a shorter run.
    // Out of line: inlined, it moves the inlining of html5gum's validator and costs ordinary pages.
    #[inline(never)]
    fn take_reference_run(&mut self) -> Option<usize> {
        let mut rest = self.input;
        let mut len = 0usize;
        for slot in &mut self.decoded {
            let Some((byte, tail)) = REFERENCES
                .iter()
                .find_map(|&(name, byte)| Some((byte, rest.strip_prefix(name)?)))
            else {
                break;
            };
            *slot = byte;
            rest = tail;
            len = len.saturating_add(1);
        }
        if len < 2 {
            return None;
        }
        self.count(self.input.len().saturating_sub(rest.len()));
        self.input = rest;
        #[cfg(test)]
        DECODED_CHUNKS.set(DECODED_CHUNKS.get().saturating_add(1));
        Some(len)
    }
}

impl Reader for CheckedReader<'_, '_> {
    type Error = ExtractError;

    #[inline(always)]
    fn read_byte(&mut self) -> Result<Option<u8>, ExtractError> {
        self.check_if_due()?;
        let Some((&byte, rest)) = self.input.split_first() else {
            return Ok(None);
        };
        self.input = rest;
        self.count(1);
        Ok(Some(byte))
    }

    #[inline(always)]
    fn try_read_string(&mut self, s: &[u8], case_sensitive: bool) -> Result<bool, ExtractError> {
        self.check_if_due()?;
        let Some((head, rest)) = self.input.split_at_checked(s.len()) else {
            return Ok(false);
        };
        if head != s && (case_sensitive || !s.eq_ignore_ascii_case(head)) {
            return Ok(false);
        }
        self.input = rest;
        self.count(s.len());
        Ok(true)
    }

    /// html5gum's split, on a window of at most the rest of the budget: the chunk is the first byte
    /// alone when it is a needle byte, else the bytes before the first needle byte, cut at the window.
    ///
    /// A run of two or more `REFERENCES` in text is one decoded chunk instead. The tokenizer stays in
    /// its state for such a chunk, where its own path takes a state change and several reads for each
    /// reference. A lone reference takes that path: its decoded byte alone would read as a needle.
    #[inline(always)]
    fn read_until<'b>(
        &'b mut self,
        needle: &[u8],
        _: &'b mut [u8; 4],
    ) -> Result<Option<&'b [u8]>, ExtractError> {
        self.check_if_due()?;
        if self.input.is_empty() {
            return Ok(None);
        }
        // Not cut at the budget: a chunk takes at most `DECODED_BYTES` references, and one cut short
        // would leave the rest of the run to the tokenizer's own path, which never comes back here.
        if self.input.first() == Some(&b'&')
            && needle == TEXT_NEEDLES
            && let Some(len) = self.take_reference_run()
        {
            return Ok(self.decoded.get(..len));
        }
        // `since_check` is below the budget here, so the window holds at least one byte.
        let room = READ_CHECK_BYTES.saturating_sub(self.since_check);
        let window = self.input.get(..room).unwrap_or(self.input);
        let mut scratch = [0; 4];
        let len = match window.to_reader().read_until(needle, &mut scratch) {
            Ok(Some(chunk)) => chunk.len(),
            Ok(None) => 0,
        };
        // The chunk is a prefix of the window, so `len` is at most `self.input.len()`; the fallback hands
        // out the whole non-empty input rather than panic.
        let (chunk, rest) = self
            .input
            .split_at_checked(len)
            .unwrap_or((self.input, &[]));
        self.input = rest;
        self.count(chunk.len());
        Ok(Some(chunk))
    }
}
