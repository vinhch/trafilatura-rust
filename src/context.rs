//! The per-call context every ported function takes where upstream passes `options`.

use std::borrow::Cow;
use std::cell::Cell;

use crate::cancel::Call;
use crate::settings::Extractor;

/// The bytes the document base may add to link and image targets in one conversion pass, which is
/// the length of the input. A pass spends from it as it resolves targets; once a target does not
/// fit, that target and every later one of the pass stay as they are without a base. It lives on
/// the stack of one pass and is never shared across threads.
#[derive(Debug)]
pub(crate) struct BaseBudget {
    limit: usize,
    left: Cell<usize>,
}

impl BaseBudget {
    /// `left` value of a budget that a target did not fit in: `spend` fails from then on.
    const EXHAUSTED: usize = usize::MAX;

    /// A fresh budget of `limit` bytes.
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            left: Cell::new(limit.min(Self::EXHAUSTED - 1)),
        }
    }

    /// A fresh budget of the same size, for the next pass.
    pub(crate) fn renewed(&self) -> Self {
        Self::new(self.limit)
    }

    /// Whether a target did not fit, so that no later target of the pass is resolved.
    pub(crate) fn is_exhausted(&self) -> bool {
        self.left.get() == Self::EXHAUSTED
    }

    /// Takes `added` bytes from the budget. Returns `false`, and fails every later call, when
    /// `added` is more than what is left.
    pub(crate) fn spend(&self, added: usize) -> bool {
        let left = self.left.get();
        match left.checked_sub(added).filter(|_| left != Self::EXHAUSTED) {
            Some(rest) => {
                self.left.set(rest);
                true
            }
            None => {
                self.left.set(Self::EXHAUSTED);
                false
            }
        }
    }
}

/// The options of one extraction and the `Call` that can stop it. Where upstream copies and edits
/// its options (`r_options = copy(options)`), the port clones the `Extractor` into `Cow::Owned` and
/// builds a new `Ctx` around the same `Call`. A `Ctx` belongs to one pass and is
/// not shared across threads.
#[derive(Clone, Debug)]
pub struct Ctx<'a> {
    /// The options of this call.
    pub options: Cow<'a, Extractor>,
    /// Cancellation and deadline of this call.
    pub call: &'a Call<'a>,
    /// What the document base may still add to targets in this pass; `None` leaves it unbounded
    /// (a context built outside a pass, in tests).
    pub(crate) base_budget: Option<&'a BaseBudget>,
}

impl<'a> Ctx<'a> {
    /// A context with no base budget.
    pub fn new(options: Cow<'a, Extractor>, call: &'a Call<'a>) -> Self {
        Self {
            options,
            call,
            base_budget: None,
        }
    }

    /// A context whose targets are charged to `budget`.
    pub(crate) fn with_budget(
        options: Cow<'a, Extractor>,
        call: &'a Call<'a>,
        budget: &'a BaseBudget,
    ) -> Self {
        Self::with_optional_budget(options, call, Some(budget))
    }

    /// A context whose targets are charged to `budget`, or to none when it is `None`; for a pass that
    /// renews the budget of the pass it follows.
    pub(crate) fn with_optional_budget(
        options: Cow<'a, Extractor>,
        call: &'a Call<'a>,
        budget: Option<&'a BaseBudget>,
    ) -> Self {
        Self {
            options,
            call,
            base_budget: budget,
        }
    }

    /// Whether the pass's base budget has failed once, so that resolving a target is wasted work.
    pub(crate) fn base_exhausted(&self) -> bool {
        self.base_budget.is_some_and(BaseBudget::is_exhausted)
    }

    /// Charges `added` bytes of a resolved target; `true` when there is no budget or it covers them.
    pub(crate) fn spend_base(&self, added: usize) -> bool {
        self.base_budget.is_none_or(|budget| budget.spend(added))
    }
}

#[cfg(test)]
mod tests;
