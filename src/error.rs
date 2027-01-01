//! Error types of the extraction pipeline.

use std::fmt;

/// Why an extraction call returned no result.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExtractError {
    /// The page was rejected by one of upstream's checks.
    Rejected(Rejection),
    /// The caller's `CancelToken` was cancelled.
    Cancelled,
    /// The caller's deadline passed.
    DeadlineExceeded,
}

/// The upstream check that rejected a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rejection {
    /// The document has no usable tree.
    EmptyTree,
    /// The `html` language attribute does not match the target language.
    WrongHtmlLang,
    /// The URL is blacklisted.
    BlacklistedUrl,
    /// Required metadata is missing; the payload names the fields.
    MissingMetadata(MissingFields),
    /// The tree exceeds a limit; the payload names which one.
    TreeTooLarge(TreeLimit),
    /// The extracted text is shorter than the minimum. Both counts are in characters (`chars()`),
    /// the text and the comments each measured against its own minimum.
    TooShort {
        /// The characters of the extracted text.
        text_chars: usize,
        /// The characters of the extracted comments.
        comments_chars: usize,
    },
    /// The text is a duplicate of one seen before.
    Duplicate,
    /// The detected language does not match the target language.
    WrongLanguage,
    /// The input exceeds a size limit; the payload names which one.
    InputTooLarge(InputLimit),
    /// An output walk built more bytes than `Options::max_output_bytes` (D-34): a deeply nested list
    /// indents each item by its depth, so a small page can have a text of many times its size.
    OutputTooLarge,
    /// A value upstream raises on: either a `ValueError` or `TypeError` upstream catches (a tag name
    /// lxml refuses to create; it returns no result) or a raise that escapes `extract` (a span or
    /// character reference of more than 4300 digits, a URL `urljoin` rejects, a `hi` rend with no
    /// HTML tag, a heading level `int` rejects, a text reference that decodes to a character XML
    /// cannot hold).
    InvalidValue,
}

/// The metadata fields a page lacks, carried by [`Rejection::MissingMetadata`]. Each flag is `true`
/// when that field is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingFields {
    date: bool,
    title: bool,
    url: bool,
}

impl MissingFields {
    /// The missing fields, or `None` when all three are present.
    pub(crate) fn new(date: bool, title: bool, url: bool) -> Option<Self> {
        (date || title || url).then_some(Self { date, title, url })
    }

    /// Whether the `date` field is missing.
    pub fn date(self) -> bool {
        self.date
    }

    /// Whether the `title` field is missing.
    pub fn title(self) -> bool {
        self.title
    }

    /// Whether the `url` field is missing.
    pub fn url(self) -> bool {
        self.url
    }

    /// The names of the missing fields, in upstream's check order: `date`, `title`, `url`.
    pub fn names(self) -> impl Iterator<Item = &'static str> {
        [
            ("date", self.date),
            ("title", self.title),
            ("url", self.url),
        ]
        .into_iter()
        .filter_map(|(name, missing)| missing.then_some(name))
    }
}

/// The limit a [`Rejection::TreeTooLarge`] hit, so the caller knows which one it was. Each has a setting
/// to change except `TagAttributes`, `RecursionDepth` and `XmlDepth`, which are fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TreeLimit {
    /// The node budget, `Options::max_nodes`, or the attribute budget derived from it (D-5).
    MaxNodes,
    /// More than 1,000 attributes on one tag, duplicates included (D-5). Always on.
    TagAttributes,
    /// More children of the extracted body than `Config::max_tree_size`, counted after the `hi`
    /// elements are dissolved. `children` is that count.
    MaxTreeSize {
        /// The children of the body after the `hi` elements are dissolved.
        children: usize,
    },
    /// Table construction minted more cells than its budget in one tree (D-9).
    TableCells,
    /// A walk needs more than `MAX_DEPTH` (256) recursive steps (D-32). Always on, and not
    /// configurable. A caller tree reaches it, and so does a parsed page in slow mode with 129
    /// nested `blockquote` elements whose output keeps formatting.
    RecursionDepth,
    /// The XML or XML-TEI output nests elements deeper than libxml2's parser accepts, 256 levels,
    /// where upstream reparses it with `XMLParser(remove_blank_text=True)` and raises
    /// `XMLSyntaxError`. Always on, and not configurable. A caller tree reaches it, and so does a
    /// parsed page whose lists nest 127 levels deep in the XML-TEI format.
    XmlDepth,
}

impl fmt::Display for TreeLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MaxNodes => f.write_str("max_nodes"),
            Self::TagAttributes => f.write_str("attributes per tag"),
            Self::MaxTreeSize { children } => write!(f, "max_tree_size ({children} children)"),
            Self::TableCells => f.write_str("table cells"),
            Self::RecursionDepth => f.write_str("recursion deeper than MAX_DEPTH (256) steps"),
            Self::XmlDepth => f.write_str("XML output nested deeper than 256 elements"),
        }
    }
}

/// The limit an [`Rejection::InputTooLarge`] hit, so the caller knows which setting to change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputLimit {
    /// The raw input is longer than `max_input_bytes` (D-11). Checked before decompression.
    MaxInputBytes,
    /// gzip or zstd output is longer than `Config::max_file_size` (D-29); brotli and zlib are not
    /// checked.
    MaxFileSize,
    /// A JSON node count or offset does not fit 32 bits, which is text over 4 GiB.
    JsonSize,
}

impl fmt::Display for InputLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MaxInputBytes => f.write_str("max_input_bytes"),
            Self::MaxFileSize => f.write_str("max_file_size"),
            Self::JsonSize => f.write_str("JSON node count or offset past 32 bits"),
        }
    }
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TreeTooLarge(limit) => write!(f, "tree is too large: {limit}"),
            Self::InputTooLarge(limit) => write!(f, "input is too large: {limit}"),
            Self::OutputTooLarge => f.write_str("output is too large: max_output_bytes"),
            Self::EmptyTree => f.write_str("empty tree"),
            Self::WrongHtmlLang => {
                f.write_str("html lang attribute does not match the target language")
            }
            Self::BlacklistedUrl => f.write_str("URL is blacklisted"),
            Self::MissingMetadata(missing) => {
                let names: Vec<&str> = missing.names().collect();
                write!(f, "required metadata is missing: {}", names.join(", "))
            }
            Self::TooShort {
                text_chars,
                comments_chars,
            } => write!(
                f,
                "extracted text is too short: {text_chars} text chars, {comments_chars} comment chars"
            ),
            Self::Duplicate => f.write_str("duplicate text"),
            Self::WrongLanguage => {
                f.write_str("detected language does not match the target language")
            }
            Self::InvalidValue => f.write_str("a value upstream cannot parse"),
        }
    }
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(reason) => write!(f, "page rejected: {reason}"),
            Self::Cancelled => f.write_str("extraction cancelled"),
            Self::DeadlineExceeded => f.write_str("extraction deadline exceeded"),
        }
    }
}

impl std::error::Error for ExtractError {}

/// The result of a step upstream wraps in `except Exception`: `Rejected(_)` stands for that
/// exception and gives `Ok(None)`. `Cancelled` and `DeadlineExceeded` are the caller's, so they
/// stay errors.
pub(crate) fn caught<T>(result: Result<T, ExtractError>) -> Result<Option<T>, ExtractError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(ExtractError::Rejected(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
