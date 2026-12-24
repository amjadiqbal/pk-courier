//! Amounts as integer paisa. No floats.

use core::fmt;

use crate::error::Error;

/// Pakistani rupees stored as whole **paisa** (1 rupee = 100 paisa).
///
/// ```
/// use pk_courier::Paisa;
/// assert_eq!(Paisa::from_rupees(250).as_paisa(), 25_000);
/// assert_eq!(Paisa::parse_decimal("199.5").unwrap(), Paisa::new(19_950));
/// assert_eq!(Paisa::new(19_950).to_string(), "Rs 199.50");
/// ```
#[derive(
    Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct Paisa(u64);

impl Paisa {
    /// Zero.
    pub const ZERO: Paisa = Paisa(0);

    /// An amount in paisa.
    #[must_use]
    pub const fn new(paisa: u64) -> Self {
        Paisa(paisa)
    }

    /// Whole rupees.
    ///
    /// # Panics
    /// If `rupees * 100` overflows `u64`.
    #[must_use]
    pub const fn from_rupees(rupees: u64) -> Self {
        match rupees.checked_mul(100) {
            Some(p) => Paisa(p),
            None => panic!("rupee amount overflows u64 paisa"),
        }
    }

    /// The amount in paisa.
    #[must_use]
    pub const fn as_paisa(self) -> u64 {
        self.0
    }

    /// Whole rupees, rounded down.
    #[must_use]
    pub const fn rupees(self) -> u64 {
        self.0 / 100
    }

    /// `true` when there are no paisa below the rupee.
    #[must_use]
    pub const fn is_whole_rupees(self) -> bool {
        self.0 % 100 == 0
    }

    /// `true` if zero.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// `"1250.00"`.
    #[must_use]
    pub fn to_decimal_string(self) -> String {
        format!("{}.{:02}", self.0 / 100, self.0 % 100)
    }

    /// Parse `"1250"`, `"1250.5"`, `"1,250.50"`, `"Rs. 1,250"`. More than two
    /// decimal places, signs and anything else are refused.
    pub fn parse_decimal(s: &str) -> Result<Paisa, Error> {
        let bad = || Error::Decode(format!("not a rupee amount: {s:?}"));
        let t = s.trim();
        let t = t
            .strip_prefix("Rs.")
            .or_else(|| t.strip_prefix("Rs"))
            .or_else(|| t.strip_prefix("PKR"))
            .unwrap_or(t)
            .trim();
        let t: String = t.chars().filter(|c| *c != ',').collect();
        if t.is_empty() {
            return Err(bad());
        }
        let (whole, frac) = match t.split_once('.') {
            Some((w, f)) => (w, f),
            None => (t.as_str(), ""),
        };
        if whole.is_empty() && frac.is_empty()
            || !whole.bytes().all(|b| b.is_ascii_digit())
            || !frac.bytes().all(|b| b.is_ascii_digit())
            || frac.len() > 2
        {
            return Err(bad());
        }
        let w: u64 = if whole.is_empty() {
            0
        } else {
            whole.parse().map_err(|_| bad())?
        };
        let f: u64 = match frac.len() {
            0 => 0,
            1 => frac.parse::<u64>().map_err(|_| bad())? * 10,
            _ => frac.parse().map_err(|_| bad())?,
        };
        w.checked_mul(100)
            .and_then(|v| v.checked_add(f))
            .map(Paisa)
            .ok_or_else(bad)
    }

    /// Parse a JSON number or string. Integer numbers are rupees; decimal
    /// numbers are read through their exact text, never through `f64` maths.
    #[cfg_attr(not(feature = "http"), allow(dead_code))]
    pub(crate) fn from_json(v: &serde_json::Value) -> Option<Paisa> {
        match v {
            serde_json::Value::Number(n) => Paisa::parse_decimal(&n.to_string()).ok(),
            serde_json::Value::String(s) => Paisa::parse_decimal(s).ok(),
            _ => None,
        }
    }
}

impl fmt::Display for Paisa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rs {}", self.to_decimal_string())
    }
}

impl fmt::Debug for Paisa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Paisa({})", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        assert_eq!(
            Paisa::parse_decimal("1,250").unwrap(),
            Paisa::from_rupees(1250)
        );
        assert_eq!(Paisa::parse_decimal("Rs. 99.5").unwrap(), Paisa::new(9950));
        assert_eq!(Paisa::parse_decimal(".25").unwrap(), Paisa::new(25));
        for bad in ["", "-1", "1.234", "abc", ".", "1e3"] {
            assert!(Paisa::parse_decimal(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn json() {
        assert_eq!(
            Paisa::from_json(&serde_json::json!(150)),
            Some(Paisa::from_rupees(150))
        );
        assert_eq!(
            Paisa::from_json(&serde_json::json!(150.5)),
            Some(Paisa::new(15050))
        );
        assert_eq!(
            Paisa::from_json(&serde_json::json!("2,000")),
            Some(Paisa::from_rupees(2000))
        );
        assert_eq!(Paisa::from_json(&serde_json::json!(null)), None);
    }
}
