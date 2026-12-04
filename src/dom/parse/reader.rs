//! The reader behind the tokenizer: html5gum's string reader, with a deadline check every
//! `READ_CHECK_BYTES` bytes handed out, so a run that yields no token still reaches `Call::check`.

use std::convert::Infallible;

use html5gum::{Readable, Reader};

use crate::cancel::Call;
use crate::error::ExtractError;

/// Bytes the reader hands out between two `Call::check` calls. The slowest token-less page of the
/// phase 18 baseline is the run of `<` on the byte path, 67,108,800 bytes in 1,681 ms for the whole
/// call (release, linux/x86_64): at most 25 ms per MiB, so 256 KiB take at most about 6.4 ms, and the
/// fast path takes about 0.8 ms. Large against one atomic load and one `Instant::now()`, small
/// against a deadline.
pub(crate) const READ_CHECK_BYTES: usize = 256 * 1024;

/// html5gum's `StringReader` over the remaining input, plus the byte count that schedules the checks.
pub(super) struct CheckedReader<'a, 'c> {
    input: &'a [u8],
    call: &'c Call<'c>,
    /// Bytes handed out since the last check; below `READ_CHECK_BYTES` between calls.
    since_check: usize,
}

impl<'a, 'c> CheckedReader<'a, 'c> {
    pub(super) fn new(html: &'a str, call: &'c Call<'c>) -> Self {
        Self {
            input: html.as_bytes(),
            call,
            since_check: 0,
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
        // `since_check` is below the budget here, so the window holds at least one byte.
        let room = READ_CHECK_BYTES.saturating_sub(self.since_check);
        let window = self.input.get(..room).unwrap_or(self.input);
        let mut scratch = [0; 4];
        let len = match window.to_reader().read_until(needle, &mut scratch) {
            Ok(Some(chunk)) => chunk.len(),
            Ok(None) => 0,
            Err(never) => {
                let never: Infallible = never;
                match never {}
            }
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
