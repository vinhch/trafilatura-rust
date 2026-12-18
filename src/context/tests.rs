use super::*;
use crate::settings::{Config, Format};

fn options() -> Extractor {
    Extractor::new(
        Config::default(),
        Format::Python,
        false,
        false,
        None,
        false,
        false,
        Default::default(),
        Default::default(),
    )
}

#[test]
fn spend_takes_bytes_until_one_does_not_fit() {
    let budget = BaseBudget::new(10);
    assert!(budget.spend(4));
    // the last byte of the budget is spendable
    assert!(budget.spend(6));
    assert!(!budget.is_exhausted());
    assert!(!budget.spend(1));
    assert!(budget.is_exhausted());
}

#[test]
fn a_failed_spend_fails_every_later_one() {
    let budget = BaseBudget::new(10);
    assert!(!budget.spend(11));
    for added in [0, 1, 10] {
        assert!(!budget.spend(added), "{added}");
    }
}

#[test]
fn renewed_budget_starts_full_whatever_the_old_one_spent() {
    let budget = BaseBudget::new(10);
    assert!(!budget.spend(11));
    let renewed = budget.renewed();
    assert!(renewed.spend(10));
    assert!(budget.is_exhausted());
}

#[test]
fn a_context_without_budget_always_has_room() {
    let call = Call::default();
    let ctx = Ctx::new(Cow::Owned(options()), &call);
    assert!(ctx.spend_base(usize::MAX));
    assert!(!ctx.base_exhausted());
}
