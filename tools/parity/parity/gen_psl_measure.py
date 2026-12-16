"""Hosts and courlan's answers for the suffix measure of deviation D-18.

Regenerate from the repository root (Git Bash; Docker on Windows and macOS). The container mounts the
repository read-only, so the output is staged on the host first:

    mkdir -p .temp/regen .temp/psl-measure
    cp ~/.cargo/registry/src/*/psl-<release>/data/rules.txt .temp/psl-measure/psl-rules.txt
    scripts/oracle.sh 'from parity.gen_psl_measure import main_hosts; main_hosts()' > .temp/regen/hosts.tsv
    cp .temp/regen/hosts.tsv .temp/psl-measure/hosts.tsv

The Rust side is the ignored test `registrable_domain_agrees_with_courlan_on_every_rule`; run it with
`COURLAN_MEASURE_DIR=.temp/psl-measure cargo nextest run --locked --all-features --lib --run-ignored all`
and the test name as a filter.

`<release>` is the `psl` version of `Cargo.lock`. No suffix-list data is committed: both sources are read
at run time, the `psl` rules from that file and courlan's own from the installed package.
"""

import sys
from collections.abc import Callable, Iterable
from pathlib import Path

from parity.gen_url import host_shapes

PSL_RULES = Path(__file__).resolve().parents[3] / ".temp" / "psl-measure" / "psl-rules.txt"


def read_psl_rules(path: Path) -> list[str]:
    "The rules of a `psl` crate `rules.txt`, one per line, with the `*.` and `!` markers removed."
    return [rule.removeprefix("*.").removeprefix("!") for rule in path.read_text(encoding="utf-8").splitlines()]


def courlan_rules() -> list[str]:
    "The rules of courlan's ICANN data, markers removed (`_psl_data` holds wildcard bases and exceptions bare)."
    from courlan._psl_data import EXCEPTIONS, MULTI_PART_SUFFIXES, WILDCARD_BASES

    return [*MULTI_PART_SUFFIXES, *WILDCARD_BASES, *EXCEPTIONS]


def other_form(rule: str) -> str | None:
    "The unicode form of a rule with an `xn--` label, the `xn--` form of one with a non-ASCII label, else `None`."
    labels = rule.split(".")
    try:
        if any(label.startswith("xn--") for label in labels):
            return ".".join(
                label[4:].encode("ascii").decode("punycode") if label.startswith("xn--") else label for label in labels
            )
        if not rule.isascii():
            return ".".join(label if label.isascii() else "xn--" + label.encode("punycode").decode("ascii") for label in labels)
    except UnicodeError:
        return None
    return None


def measure_hosts(rules: Iterable[str]) -> list[str]:
    "The sorted, distinct `host_shapes` of every rule and of its other IDN form."
    hosts = set()
    for rule in rules:
        hosts.update(host_shapes(rule))
        other = other_form(rule)
        if other is not None:
            hosts.update(host_shapes(other))
    return sorted(hosts)


def measure_rows(hosts: Iterable[str], registrable: Callable[[str], str | None]) -> list[str]:
    "One `host<TAB>registrable` row per host, sorted by host; the second column is empty for `None`."
    return [f"{host}\t{registrable(host) or ''}" for host in sorted(hosts)]


def main_hosts() -> None:
    from courlan.hosts import get_registrable_domain

    hosts = measure_hosts([*courlan_rules(), *read_psl_rules(PSL_RULES)])
    rows = measure_rows(hosts, lambda host: get_registrable_domain(host)[1])
    sys.stdout.write("\n".join(rows) + "\n")
