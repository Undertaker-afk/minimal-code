//! Top-N selection with deterministic tie handling.
//!
//! Ranking in reports must be deterministic: when values tie, callers need a stable
//! rule. This module supports value-descending ranking with configurable tie
//! behavior and key-based tie breaking.

use depot_core::{DomainError, DomainResult};
use std::cmp::Ordering;

/// How to handle ties at the N boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TiePolicy {
    /// Keep exactly N items. Ties at the boundary are broken by key ascending,
    /// then by original input order.
    Strict,
    /// Include all items whose rank value ties with the Nth item.
    IncludeTies,
    /// Exclude the entire tied group at the boundary if it would exceed N.
    DropTies,
}

/// A ranked item.
#[derive(Debug, Clone, PartialEq)]
pub struct RankedItem<T> {
    /// 1-based competition rank (1224 style): ties share rank, next rank skips.
    pub rank: usize,
    /// Dense rank (1223 style): ties share rank, next rank increments by one.
    pub dense_rank: usize,
    /// Original input index.
    pub index: usize,
    /// Ranking key.
    pub key: String,
    /// Numeric score used for ranking.
    pub score: f64,
    /// Carried value.
    pub value: T,
}

/// Top-N selector configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopN {
    /// Maximum number of items to select.
    pub n: usize,
    /// Tie behavior at boundary.
    pub tie_policy: TiePolicy,
}

impl TopN {
    /// Creates a strict top-N selector.
    pub fn strict(n: usize) -> Self {
        Self {
            n,
            tie_policy: TiePolicy::Strict,
        }
    }

    /// Creates a selector that includes boundary ties.
    pub fn include_ties(n: usize) -> Self {
        Self {
            n,
            tie_policy: TiePolicy::IncludeTies,
        }
    }

    /// Creates a selector that drops a boundary tied group when it overflows N.
    pub fn drop_ties(n: usize) -> Self {
        Self {
            n,
            tie_policy: TiePolicy::DropTies,
        }
    }

    /// Sets tie policy.
    pub fn with_tie_policy(mut self, tie_policy: TiePolicy) -> Self {
        self.tie_policy = tie_policy;
        self
    }
}

/// Ranks items by descending score.
///
/// Tie ordering is deterministic: score desc, key asc, original index asc.
pub fn rank_desc<T, K, S>(
    items: Vec<T>,
    mut key_fn: K,
    mut score_fn: S,
) -> DomainResult<Vec<RankedItem<T>>>
where
    K: FnMut(&T) -> String,
    S: FnMut(&T) -> f64,
{
    let mut rows = Vec::with_capacity(items.len());
    for (index, value) in items.into_iter().enumerate() {
        let key = key_fn(&value);
        let score = score_fn(&value);
        if !score.is_finite() {
            return Err(DomainError::invalid(
                "topn.score",
                format!("score for key {key:?} must be finite, got {score}"),
            ));
        }
        rows.push((index, key, score, value));
    }

    rows.sort_by(|a, b| match b.2.partial_cmp(&a.2).unwrap_or(Ordering::Equal) {
        Ordering::Equal => match a.1.cmp(&b.1) {
            Ordering::Equal => a.0.cmp(&b.0),
            other => other,
        },
        other => other,
    });

    let mut out = Vec::with_capacity(rows.len());
    let mut last_score: Option<f64> = None;
    let mut competition_rank = 0usize;
    let mut dense_rank = 0usize;
    for (pos, (index, key, score, value)) in rows.into_iter().enumerate() {
        let is_tie = last_score
            .map(|s| scores_equal(s, score))
            .unwrap_or(false);
        if !is_tie {
            competition_rank = pos + 1;
            dense_rank += 1;
            last_score = Some(score);
        }
        out.push(RankedItem {
            rank: competition_rank,
            dense_rank,
            index,
            key,
            score,
            value,
        });
    }
    Ok(out)
}

/// Selects top N ranked items according to policy.
pub fn select_top_n<T>(ranked: Vec<RankedItem<T>>, config: TopN) -> Vec<RankedItem<T>> {
    if config.n == 0 || ranked.is_empty() {
        return Vec::new();
    }
    if ranked.len() <= config.n {
        return ranked;
    }

    match config.tie_policy {
        TiePolicy::Strict => ranked.into_iter().take(config.n).collect(),
        TiePolicy::IncludeTies => {
            let cutoff_score = ranked[config.n - 1].score;
            ranked
                .into_iter()
                .filter(|r| r.score > cutoff_score || scores_equal(r.score, cutoff_score))
                .collect()
        }
        TiePolicy::DropTies => select_top_n_drop_ties(ranked, config.n),
    }
}

/// Selects top N with drop-ties policy using a safe index/slot implementation.
pub fn select_top_n_drop_ties<T>(ranked: Vec<RankedItem<T>>, n: usize) -> Vec<RankedItem<T>> {
    if n == 0 || ranked.is_empty() {
        return Vec::new();
    }
    if ranked.len() <= n {
        return ranked;
    }

    let cutoff = ranked[n - 1].score;
    let mut slots: Vec<Option<RankedItem<T>>> = ranked.into_iter().map(Some).collect();
    let mut selected: Vec<RankedItem<T>> = Vec::with_capacity(n);
    let mut i = 0usize;
    while i < slots.len() {
        let score = match slots[i].as_ref() {
            Some(r) => r.score,
            None => {
                i += 1;
                continue;
            }
        };
        let mut end = i + 1;
        while end < slots.len() {
            let Some(r) = slots[end].as_ref() else {
                break;
            };
            if scores_equal(r.score, score) {
                end += 1;
            } else {
                break;
            }
        }

        let group_len = end - i;
        if selected.len() >= n {
            break;
        }
        if selected.len() + group_len <= n {
            for slot in &mut slots[i..end] {
                if let Some(item) = slot.take() {
                    selected.push(item);
                }
            }
        } else if scores_equal(score, cutoff) {
            break;
        }
        i = end;
    }

    selected
}

/// Safe top-N selection that correctly handles all tie policies.
///
/// This is an alias to [`select_top_n`] kept for API clarity in report code.
pub fn select_top_n_safe<T>(ranked: Vec<RankedItem<T>>, config: TopN) -> Vec<RankedItem<T>> {
    select_top_n(ranked, config)
}

/// Convenience: rank and select top N in one call.
pub fn top_n<T, K, S>(
    items: Vec<T>,
    key_fn: K,
    score_fn: S,
    config: TopN,
) -> DomainResult<Vec<RankedItem<T>>>
where
    K: FnMut(&T) -> String,
    S: FnMut(&T) -> f64,
{
    let ranked = rank_desc(items, key_fn, score_fn)?;
    Ok(select_top_n(ranked, config))
}

/// Convenience: rank and select top N with safe tie handling.
pub fn top_n_safe<T, K, S>(
    items: Vec<T>,
    key_fn: K,
    score_fn: S,
    config: TopN,
) -> DomainResult<Vec<RankedItem<T>>>
where
    K: FnMut(&T) -> String,
    S: FnMut(&T) -> f64,
{
    let ranked = rank_desc(items, key_fn, score_fn)?;
    Ok(select_top_n_safe(ranked, config))
}

fn scores_equal(a: f64, b: f64) -> bool {
    (a - b).abs() <= f64::EPSILON * a.abs().max(b.abs()).max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    struct Item {
        name: String,
        score: f64,
    }

    #[test]
    fn strict_top_n_is_deterministic() {
        let items = vec![
            Item {
                name: "b".into(),
                score: 10.0,
            },
            Item {
                name: "a".into(),
                score: 10.0,
            },
            Item {
                name: "c".into(),
                score: 5.0,
            },
        ];
        let out = top_n_safe(items, |i| i.name.clone(), |i| i.score, TopN::strict(2)).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].key, "a");
        assert_eq!(out[1].key, "b");
    }

    #[test]
    fn include_ties_expands_boundary() {
        let items = vec![
            Item {
                name: "a".into(),
                score: 10.0,
            },
            Item {
                name: "b".into(),
                score: 5.0,
            },
            Item {
                name: "c".into(),
                score: 5.0,
            },
            Item {
                name: "d".into(),
                score: 1.0,
            },
        ];
        let out =
            top_n_safe(items, |i| i.name.clone(), |i| i.score, TopN::include_ties(2)).unwrap();
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn drop_ties_removes_overflow_group() {
        let items = vec![
            Item {
                name: "a".into(),
                score: 10.0,
            },
            Item {
                name: "b".into(),
                score: 5.0,
            },
            Item {
                name: "c".into(),
                score: 5.0,
            },
            Item {
                name: "d".into(),
                score: 1.0,
            },
        ];
        let out = top_n_safe(items, |i| i.name.clone(), |i| i.score, TopN::drop_ties(2)).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].key, "a");
    }
}
