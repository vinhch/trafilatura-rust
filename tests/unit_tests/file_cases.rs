//! Reader of `FILE_CASES`, the recorded fast-mode oracle outputs of upstream tests whose extraction call takes
//! the default `fast=False` and that `RUN_CASES` does not cover. A sub-phase that ports one of those tests
//! reads its output from this table.
use std::collections::HashSet;

use super::oracle_fast_cases::FILE_CASES;

#[test]
fn file_cases_have_unique_file_and_name() {
    let mut seen = HashSet::new();
    for case in FILE_CASES {
        assert!(
            seen.insert((case.file, case.name)),
            "duplicate file case {} {}",
            case.file,
            case.name
        );
    }
}
