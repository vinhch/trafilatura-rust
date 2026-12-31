# Benchmarks

Recorded time and memory of this crate, upstream trafilatura 2.4.0 (Python) and two other Rust ports, as a
baseline to compare later runs with. It is not a ranking: the four do not produce the same output.
This crate follows upstream Python and is not a line-by-line port; where it differs on purpose,
[`deviations.md`](deviations.md) says so. For the everyday crate-against-upstream measurement, see
[`parity-harness.md`](parity-harness.md).

## What was measured

| Contender | Revision |
| --- | --- |
| trafilatura-rust | `245e166`, default parser |
| trafilatura-rust, rusty_xml | the same revision, built with feature `rusty_xml`, `Parser::RustyXml` |
| upstream trafilatura 2.4.0 | the release pinned in `Cargo.toml` at `4b27ee7`, on Python 3.13 |
| [markusmobius/rust-trafilatura](https://github.com/markusmobius/rust-trafilatura) | `4b9e36b`, `default-features = false` |
| [nchapman/trafilatura-rs](https://github.com/nchapman/trafilatura-rs) | `f87bb1d` |

- Host: Intel Core i7-12700H, Windows 11, one Linux x86_64 container (Docker 29, 20 CPUs, 31 GiB).
  Rust 1.101.0, default release profile, system allocator, one thread.
- Corpus: 1,046 pages of the parity corpus (upstream `tests/eval`, `tests/cache`, `tests/resources`).
- Options: fast mode, dedup off, plain text, comments on. The upstream trafilatura 2.4.0 and trafilatura-rust runs use
  `max_date` 2026-10-01 and the extensive date search. markusmobius/rust-trafilatura is set to the extensive date
  search; nchapman/trafilatura-rs has none.
- One timed call decodes, parses and extracts a page. nchapman/trafilatura-rs takes `&str`, so its runner decodes
  the 27 non-UTF-8 pages inside the clock.

The two trafilatura-rust columns come from one session, later on the same host than the other three, so a
time gap under about 7% against those is within the drift between sessions.

## Averaging

- Time: a sample is the sum over all pages of each page's median of 5 calls. There are 6 samples
  per contender and option set (3 runs of 2 rounds in rotated order). A sample more than 5% from
  the median of its 6 is dropped as noise; the figure is the mean of the rest.
- Peak RSS: mean of 3 runs, one process over the whole corpus.
- Heap: one run. One `LD_PRELOAD` meter wraps `malloc` for every contender, so libxml2 is counted;
  upstream trafilatura 2.4.0 runs with `PYTHONMALLOC=malloc`, so Python's own objects are counted too. A page's figure
  is the peak of live bytes above what was live before the call.

## Metadata on

All contenders do comparable work: the two other ports have no switch to turn metadata off.

| | trafilatura-rust | trafilatura-rust, rusty_xml | upstream trafilatura 2.4.0 | markusmobius/rust-trafilatura | nchapman/trafilatura-rs |
| --- | ---: | ---: | ---: | ---: | ---: |
| Time per page, mean (ms) | 2.60 | 2.01 | 16.38 | 4.63 | 5.21 |
| Time, corpus sum (ms) | 2,722 | 2,106 | 17,129 | 4,847 | 5,449 |
| Samples kept, of 6 | 6 | 6 | 6 | 5 | 5 |
| Range of kept samples (ms) | 2,693-2,776 | 2,086-2,127 | 16,843-17,611 | 4,738-4,932 | 5,261-5,694 |
| Peak heap per page, mean (KB) | 543 | 531 | 1,922 | 2,583 | 1,883 |
| Peak heap, largest (MB) | 7.8 | 7.8 | 31.8 | 183.4 | 30.7 |
| Allocations per page, mean | 5,262 | 5,362 | 309,278 | 36,766 | 27,200 |
| Peak RSS, corpus (MiB) | 29 | 29 | 137 | 389 | 42 |
| Peak RSS, largest page alone (MiB) | 13 | 13 | 64 | 125 | 15 |
| Peak RSS, no pages (MiB) | 4.3 | 4.7 | 41 | 6.6 | 4.0 |

## Metadata off

| | trafilatura-rust | trafilatura-rust, rusty_xml | upstream trafilatura 2.4.0 |
| --- | ---: | ---: | ---: |
| Time per page, mean (ms) | 1.77 | 1.19 | 9.95 |
| Time, corpus sum (ms) | 1,851 | 1,240 | 10,412 |
| Samples kept, of 6 | 6 | 4 | 6 |
| Range of kept samples (ms) | 1,838-1,870 | 1,226-1,271 | 10,092-10,785 |
| Peak heap per page, mean (KB) | 474 | 479 | 1,857 |
| Peak heap, largest (MB) | 7.8 | 7.8 | 22.2 |
| Allocations per page, mean | 3,616 | 3,717 | 196,512 |
| Peak RSS, corpus (MiB) | 21 | 19 | 82 |
| Peak RSS, largest page alone (MiB) | 10 | 11 | 64 |
| Peak RSS, no pages (MiB) | 4.4 | 4.7 | 41 |

## Output

Main text without comments, whitespace collapsed. F1 is over the 990 entries of upstream's
`tests/evaldata.json` that point at corpus pages.

| | trafilatura-rust | trafilatura-rust, rusty_xml | upstream trafilatura 2.4.0 | markusmobius/rust-trafilatura | nchapman/trafilatura-rs |
| --- | ---: | ---: | ---: | ---: | ---: |
| Pages with the same text as upstream trafilatura 2.4.0 | 1,046 | 1,046 | 1,046 | 642 | 428 |
| Precision | 0.908 | 0.908 | 0.908 | 0.907 | 0.903 |
| Recall | 0.936 | 0.936 | 0.936 | 0.931 | 0.918 |
| F1 | 0.922 | 0.922 | 0.922 | 0.918 | 0.910 |

## Allocator and linker flag

Both are choices of the final binary; the library sets neither. Measured on trafilatura-rust at
`245e166`, same host and corpus, 4 rounds in alternating order; time is their median of the corpus sum,
peak RSS their median.

Default parser:

| Metadata on / off | system allocator | `mimalloc` | `rusty_alloc` 2.8.0 |
| --- | ---: | ---: | ---: |
| Time, corpus sum (ms) | 2,759 / 1,874 | 2,603 / 1,757 | 2,606 / 1,750 |
| Peak RSS, corpus (MiB) | 29 / 21 | 65 / 65 | 34 / 25 |
| Peak RSS, largest page alone (MiB) | 13 / 10 | 43 / 25 | 16 / 12 |
| Peak RSS, no pages (MiB) | 4.4 / 4.4 | 8.9 / 8.7 | 4.5 / 4.6 |

`Parser::RustyXml`:

| Metadata on / off | system allocator | `mimalloc` | `rusty_alloc` 2.8.0 |
| --- | ---: | ---: | ---: |
| Time, corpus sum (ms) | 2,073 / 1,250 | 1,983 / 1,146 | 1,966 / 1,136 |
| Peak RSS, corpus (MiB) | 29 / 19 | 66 / 68 | 35 / 27 |
| Peak RSS, largest page alone (MiB) | 13 / 11 | 44 / 26 | 16 / 12 |
| Peak RSS, no pages (MiB) | 4.8 / 4.5 | 9.1 / 9.1 | 4.7 / 4.8 |

`-C link-arg=-Wl,-z,pack-relative-relocs`, measured at `9dbf929` in a separate session with the system allocator, took the
peak RSS with no pages from 4.5 to 3.7 MiB and left time unchanged. Its binary needs glibc 2.36 or
newer.

## Comparing a later run

`tools/bench/run.sh` measures this crate the same way with each parser, to compare with the two
trafilatura-rust columns, and writes upstream Python's output without timing it, for the same-text
count. `tools/bench/run.sh --all` also times upstream Python and repeats the other two ports. It needs
Docker, the upstream checkout and the unpacked fixtures (`scripts/fixtures.sh`), and `--all` fetches the
other two ports at the revisions above. Change those revisions in the script and in the table together.

- Compare runs from one host and one container; absolute times do not carry across machines.
- Recorded figures hold only for this host; on another one, run `--all` again.
- The other ports follow older references (go-trafilatura, or an older Python release), so part of a
  time difference can be work one side does not do.
- The corpus is mostly German news and blog pages. Threaded throughput is not measured here.
- The heap figures of `scripts/measure.sh` come from another meter and count differently; do not
  compare them with these.
