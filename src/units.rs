//! Strict number parsing: plain ASCII digits and exact decimals.

use std::str::FromStr;
use std::time::Duration;

/// A whole number written in plain ASCII digits, e.g. `1488`.
pub(crate) fn natural<T: FromStr>(text: &str) -> Option<T> {
    // Take plain ASCII digits only
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// What to do with fraction digits finer than a nanosecond.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Finer {
    /// Treat them as an error, for what people write.
    Reject,
    /// Drop them, for what tools print.
    Truncate,
}

/// Parses `<digits>[.<digits>]` or `.<digits>` seconds exactly.
pub(crate) fn seconds(text: &str, finer: Finer) -> Option<Duration> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    // Take digits on both sides of the point, with at least one side present
    if (whole.is_empty() && fraction.is_empty()) || !digits(whole) || !digits(fraction) {
        return None;
    }
    // Fit the fraction to nanoseconds as the caller asks
    let fraction = match (fraction.get(..9), finer) {
        (Some(nanos), Finer::Truncate) => nanos,
        (Some(nanos), Finer::Reject) if nanos.len() == fraction.len() => fraction,
        (Some(_), Finer::Reject) => return None,
        (None, _) => fraction,
    };
    // Read a bare fraction as zero whole seconds
    let whole = if whole.is_empty() {
        Some(0)
    } else {
        // Read the whole seconds
        natural(whole)
    }?;
    // Pad the fraction out to nanoseconds
    let nanos = if fraction.is_empty() {
        0
    } else {
        // Scale the digits up to nine places
        format!("{fraction:0<9}").parse().ok()?
    };
    Some(Duration::new(whole, nanos))
}

#[cfg(test)]
mod tests {
    use super::*;

    // A natural reads from plain digits.
    #[test]
    fn naturals_read_plain_digits() {
        let read = natural::<u32>("1488");

        assert_eq!(read, Some(1488));
    }

    // A natural refuses every text beyond plain digits.
    #[test]
    fn naturals_refuse_other_text() {
        // Refuse every text beyond plain digits
        for bad in ["", "+5", "-5", "1.5", " 5", "x"] {
            let read = natural::<u32>(bad);

            assert_eq!(read, None, "{bad:?}");
        }
    }

    // Seconds read exactly from a decimal text, with or without a whole or fractional part.
    #[test]
    fn seconds_are_exact() {
        let cases = [
            ("8.233333", Duration::new(8, 233_333_000)),
            ("12", Duration::from_secs(12)),
            (".5", Duration::from_millis(500)),
            ("5.", Duration::from_secs(5)),
        ];

        // Read each decimal to its exact duration
        for (text, expected) in cases {
            let read = seconds(text, Finer::Reject);

            assert_eq!(read, Some(expected), "{text:?}");
        }
    }

    // Seconds refuse every text beyond a plain decimal.
    #[test]
    fn seconds_refuse_other_text() {
        // Refuse every text beyond a plain decimal
        for bad in ["", ".", "-1.0", "+1", "1.2.3", "1e3", "N/A"] {
            let read = seconds(bad, Finer::Truncate);

            assert_eq!(read, None, "{bad:?}");
        }
    }

    // A fraction finer than nanoseconds is refused when the caller asks to reject it.
    #[test]
    fn finer_than_nanoseconds_is_rejected() {
        let read = seconds("1.0123456789", Finer::Reject);

        assert_eq!(read, None);
    }

    // A fraction finer than nanoseconds is cut to nanoseconds when the caller asks to truncate it.
    #[test]
    fn finer_than_nanoseconds_is_truncated() {
        let read = seconds("1.0123456789", Finer::Truncate);

        assert_eq!(read, Some(Duration::new(1, 12_345_678)));
    }
}
