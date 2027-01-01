// Checks that extracting from arbitrary bytes (any encoding, possibly compressed) never panics, times
// out or exhausts memory; an `Err` is a valid outcome.
#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use trafilatura_rust::{Call, Extractor, Format, Input, Options, Parser};

const OPTION_SETS: usize = 6;

/// Index `i`: format `[Txt, Markdown, Html][i / 2]`; an odd `i` turns links, images and formatting on,
/// an even one leaves them at the defaults of `Options::new()`. Each format runs one of the two in
/// fast mode and the other in slow mode. Each set is built once per parser.
static EXTRACTORS: LazyLock<[[Extractor; 2]; OPTION_SETS]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let options = Options::new()
            .format([Format::Txt, Format::Markdown, Format::Html][i / 2])
            .fast((i / 2 + i) % 2 == 1);
        let options = if i % 2 == 1 {
            options.links(true).images(true).formatting(true)
        } else {
            options
        };
        [Parser::Libxml2, Parser::RustyXml].map(|parser| options.clone().parser(parser).build())
    })
});

fuzz_target!(|data: &[u8]| {
    // The length picks the options, so no input byte is consumed and seeds keep their magic bytes.
    for extractor in &EXTRACTORS[data.len() % OPTION_SETS] {
        let _ = extractor.extract(&Input::bytes(data), &Call::default());
    }
});
