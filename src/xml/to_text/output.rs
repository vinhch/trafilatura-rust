//! The output buffer of the text and Markdown walk, with the stack of open quotes that marks their
//! lines.

use crate::cancel::Call;
use crate::error::{ExtractError, Rejection};
use crate::html_processing::tick;
use crate::pystr::is_line_break;

/// The preceding characters that already separate content, so no extra space or newline is needed;
/// `None` stands for nothing emitted yet.
// upstream: xml.py::SEPARATORS
const SEPARATORS: [Option<char>; 4] = [Some(' '), Some('\n'), Some('|'), None];

/// One open quote of the output.
#[derive(Default)]
struct Quote {
    /// The U+2424 characters of the current line of the quote body, while it holds nothing else.
    blanks: usize,
    /// A paragraph break that becomes a bare `>` if a marked line follows.
    bare_pending: bool,
    /// Where the first marked line starts in the text and the count of marked line breaks there;
    /// `None` while the quote has no marked line.
    start: Option<(usize, usize)>,
    /// The bytes held below the body of the quote, for the limit of D-34.
    held_below: usize,
}

/// The output of `xml_to_text`, as one string. Upstream keeps a list of pieces and `_last_char`
/// reads the last character of the last piece, where an empty piece reads as `""`.
///
/// Upstream `_process_quote` renders each quote body on its own and marks its lines with `> `; here
/// `quotes` is the stack of the open quotes and each marked line is written once, with all its
/// prefixes. An empty line inside a quote is a bare `>` and trailing ones are dropped.
pub(super) struct Output<'c, 'a> {
    pub(super) text: String,
    /// The last character of the last piece, `None` for no piece or an empty one.
    last: Option<char>,
    /// Bytes the text may hold (D-34); `None` for no limit.
    max_bytes: Option<usize>,
    /// Why the walk has to stop: a piece passed `max_bytes` and was dropped, or the call ended
    /// inside a long quoted piece.
    failed: Option<ExtractError>,
    call: &'c Call<'a>,
    quotes: Vec<Quote>,
    /// How many of the `quotes`, from the outermost, have the current line of `text` open.
    open: usize,
    /// How many of the `quotes`, from the outermost, have a marked line.
    marked: usize,
    /// The bytes upstream would hold inside the quotes: every open body and what is below it.
    held: usize,
    /// Line breaks written between marked lines.
    breaks: usize,
    /// Lines of quote bodies ended so far, for `tick`.
    quoted_lines: usize,
}

impl<'c, 'a> Output<'c, 'a> {
    pub(super) fn new(max_bytes: Option<usize>, call: &'c Call<'a>) -> Self {
        Self {
            text: String::new(),
            last: None,
            max_bytes,
            failed: None,
            call,
            quotes: Vec::new(),
            open: 0,
            marked: 0,
            held: 0,
            breaks: 0,
            quoted_lines: 1,
        }
    }

    /// Fails once a piece was dropped for passing the limit, or the call ended.
    // deviation: D-34
    pub(super) fn check(&self) -> Result<(), ExtractError> {
        match &self.failed {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    /// Whether `bytes` are within the limit; the walk fails if not.
    // deviation: D-34
    fn fits(&mut self, bytes: usize) -> bool {
        let fits = self.max_bytes.is_none_or(|max| bytes <= max);
        if !fits {
            self.failed = Some(ExtractError::Rejected(Rejection::OutputTooLarge));
        }
        fits
    }

    /// Appends to the text unless it would pass the byte limit.
    fn write(&mut self, piece: &str) {
        if self.fits(self.text.len().saturating_add(piece.len())) {
            self.text.push_str(piece);
        }
    }

    /// Appends one piece, which may be empty, to the innermost open quote body, or to the text.
    pub(super) fn push(&mut self, piece: &str) {
        self.last = piece.chars().next_back();
        if self.quotes.is_empty() {
            self.write(piece);
        } else {
            self.push_quoted(piece);
        }
    }

    /// `push` inside a quote: the limit counts the body as it is before marking, then each line
    /// of the piece is marked.
    fn push_quoted(&mut self, piece: &str) {
        // deviation: D-34
        let held = self.held.saturating_add(piece.len());
        if !self.fits(held) {
            return;
        }
        self.held = held;
        for (index, segment) in piece.split(is_line_break).enumerate() {
            if self.failed.is_some() {
                return;
            }
            if index > 0 {
                self.end_line();
            }
            self.extend_line(segment);
        }
    }

    /// Adds `segment`, which has no line break, to the current line of the innermost quote.
    fn extend_line(&mut self, segment: &str) {
        if segment.is_empty() {
            return;
        }
        if self.open < self.quotes.len() {
            if segment.chars().all(|c| c == '\u{2424}') {
                if let Some(quote) = self.quotes.last_mut() {
                    quote.blanks = quote.blanks.saturating_add(segment.chars().count());
                }
                return;
            }
            self.start_line();
        }
        self.write(segment);
    }

    /// Ends the current line of the innermost quote. A line of U+2424 only is a paragraph break.
    fn end_line(&mut self) {
        let depth = self.quotes.len();
        if self.open >= depth {
            self.open = depth.saturating_sub(1);
        } else {
            let marked = self.marked >= depth;
            let Some(quote) = self.quotes.last_mut() else {
                return;
            };
            if quote.blanks == 0 {
                return;
            }
            quote.bare_pending |= marked;
            quote.blanks = 0;
        }
        if let Err(error) = tick(&mut self.quoted_lines, self.call) {
            self.failed = Some(error);
        }
    }

    /// Writes what comes before the first content of a line: for the quotes that already have a
    /// marked line, their pending bare lines, the line break and the prefixes, then the prefix of
    /// each quote that has none yet.
    fn start_line(&mut self) {
        let depth = self.quotes.len();
        if self.open < self.marked {
            for index in 0..self.marked {
                let pending = self
                    .quotes
                    .get_mut(index)
                    .is_some_and(|quote| std::mem::take(&mut quote.bare_pending));
                if pending {
                    self.break_line();
                    self.write_prefixes(index);
                    self.write(">");
                }
            }
            self.break_line();
            self.write_prefixes(self.marked);
            self.write_blanks(self.marked.saturating_sub(1));
        }
        for index in self.marked..depth {
            let start = (self.text.len(), self.breaks);
            if let Some(quote) = self.quotes.get_mut(index) {
                quote.start = Some(start);
            }
            self.write("> ");
            self.write_blanks(index);
        }
        self.marked = depth;
        self.open = depth;
    }

    fn break_line(&mut self) {
        self.write("\n");
        self.breaks = self.breaks.saturating_add(1);
    }

    fn write_prefixes(&mut self, count: usize) {
        for _ in 0..count {
            self.write("> ");
        }
    }

    /// Writes the U+2424 characters held back for the quote at `index`, whose line has content now.
    fn write_blanks(&mut self, index: usize) {
        let blanks = self
            .quotes
            .get_mut(index)
            .map_or(0, |quote| std::mem::take(&mut quote.blanks));
        for _ in 0..blanks {
            self.write("\u{2424}");
        }
    }

    /// Starts the body of a quote, on a new line if the output is not at one.
    // upstream: xml.py::_process_quote
    pub(super) fn open_quote(&mut self) {
        if !matches!(self.last, Some('\n') | None) {
            self.push("\n");
        }
        if self.quotes.is_empty() {
            self.held = self.text.len();
        }
        self.quotes.push(Quote {
            held_below: self.held,
            ..Quote::default()
        });
        self.last = None;
    }

    /// Ends the body of the innermost quote. What the limit counted as its body is replaced by the
    /// bytes of its marked lines, as the quote around it receives them.
    // upstream: xml.py::_process_quote
    pub(super) fn close_quote(&mut self) {
        let Some(quote) = self.quotes.pop() else {
            return;
        };
        let depth = self.quotes.len();
        self.open = self.open.min(depth);
        self.marked = self.marked.min(depth);
        if depth == 0 {
            return;
        }
        // the text since the first marked line, less the prefixes of the quotes around this one
        let marked = quote.start.map_or(0, |(len, breaks)| {
            let around = self.breaks.saturating_sub(breaks).saturating_mul(depth);
            self.text
                .len()
                .saturating_sub(len)
                .saturating_sub(around.saturating_mul(2))
        });
        // deviation: D-34
        self.held = quote.held_below.saturating_add(marked);
        self.fits(self.held);
    }

    /// The last character of the last piece, `None` if nothing yet or if the last piece was empty.
    // upstream: xml.py::_last_char
    pub(super) fn last_char(&self) -> Option<char> {
        self.last
    }

    /// Whether the last character already separates content.
    pub(super) fn ends_with_separator(&self) -> bool {
        SEPARATORS.contains(&self.last_char())
    }

    /// Appends `text`, dropping a leading space after a separator; an empty text is not appended.
    // upstream: xml.py::_append_spaced
    pub(super) fn append_spaced(&mut self, text: &str) {
        let text = match text.strip_prefix(' ') {
            Some(rest) if self.ends_with_separator() => rest,
            _ => text,
        };
        if !text.is_empty() {
            self.push(text);
        }
    }
}
