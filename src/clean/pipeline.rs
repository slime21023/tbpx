use std::borrow::Cow;

use crate::ir::CleanOutcome;

use super::{NullCleaner, WhitespaceCleaner, WidthCleaner};

/// Trait for cell-level text cleaning operators.
pub trait CellCleaner: Send + Sync {
    fn clean<'a>(&self, input: &'a str) -> CleanOutcome<'a>;
}

/// Lightweight composable sequence of [`CellCleaner`] operators.
///
/// Short-circuits immediately if any stage returns [`CleanOutcome::Nullified`],
/// and preserves [`CleanOutcome::Unchanged`] if no stage modified the input.
#[derive(Default)]
pub struct CleanChain {
    cleaners: Vec<Box<dyn CellCleaner>>,
}

impl CleanChain {
    pub fn new() -> Self {
        Self {
            cleaners: Vec::new(),
        }
    }

    /// Commercial-report default chain:
    /// 1. Strip invisible/control chars & normalize whitespace
    /// 2. Convert full-width ASCII/space to half-width
    /// 3. Detect commercial & CJK null tokens
    pub fn default_commercial() -> Self {
        Self::new()
            .push(WhitespaceCleaner::default())
            .push(WidthCleaner::default())
            .push(NullCleaner::commercial())
    }

    pub fn push<C: CellCleaner + 'static>(mut self, cleaner: C) -> Self {
        self.cleaners.push(Box::new(cleaner));
        self
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.cleaners.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.cleaners.is_empty()
    }
}

impl CellCleaner for CleanChain {
    fn clean<'a>(&self, input: &'a str) -> CleanOutcome<'a> {
        let mut current: Cow<'a, str> = Cow::Borrowed(input);
        let mut modified = false;

        for cleaner in &self.cleaners {
            match current {
                Cow::Borrowed(b) => match cleaner.clean(b) {
                    CleanOutcome::Unchanged(_) => {}
                    CleanOutcome::Cleaned(next) => {
                        modified = true;
                        current = next;
                    }
                    CleanOutcome::Nullified => return CleanOutcome::Nullified,
                },
                Cow::Owned(ref s) => match cleaner.clean(s.as_str()) {
                    CleanOutcome::Unchanged(_) => {}
                    CleanOutcome::Cleaned(next) => {
                        modified = true;
                        current = Cow::Owned(next.into_owned());
                    }
                    CleanOutcome::Nullified => return CleanOutcome::Nullified,
                },
            }
        }

        if modified {
            CleanOutcome::Cleaned(current)
        } else {
            CleanOutcome::Unchanged(input)
        }
    }
}
