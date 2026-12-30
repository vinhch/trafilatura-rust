#[path = "../../common.rs"]
mod common;
use trafilatura_rust::{Call, Format, Input, Options};

fn main() {
    let a = common::args();
    let ex = Options::new()
        .format(Format::Txt)
        .with_metadata(a.meta)
        .comments(a.mode != "out")
        .build();
    common::run(&a, |data| {
        let call = Call::default().max_date("2026-10-01");
        match ex.extract(&Input::bytes(data), &call) {
            Ok(text) => (true, text),
            Err(_) => (false, String::new()),
        }
    });
}
