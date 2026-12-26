//! Exact decimal USD arithmetic using integer nano-dollars (`i128`).
//!
//! Binary floating-point math is never used for price or spend-cap comparisons.

use crate::error::{Result, SparkRayError};
use crate::types::{QuoteCheck, TaskQuote};

const NANOS_PER_USD: i128 = 1_000_000_000;

/// Parse a plain decimal USD string (up to 9 fractional digits) into integer nano-dollars.
///
/// Rejects empty strings, scientific notation, more than 9 fractional digits, and non-ASCII digits.
pub fn parse_usd_nanos(input: &str) -> Option<i128> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (negative, unsigned) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (false, rest)
    } else {
        (false, trimmed)
    };

    if unsigned.is_empty() {
        return None;
    }

    let mut parts = unsigned.split('.');
    let whole_str = parts.next()?;
    let frac_str = parts.next();
    if parts.next().is_some() {
        return None;
    }

    if whole_str.is_empty() || !whole_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let whole: i128 = whole_str.parse().ok()?;
    let frac: i128 = match frac_str {
        None => 0,
        Some(f) => {
            if f.is_empty() || f.len() > 9 || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let scale = 10_i128.pow((9 - f.len()) as u32);
            f.parse::<i128>().ok()?.checked_mul(scale)?
        }
    };

    let total = whole.checked_mul(NANOS_PER_USD)?.checked_add(frac)?;
    if negative {
        total.checked_neg()
    } else {
        Some(total)
    }
}

/// Validate a [`TaskQuote`] and enforce an optional positive `max_cost_usd` ceiling.
///
/// Fails closed if `amount_usd` (falling back to `amount`) is missing, malformed, zero, or non-USD.
pub fn evaluate_quote(quote: &TaskQuote, max_cost_usd: Option<&str>) -> Result<QuoteCheck> {
    let ceiling = match max_cost_usd {
        None => None,
        Some(raw) => {
            let trimmed = raw.trim();
            let nanos = parse_usd_nanos(trimmed).filter(|&v| v > 0).ok_or_else(|| {
                SparkRayError::InvalidConfig(
                    "max_cost_usd must be a positive decimal USD amount with at most 9 fractional digits".to_string(),
                )
            })?;
            Some((trimmed.to_string(), nanos))
        }
    };

    if let Some(currency) = quote.currency.as_deref() {
        if currency != "USD" {
            return Err(SparkRayError::QuoteUnusable(format!(
                "unsupported currency: {currency}"
            )));
        }
    }

    let raw_amount = quote
        .amount_usd
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| quote.amount.as_deref().filter(|s| !s.is_empty()))
        .ok_or_else(|| SparkRayError::QuoteUnusable("quote omitted amountUsd".to_string()))?;

    let amount_nanos = parse_usd_nanos(raw_amount).ok_or_else(|| {
        SparkRayError::QuoteUnusable(format!("malformed quote amount: {raw_amount}"))
    })?;
    if amount_nanos <= 0 {
        return Err(SparkRayError::QuoteUnusable(
            "quote amount must be positive".to_string(),
        ));
    }

    let mut worst_case_usd = raw_amount.to_string();
    let mut worst_case_nanos = amount_nanos;
    if let Some(max_raw) = quote.max_amount_usd.as_deref() {
        if let Some(max_nanos) = parse_usd_nanos(max_raw) {
            if max_nanos > worst_case_nanos {
                worst_case_nanos = max_nanos;
                worst_case_usd = max_raw.to_string();
            }
        }
    }

    if let Some((max_usd, max_nanos)) = ceiling {
        if worst_case_nanos > max_nanos {
            return Err(SparkRayError::BudgetExceeded {
                quoted_usd: worst_case_usd,
                max_usd,
            });
        }
    }

    Ok(QuoteCheck {
        amount_usd: raw_amount.to_string(),
        worst_case_usd,
        amount_nanos,
        worst_case_nanos,
    })
}
