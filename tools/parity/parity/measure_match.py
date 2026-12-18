"""Digest agreement between two crate runs, for `parity.measure`.

Imports nothing from `parity.measure`: `python -m parity.measure` loads that file as `__main__`, so an import
back into it would load it a second time.
"""


def _digests(row: dict) -> dict[str, str]:
    return {key: value for key, value in row.items() if key.endswith("_digest")}


def digest_differences(base: dict[str, dict], head: dict[str, dict]) -> list[tuple[str, str, str, str]]:
    "(page, key, base, head) for each digest that differs; a page or key on one side only reads `missing` on that side."
    diffs = []
    for page in sorted(base.keys() | head.keys()):
        if page not in base or page not in head:
            diffs.append((page, "-", "present" if page in base else "missing", "present" if page in head else "missing"))
            continue
        base_digests, head_digests = _digests(base[page]), _digests(head[page])
        for key in sorted(base_digests.keys() | head_digests.keys()):
            base_value, head_value = base_digests.get(key, "missing"), head_digests.get(key, "missing")
            if base_value != head_value:
                diffs.append((page, key, base_value, head_value))
    return diffs


def matching_pages(base_rows: dict[str, dict], head_rows: dict[str, dict], only_key: str | None = None) -> set[str]:
    "The ids present in both row sets whose digest keys all agree (`only_key`: that digest key alone)."
    if only_key is not None:
        base_rows, head_rows = ({page: {only_key: row[only_key]} if only_key in row else {} for page, row in rows.items()} for rows in (base_rows, head_rows))
    return (base_rows.keys() & head_rows.keys()) - {page for page, *_ in digest_differences(base_rows, head_rows)}


def summed_line(label: str, summed: int, common: int) -> str:
    return f"{label}: summed {summed} of {common} common pages; {common - summed} excluded, digest differs"
