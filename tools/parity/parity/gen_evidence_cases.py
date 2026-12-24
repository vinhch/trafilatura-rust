"""Generates tests/evidence_cases/cases.rs: one test per evidence case, each named by its matrix row.

Regenerate with (from the repository root, Git Bash or Linux; Docker on Windows and macOS):

    scripts/oracle.sh 'from parity.gen_evidence_cases import main; main()' > tests/evidence_cases/cases.rs

An `EvidenceCase` is a page and the options of one `extract` call whose output no ported upstream test
observes. The expected value is `extract(html, fast=True, date_extraction_params={"max_date": MAX_DATE}, **kwargs)`:
`extract` has no `max_date` parameter, and `Extractor` merges `date_params` over `set_date_params(...)`
(`settings.py`), so `original_date` and `extensive_search` keep upstream's defaults, as `Call::max_date` alone does
on the Rust side. A sub-phase adds its cases to `REGISTRY` under its matrix row; a case never goes into the table of
another generator.

`KWARGS` is the closed vocabulary of `tests/evidence_cases/main.rs`; `render` rejects any other key so a case cannot
silently ignore an option. `deduplicate` is absent: upstream's cache is process-global, so cases would depend on
their order. A case that needs it adds it with its own cache.
"""

import re
import sys
from collections.abc import Callable
from dataclasses import dataclass, field

from parity import MAX_DATE
from parity.gen_output_format_cases import rust_opt
from parity.gen_xpath_cases import rust_str

KWARGS = frozenset({
    "output_format", "include_links", "include_images", "include_comments", "include_tables", "with_metadata", "url",
})


@dataclass(frozen=True)
class EvidenceCase:
    row: str
    name: str
    html: str
    kwargs: dict = field(default_factory=dict)


def metadata_page(head: str) -> str:
    "A page with `head` and an article long enough to be extracted, for the cases that read the metadata in the output."
    return f"<html><head>{head}</head><body><article><p>{'Some article text here. ' * 30}</p></article></body></html>"


REGISTRY: list[EvidenceCase] = [
    EvidenceCase(
        row="harness",
        name="plain_paragraph",
        html="<html><body><p>Evidence harness paragraph, long enough to be kept as the main text of the page.</p></body></html>",
        kwargs={},
    ),
    EvidenceCase(
        row="80e5340/1",
        name="rescue_keeps_captured_comments_out",
        html=(
            '<html><body><div id="main"><p>Short main text of the page.</p></div>'
            '<div id="comments"><div class="comment-list"><p>A captured comment that is long enough to count '
            "as a comment of its own on this page.</p></div></div></body></html>"
        ),
        kwargs={"include_comments": True},
    ),
    EvidenceCase(
        row="65eac05/2",
        name="heading_image_data_src_resolved_against_page",
        html=(
            '<html><body><article><h2>Section title <img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" '
            'data-src="icons/real.png" alt="icon"></h2><p>The paragraph under the heading is long enough to be kept '
            "as the main text of the page, with a few more words to be safe.</p></article></body></html>"
        ),
        kwargs={"output_format": "markdown", "include_images": True, "url": "https://example.org/a/b/page.html"},
    ),
    EvidenceCase(
        row="9b94ff7/17",
        name="tei_publisher_is_hostname_when_sitename_equals_it",
        html=(
            '<html><head><meta property="og:site_name" content="Example.org"/></head><body><article><p>'
            + "Some article text here. " * 30
            + "</p></article></body></html>"
        ),
        kwargs={"output_format": "xmltei", "with_metadata": True, "url": "https://www.example.org/page"},
    ),
    EvidenceCase(
        row="1622ce8/1",
        name="title_segment_naming_the_host_is_the_sitename",
        html=metadata_page('<title>Mr. Smith goes to Washington | example.com</title>'),
        kwargs={"output_format": "json", "with_metadata": True, "url": "https://www.example.com/page"},
    ),
    EvidenceCase(
        row="9b94ff7/6",
        name="first_og_url_wins",
        html=metadata_page(
            '<meta property="og:url" content="https://example.org/a"/><meta property="og:url" content="https://example.org/b"/>'
        ),
        kwargs={"output_format": "json", "with_metadata": True},
    ),
    EvidenceCase(
        row="9b94ff7/7",
        name="relative_og_image_joined_to_the_page_url",
        html=metadata_page('<meta property="og:image" content="/img/share.png"/>'),
        kwargs={"output_format": "json", "with_metadata": True, "url": "https://example.org/a/b"},
    ),
    EvidenceCase(
        row="9b94ff7/10",
        name="json_ld_author_name_list_with_a_non_string",
        html=metadata_page(
            '<script type="application/ld+json">{"@context": "https://schema.org", "@type": "NewsArticle", '
            '"headline": "Head Line", "author": {"@type": "person", "name": ["A", 1]}}</script>'
        ),
        kwargs={"output_format": "json", "with_metadata": True},
    ),
    EvidenceCase(
        row="9b94ff7/13",
        name="review_news_article_gives_title_author_and_pagetype",
        html=metadata_page(
            '<script type="application/ld+json">{"@context": "https://schema.org", "@type": "ReviewNewsArticle", '
            '"headline": "Head Line", "author": {"@type": "Person", "name": "Jane Doe"}}</script>'
        ),
        kwargs={"output_format": "json", "with_metadata": True},
    ),
    EvidenceCase(
        row="168e865/4",
        name="keywords_differing_in_case_give_one_tag",
        html=metadata_page('<meta name="keywords" content="lxml, LXML"/>'),
        kwargs={"output_format": "json", "with_metadata": True},
    ),
]

HEADER = """\
// @generated by tools/parity/parity/gen_evidence_cases.py. Do not edit. Regenerate from the repository root with:
//   scripts/oracle.sh 'from parity.gen_evidence_cases import main; main()' > tests/evidence_cases/cases.rs
// One test per evidence case: `extract` with fast=True on pages whose output no ported upstream test observes.

use super::check;
"""


def fn_name(case: EvidenceCase) -> str:
    return f"evidence_{re.sub('[^0-9A-Za-z]', '_', case.row)}_{case.name}"


def rust_options(kwargs: dict) -> str:
    unknown = sorted(set(kwargs) - KWARGS)
    if unknown:
        raise ValueError(f"unknown kwargs {unknown}; the vocabulary is {sorted(KWARGS)}")
    pairs = ((key, str(value).lower() if isinstance(value, bool) else str(value)) for key, value in kwargs.items())
    return ", ".join(f"({rust_str(key)}, {rust_str(value)})" for key, value in pairs)


def render(cases: list[EvidenceCase], run: Callable[[EvidenceCase], str | None]) -> str:
    names = [fn_name(case) for case in cases]
    duplicates = sorted({name for name in names if names.count(name) > 1})
    if duplicates:
        raise ValueError(f"duplicate test names {duplicates}")
    out = [HEADER, "/// The `max_date` of every case (`Call::max_date`); `filedate` comes from it.",
           f"pub(crate) const MAX_DATE: &str = {rust_str(MAX_DATE)};", ""]
    for case, name in zip(cases, names):
        out += [
            "#[rustfmt::skip]",
            "#[test]",
            f"fn {name}() {{ check({rust_str(case.html)}, &[{rust_options(case.kwargs)}], {rust_opt(run(case))}); }}",
            "",
        ]
    return "\n".join(out)


def oracle(case: EvidenceCase) -> str | None:
    from trafilatura import extract

    text = extract(case.html, fast=True, date_extraction_params={"max_date": MAX_DATE}, **case.kwargs)
    assert text is None or isinstance(text, str), (case.row, case.name)
    return text


def main() -> None:
    from parity.generate import check_libxml2
    check_libxml2()
    sys.stdout.write(render(REGISTRY, oracle))
    print(f"{len(REGISTRY)} evidence cases", file=sys.stderr)
