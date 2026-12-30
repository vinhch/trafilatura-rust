#[path = "../../common.rs"]
mod common;
use trafilatura::{extract, Options};

// The crate takes &str, so decoding is the caller's job and is inside the clock.
fn decode(data: &[u8]) -> std::borrow::Cow<'_, str> {
    match std::str::from_utf8(data) {
        Ok(s) => s.into(),
        Err(_) => {
            let mut d = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
            d.feed(data, true);
            d.guess(None, chardetng::Utf8Detection::Allow).decode(data).0
        }
    }
}

fn main() {
    let a = common::args();
    let opts = Options::default().with_exclude_comments(a.mode == "out");
    common::run(&a, |data| match extract(&decode(data), &opts) {
        Ok(r) => (true, r.content_text),
        Err(_) => (false, String::new()),
    });
}
