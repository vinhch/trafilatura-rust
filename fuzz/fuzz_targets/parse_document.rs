// Checks that parsing arbitrary text never panics, times out or exhausts memory; an `Err` is a valid outcome.
#![no_main]

use libfuzzer_sys::fuzz_target;
use trafilatura_rust::__internals::{ParseLimits, parse_document};
use trafilatura_rust::{Call, Parser};

fuzz_target!(|html: &str| {
    for parser in [Parser::Libxml2, Parser::RustyXml] {
        let limits = ParseLimits {
            parser,
            ..ParseLimits::default()
        };
        let _ = parse_document(html, &limits, &Call::default());
    }
});
