//! Hard per-session caps on dollars, tokens and turns (PLAN.md §21.9, L20).

use mc_tokens::Usage;

/// Resource a budget limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetKind {
    Usd,
    Tokens,
    Turns,
}

impl BudgetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Usd => "usd",
            Self::Tokens => "tokens",
            Self::Turns => "turns",
        }
    }
}

/// Session caps. `None` = unlimited. Caps are checked before every request and are hard: the runtime stops, the
/// model does not get a vote.
#[derive(Clone, Debug, PartialEq)]
pub struct Budget {
    pub max_usd: Option<f64>,
    /// Input (uncached + cache write + cache read) plus output tokens. Reasoning tokens are part of output.
    pub max_tokens: Option<u64>,
    /// Number of provider requests.
    pub max_turns: Option<u32>,
    /// Fraction of a cap at which a one-shot warning event fires.
    pub warn_fraction: f64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_usd: None,
            max_tokens: None,
            max_turns: None,
            warn_fraction: 0.8,
        }
    }
}

/// Running totals for one session.
#[derive(Clone, Debug, Default)]
pub struct BudgetState {
    /// Requests started.
    pub turns: u32,
    pub usd: f64,
    pub tokens: u64,
    pub usage: Usage,
    /// Largest single-request context seen (ledger `ctx_peak`).
    pub ctx_peak: u32,
    warned: [bool; 3],
}

impl BudgetState {
    /// Adds one request's usage.
    pub fn record(&mut self, usage: &Usage, usd: Option<f64>) {
        self.usage.input = self.usage.input.saturating_add(usage.input);
        self.usage.cache_write = self.usage.cache_write.saturating_add(usage.cache_write);
        self.usage.cache_read = self.usage.cache_read.saturating_add(usage.cache_read);
        self.usage.output = self.usage.output.saturating_add(usage.output);
        self.usage.reasoning = self.usage.reasoning.saturating_add(usage.reasoning);
        self.tokens += usage.total_input() + usage.output as u64;
        self.usd += usd.unwrap_or(0.0);
        self.ctx_peak = self.ctx_peak.max(usage.total_input().min(u32::MAX as u64) as u32);
    }

    /// The first cap that is reached, if any. Checked before issuing a request.
    pub fn exceeded(&self, budget: &Budget) -> Option<BudgetKind> {
        if budget.max_turns.is_some_and(|m| self.turns >= m) {
            return Some(BudgetKind::Turns);
        }
        if budget.max_usd.is_some_and(|m| self.usd >= m) {
            return Some(BudgetKind::Usd);
        }
        if budget.max_tokens.is_some_and(|m| self.tokens >= m) {
            return Some(BudgetKind::Tokens);
        }
        None
    }

    /// Caps that newly crossed the warning fraction (each fires once). Returns `(kind, used, limit)`.
    pub fn warnings(&mut self, budget: &Budget) -> Vec<(BudgetKind, f64, f64)> {
        let mut out = Vec::new();
        let rows = [
            (BudgetKind::Usd, self.usd, budget.max_usd),
            (
                BudgetKind::Tokens,
                self.tokens as f64,
                budget.max_tokens.map(|v| v as f64),
            ),
            (BudgetKind::Turns, self.turns as f64, budget.max_turns.map(|v| v as f64)),
        ];
        for (i, (kind, used, limit)) in rows.into_iter().enumerate() {
            if let Some(limit) = limit
                && !self.warned[i]
                && limit > 0.0
                && used >= limit * budget.warn_fraction
            {
                self.warned[i] = true;
                out.push((kind, used, limit));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(input: u32, output: u32) -> Usage {
        Usage {
            input,
            output,
            ..Usage::default()
        }
    }

    #[test]
    fn caps_trip_at_the_limit() {
        let b = Budget {
            max_turns: Some(2),
            max_tokens: Some(1000),
            max_usd: Some(0.5),
            ..Budget::default()
        };
        let mut s = BudgetState::default();
        assert_eq!(s.exceeded(&b), None);
        s.turns = 2;
        assert_eq!(s.exceeded(&b), Some(BudgetKind::Turns));
        s.turns = 0;
        s.record(&usage(900, 100), Some(0.5));
        assert_eq!(s.exceeded(&b), Some(BudgetKind::Usd));
    }

    #[test]
    fn warning_fires_once() {
        let b = Budget {
            max_tokens: Some(1000),
            ..Budget::default()
        };
        let mut s = BudgetState::default();
        s.record(&usage(700, 50), None);
        assert!(s.warnings(&b).is_empty());
        s.record(&usage(100, 0), None);
        assert_eq!(s.warnings(&b), vec![(BudgetKind::Tokens, 850.0, 1000.0)]);
        assert!(s.warnings(&b).is_empty());
    }

    #[test]
    fn reasoning_is_not_double_counted() {
        let mut s = BudgetState::default();
        s.record(
            &Usage {
                output: 10,
                reasoning: 8,
                ..Usage::default()
            },
            None,
        );
        assert_eq!(s.tokens, 10);
    }
}
