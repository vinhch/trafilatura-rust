# Syncing to a new upstream release

The steps that move the port from the pinned upstream release to a newer one. Follow them in order; a
sync runs on one branch and merges once. The pin lives in `Cargo.toml` under `[package.metadata.upstream]`; the module-to-file
map is in `architecture.md`.

The `upstream-watch` workflow (`.github/workflows/upstream-watch.yml`) runs weekly and opens an issue
titled `Upstream release <tag>` when upstream tags a release newer than the pin; start from that issue.
GitHub disables a scheduled workflow after 60 days without repository activity, so check in the Actions
tab that it is enabled.

1. `git -C <checkout> fetch --tags`, then `scripts/upstream.sh` (or `.ps1`). It prints the pin, the
   newest tag, the commits and the files changed under `trafilatura/` and `tests/`.
2. Move the oracle. Update `version` and `commit` in `[package.metadata.upstream]`. Move the
   dependency floors of `tools/parity/pyproject.toml` to upstream's (`dependencies` in its
   `pyproject.toml`), run `uv lock` and rebuild the oracle image once. Read upstream's `settings.cfg`
   diff as well as `settings.py`: defaults such as `MAX_FILE_SIZE`
   live there. A merged upstream switch away from `lxml.html`, or an lxml pin on a libxml2 2.15
   wheel (2.15 makes `source` and `track` void, `docs/gotchas.md`), changes the libxml2 rules this crate follows and
   the fixtures: regenerate the fixtures and rerun the gate. Port `tools/parity` to the new upstream
   API where upstream removed or renamed a name the generators import, and check that
   `scripts/oracle.sh` runs at the new pin before step 3. The oracle comes first because
   `scripts/oracle.sh` and every generator refuse a commit other than the pin.
   A `D-n: ... no longer has ...` exit comes from an oracle rewrite (`apply_deviations`,
   `parity-harness.md`) whose upstream line changed. If upstream fixed the bug, delete the rewrite, its
   row and its `// deviation: D-n` comment; else move the rewrite to the new line.
3. Regenerate the oracle data. Regenerate the parity fixtures from upstream Python at the new tag: run
   `scripts/fixtures.sh --generate --pack` (details in `parity-harness.md`). The new `version` names
   the new archive and directory (`fixtures-<version>.tar.zst`, `.temp/fixtures/<version>`); `git rm`
   the old version's archive in the same change and add the new one. A fixture that changed without a
   matching upstream change is a parser or port difference: fix it, or record it in `deviations.md`.
   After moving the pin, regenerate every generated table that follows the pin or the oracle:
   `gen_xpath_cases`, `gen_html_processing_cases`, `gen_main_extractor_cases`,
   `gen_xml_output_cases`, `gen_output_format_cases`, `gen_extraction_cases`, `gen_metadata_cases`,
   `gen_dedup_cases`, `gen_repeated_output_cases`, `gen_evidence_cases`, `gen_tree_cases`, `gen_encoding_cases` and both
   outputs of `gen_url`, plus `tests/unit_tests/oracle_fast_cases.rs` (its header holds the command;
   `tools/parity/tests/test_oracle_fast_unit.py` fails until it matches the pin). The selector
   generator fails with "token table out of date" until each new token has a
   value in its table. After a `main_extractor.py` change, run the `report()` of
   `gen_main_extractor_cases` and add a case for each line it lists. `gen_decimal` holds the
   Unicode digit data of the oracle image's Python, not upstream's: rerun it when that image's Python
   or its Unicode data changes. The size and digest of `html.entities.html5` recorded in
   `entity_table_matches_python` (`src/pyhtml/tests.rs`) come from that Python too: rerun the snippet in its
   comment when it changes, and when a `web_atoms` bump fails that test, diff the table before
   updating the values. `gen_nfc` and `gen_printable` hold Unicode data of the same Python and follow
   the same trigger; `gen_libxml2_tables` follows the libxml2 version only, so rerun it with the
   libxml2 change of step 2. When every table is regenerated, run `pytest tools/parity/tests`, then
   `scripts/test.sh`. It stops at its first failing step, the nextest run, which is red until the port
   lands: take the work list from that run and run the later steps (doc tests, batch example, stack
   tests, package dry run, `cargo deny`) by hand. The tests that observe a behavior not yet ported
   are red now; record them as the work list.
4. For each commit of the range, find the behavior it changes in the output. Read the upstream diff
   (`scripts/upstream.sh --patch` covers `trafilatura/` and `tests/`), find the Rust code that carries
   that behavior (a `// upstream:` trace comment is a hint to the carrier, not a mapping), and check
   what it gives today on the input the change concerns (`AGENTS.md`, Porting rules): port the change
   only where the crate still has the old output; where it already gives the new output, the test of
   step 5 is the evidence and no code changes; a change with no effect on the output (speed, typing,
   logging, an exception path the crate never takes) is not ported. The commit that ports a change
   names the upstream release or commit in its body. A new upstream
   function is ported only when a public API item reaches it through ported code (`AGENTS.md`,
   Porting rules); a function that loses its last chain from a public API item, because upstream
   dropped a call or the port no longer needs it, is deleted with the functions only it reached and
   with their tests and tables, and with the `deviations.md` rows whose difference goes with them
   (except what `AGENTS.md`, Kept anyway, keeps).
5. Port the upstream tests that observe the behavior, by name, also where step 4 changed no code. A test upstream deleted is deleted
   here, and so is a test of a function that no public API item reaches (except what `AGENTS.md`,
   Kept anyway, keeps).
6. Check the version bumps of upstream's own dependencies in `pyproject.toml` (`htmldate`, `courlan`,
   `charset_normalizer`, `lxml`): a dependency release can change extraction output with no change in
   trafilatura itself. Diff the ported parts of that package too. `courlan.rs` ports the version in
   `tools/parity/uv.lock`, so a new one means diffing `courlan/urlutils.py`, `courlan/hosts.py`, `courlan/filters.py` and
   `courlan/clean.py` between the two versions and rerunning `gen_url`. `src/htmldate/` ports the
   `htmldate` version in `tools/parity/uv.lock` the same way: diff `htmldate/core.py`,
   `htmldate/extractors.py`, `htmldate/validators.py`, `htmldate/utils.py` and `htmldate/settings.py`
   between the two versions, then rerun `gen_htmldate_cases`. A new courlan release changes
   `REGISTRABLE_CASES` and `EXTRACT_DOMAIN_CASES` when rerun. Whether `psl`, whose suffix list is its own
   release's, still agrees with the snapshot of `courlan/_psl_data.py` (D-18 names its date) is not
   something `scripts/test.sh` shows: it passes with a stale D-18 count. Measure it with the ignored test
   `registrable_domain_agrees_with_courlan_on_every_rule`, which returns at once unless
   `COURLAN_MEASURE_DIR` is set; the commands that stage the files and run it are in the docstring of
   `tools/parity/parity/gen_psl_measure.py`. Update `MEASURED_DIFFERENCES` and the count in D-18 to the
   result, and update `psl` in `Cargo.lock` (`cargo update -p psl`) when a newer list closes a
   difference (D-18, `docs/dependencies.md`).
7. Re-check every `deviations.md` row against the new release: a row stays while the difference it
   records exists; upstream may have fixed what a row works around, and the row then goes.
