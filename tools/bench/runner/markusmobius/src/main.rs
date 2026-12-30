#[path = "../../common.rs"]
mod common;
use rust_trafilatura::{extract, HtmlDateMode, Options};

fn main() {
    let a = common::args();
    let opts = Options {
        exclude_comments: a.mode == "out",
        // FAST would otherwise skip the extensive date search upstream runs
        html_date_mode: HtmlDateMode::Extensive,
        ..Options::default()
    };
    common::run(&a, |data| match extract(data, &opts) {
        Ok(r) => (true, r.content_text),
        Err(_) => (false, String::new()),
    });
}
