//! CPython's `punycode` codec and the `ToASCII` step of its `idna` codec, which courlan's host helpers call
//! as `text.encode("punycode")`, `bytes.decode("punycode")` and `text.encode("idna")`.
//!
//! Nameprep (RFC 3491) is left out (D-16).

use crate::pystr::lower;

const ACE_PREFIX: &str = "xn--";
/// `ToASCII` refuses a label of this many bytes or more.
const MAX_ENCODED_LABEL_BYTES: usize = 64;

// Punycode parameters (RFC 3492, section 5).
const BASE: u64 = 36;
const TMIN: u64 = 1;
const TMAX: u64 = 26;
const INITIAL_BIAS: u64 = 72;
const INITIAL_N: u64 = 0x80;
const MAX_CODE_POINT: u64 = 0x10_FFFF;
/// Punycode digit values 0 to 35.
const DIGITS: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";

/// A non-ASCII label of this many code points or more has an `xn--` form of 64 bytes or more, since
/// punycode writes at least one character per code point.
const MIN_OVERLONG_LABEL_CHARS: usize = MAX_ENCODED_LABEL_BYTES - ACE_PREFIX.len();

/// `ToASCII` of a decoded label, without nameprep. `None` where CPython raises `UnicodeError`.
// upstream: cpython Lib/encodings/idna.py::ToASCII
pub(crate) fn to_ascii(label: &str) -> Option<String> {
    if label.is_ascii() {
        return (1..MAX_ENCODED_LABEL_BYTES)
            .contains(&label.len())
            .then(|| label.to_owned());
    }
    // deviation: D-16: nameprep (and the ASCII check after it) would run here
    if label.chars().nth(MIN_OVERLONG_LABEL_CHARS - 1).is_some()
        || lower(label).starts_with(ACE_PREFIX)
    {
        return None;
    }
    let encoded = format!("{ACE_PREFIX}{}", punycode_encode(label));
    (encoded.len() < MAX_ENCODED_LABEL_BYTES).then_some(encoded)
}

/// The count as `u64`; labels are far shorter than `u64::MAX`.
fn count(len: usize) -> u64 {
    u64::try_from(len).unwrap_or(u64::MAX)
}

/// Threshold of the digit at position `j` of a generalized integer.
// upstream: cpython Lib/encodings/punycode.py::T
fn threshold(j: u64, bias: u64) -> u64 {
    (BASE * (j + 1)).saturating_sub(bias).clamp(TMIN, TMAX)
}

/// The next bias after a delta of `delta` was handled (RFC 3492, section 6.1).
// upstream: cpython Lib/encodings/punycode.py::adapt
fn adapt(delta: u64, first: bool, numchars: u64) -> u64 {
    let mut delta = if first { delta / 700 } else { delta / 2 };
    delta += delta / numchars;
    let mut divisions = 0;
    // ((BASE - TMIN) * TMAX) / 2
    while delta > 455 {
        delta /= BASE - TMIN;
        divisions += BASE;
    }
    divisions + BASE * delta / (delta + 38)
}

/// Python `bytes.decode("punycode")` (strict). `None` where it raises `UnicodeDecodeError`, and where
/// a value passes `u64` or a code point is a surrogate (CPython raises either way: the code point
/// limit or the nameprep prohibition of surrogates, which Rust cannot hold).
///
/// The codec inserts each code point into the text at a position relative to the text so far, which
/// costs O(n^2) for n code points. Here the insertions are only recorded, then replayed from the last to
/// the first: the last insertion at index `i` takes the `i`-th still free slot of the final text, found
/// with a Fenwick tree, so the time is O(n log n) (reasoned from the loops; the hang guard
/// `unicode_host_long_xn_label_decode_terminates_in_bound` covers it). The result equals the codec's.
// upstream: cpython Lib/encodings/punycode.py::punycode_decode
pub(crate) fn punycode_decode(encoded: &[u8]) -> Option<String> {
    let (base, extended) = match encoded.iter().rposition(|&byte| byte == b'-') {
        Some(delimiter) => {
            let (base, rest) = encoded.split_at_checked(delimiter)?;
            (base, rest.get(1..)?)
        }
        None => (&[][..], encoded),
    };
    if !base.is_ascii() {
        return None;
    }
    // (index in the text at that moment, code point) of each insertion, in order
    let mut insertions: Vec<(usize, char)> = Vec::new();
    let mut code = INITIAL_N;
    // CPython's `pos` plus one, so it never goes below zero
    let mut next_pos = 0_u64;
    let mut bias = INITIAL_BIAS;
    let mut start = 0;
    while start < extended.len() {
        let (end, delta) = decode_generalized_number(extended, start, bias)?;
        // deviation: D-17: upstream raises `OverflowError` for a position of 2**63 or more; every value
        // that large ends in `None` here, through the checks below and the checked operations
        let pos = next_pos.checked_add(delta)?;
        let text_len = count(base.len()) + count(insertions.len());
        let slots = text_len + 1;
        code = code.checked_add(pos / slots)?;
        // upstream raises `UnicodeDecodeError` here (`OverflowError` from 2**63, D-17)
        if code > MAX_CODE_POINT {
            return None;
        }
        let index = usize::try_from(pos % slots).ok()?;
        insertions.push((index, char::from_u32(u32::try_from(code).ok()?)?));
        next_pos = count(index) + 1;
        bias = adapt(delta, start == 0, text_len + 1);
        start = end;
    }
    let mut placed: Vec<Option<char>> = vec![None; base.len() + insertions.len()];
    let mut used = HandledPositions::new(placed.len());
    for &(index, code_point) in insertions.iter().rev() {
        let slot = used.nth_unmarked(index)?;
        used.mark(slot);
        *placed.get_mut(slot)? = Some(code_point);
    }
    let mut basic = base.iter().map(|&byte| char::from(byte));
    placed
        .into_iter()
        .map(|slot| slot.or_else(|| basic.next()))
        .collect()
}

/// One generalized variable-length integer of `extended` from `start`: the index after it and its
/// value. `None` for an invalid or missing digit and for a value past `u64`.
// upstream: cpython Lib/encodings/punycode.py::decode_generalized_number
fn decode_generalized_number(extended: &[u8], start: usize, bias: u64) -> Option<(usize, u64)> {
    let mut value = 0_u64;
    let mut weight = 1_u64;
    for (j, (index, &byte)) in (0..).zip(extended.iter().enumerate().skip(start)) {
        let digit = match byte.to_ascii_uppercase() {
            letter @ b'A'..=b'Z' => u64::from(letter - b'A'),
            number @ b'0'..=b'9' => u64::from(number - b'0') + 26,
            _ => return None,
        };
        let digit_threshold = threshold(j, bias);
        // deviation: D-17
        value = value.checked_add(digit.checked_mul(weight)?)?;
        if digit < digit_threshold {
            return Some((index + 1, value));
        }
        // deviation: D-17
        weight = weight.checked_mul(BASE - digit_threshold)?;
    }
    None
}

/// Python `text.encode("punycode")`: the basic characters, `-` when there are any, then the deltas of
/// the others.
///
/// The non-basic code points are handled in ascending order as the codec does, and a delta counts the
/// already handled characters before a position with a Fenwick tree, so the time is O(n log n) for n code
/// points (reasoned from the loops, not measured), and no sum passes `u64` for any text that fits in memory.
// upstream: cpython Lib/encodings/punycode.py::punycode_encode
pub(crate) fn punycode_encode(text: &str) -> String {
    let code_points: Vec<u64> = text.chars().map(|c| u64::from(u32::from(c))).collect();
    let mut output: String = text.chars().filter(char::is_ascii).collect();
    let basic_count = count(output.len());
    if basic_count > 0 {
        output.push('-');
    }
    let mut handled_positions = HandledPositions::new(code_points.len());
    let mut others: Vec<(u64, usize)> = Vec::new();
    for (position, &code_point) in code_points.iter().enumerate() {
        if code_point < INITIAL_N {
            handled_positions.mark(position);
        } else {
            others.push((code_point, position));
        }
    }
    others.sort_unstable();
    let mut handled = basic_count;
    let mut code = INITIAL_N;
    // the characters after the last occurrence of the previous code point, and the step to the next code
    let mut carry = 0_u64;
    let mut bias = INITIAL_BIAS;
    for occurrences in others.chunk_by(|a, b| a.0 == b.0) {
        let Some(&(next, _)) = occurrences.first() else {
            continue;
        };
        let handled_before = handled;
        let mut delta = carry + (next - code) * (handled_before + 1);
        let mut previous_rank = 0;
        for &(_, position) in occurrences {
            let rank = handled_positions.before(position);
            delta += count(rank - previous_rank);
            push_generalized_number(&mut output, delta, bias);
            bias = adapt(delta, handled == basic_count, handled + 1);
            delta = 0;
            handled += 1;
            previous_rank = rank;
        }
        carry = handled_before - count(previous_rank) + 1;
        for &(_, position) in occurrences {
            handled_positions.mark(position);
        }
        code = next + 1;
    }
    output
}

/// The marked positions of a text, counted by prefix and searched by rank in O(log n): a Fenwick tree.
/// `punycode_encode` marks the positions it has handled, `punycode_decode` the slots it has filled.
struct HandledPositions {
    tree: Vec<usize>,
}

impl HandledPositions {
    fn new(len: usize) -> Self {
        Self {
            tree: vec![0; len + 1],
        }
    }

    fn mark(&mut self, position: usize) {
        let mut index = position + 1;
        while let Some(slot) = self.tree.get_mut(index) {
            *slot += 1;
            index += index.isolate_lowest_one();
        }
    }

    /// The marked positions below `position`.
    fn before(&self, position: usize) -> usize {
        let mut index = position;
        let mut total = 0;
        while index > 0 {
            total += self.tree.get(index).copied().unwrap_or(0);
            index &= index - 1;
        }
        total
    }

    /// The position of the `rank`-th (from 0) unmarked position, `None` when there are fewer.
    fn nth_unmarked(&self, mut rank: usize) -> Option<usize> {
        let len = self.tree.len().checked_sub(1)?;
        let mut step = 1_usize.checked_shl(len.checked_ilog2()?)?;
        let mut position = 0;
        while step > 0 {
            let next = position + step;
            if let Some(&marked) = self.tree.get(next) {
                let unmarked = step.saturating_sub(marked);
                if unmarked <= rank {
                    position = next;
                    rank -= unmarked;
                }
            }
            step >>= 1;
        }
        (position < len).then_some(position)
    }
}

/// Appends `number` as a generalized variable-length integer.
// upstream: cpython Lib/encodings/punycode.py::generate_generalized_integer
fn push_generalized_number(output: &mut String, mut number: u64, bias: u64) {
    let mut j = 0;
    loop {
        let digit_threshold = threshold(j, bias);
        if number < digit_threshold {
            output.push(digit_char(number));
            return;
        }
        let range = BASE - digit_threshold;
        output.push(digit_char(
            digit_threshold + (number - digit_threshold) % range,
        ));
        number = (number - digit_threshold) / range;
        j += 1;
    }
}

/// The punycode character of a digit value below [`BASE`].
fn digit_char(digit: u64) -> char {
    usize::try_from(digit)
        .ok()
        .and_then(|index| DIGITS.get(index))
        .map_or('-', |&byte| char::from(byte))
}

#[cfg(test)]
mod tests;
