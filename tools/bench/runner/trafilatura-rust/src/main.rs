#[path = "../../common.rs"]
mod common;
use trafilatura_rust::{Call, Format, Input, Options};

fn main() {
    let a = common::args();
    let options = Options::new()
        .fast(std::env::var_os("BENCH_SLOW").is_none())
        .format(Format::Txt)
        .with_metadata(a.meta)
        .comments(a.mode != "out");
    #[cfg(feature = "rusty_xml")]
    let options = options.parser(trafilatura_rust::Parser::RustyXml);
    let ex = options.build();
    common::run(&a, |data| {
        let call = Call::default().max_date("2026-10-01");
        match ex.extract(&Input::bytes(data), &call) {
            Ok(text) => (true, text),
            Err(_) => (false, String::new()),
        }
    });
}
