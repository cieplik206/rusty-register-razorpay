//! Amounts in paise, the unit Razorpay counts rupees in.

use laravel::numeric::Decimal;

/// Razorpay takes payments in rupees only, here.
pub const CURRENCY: &str = "INR";

/// The smallest payment Razorpay takes, ₹1.00.
pub const MINIMUM_AMOUNT: i64 = 100;

/// An amount in paise, rounded half up from the four decimals the core keeps. `None` for a
/// negative amount or one too large to count.
pub fn minor_units(amount: &Decimal) -> Option<i64> {
    let text = amount.with_scale(4).to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, "0000"));

    if whole.starts_with('-') {
        return None;
    }

    let whole: i64 = whole.parse().ok()?;
    let digits: Vec<i64> = fraction
        .chars()
        .map(|digit| digit.to_digit(10).map(i64::from))
        .collect::<Option<_>>()?;
    let paise = digits.first().copied().unwrap_or(0) * 10 + digits.get(1).copied().unwrap_or(0);
    let round_up = i64::from(digits.get(2).copied().unwrap_or(0) >= 5);

    whole.checked_mul(100)?.checked_add(paise + round_up)
}

/// `₹1,169.10`, from paise, grouped as Indian rupees are written.
pub fn amount_text(amount: i64) -> String {
    let rupees = (amount / 100).to_string();
    let paise = amount % 100;

    let grouped = if rupees.len() <= 3 {
        rupees
    } else {
        let (head, last_three) = rupees.split_at(rupees.len() - 3);
        let mut groups: Vec<String> = head
            .as_bytes()
            .rchunks(2)
            .rev()
            .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
            .collect();
        groups.push(last_three.to_owned());
        groups.join(",")
    };

    format!("₹{grouped}.{paise:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    #[test]
    fn counts_paise_exactly_and_rounds_half_up() {
        assert_eq!(minor_units(&decimal("19.99")), Some(1999));
        assert_eq!(minor_units(&decimal("156.45")), Some(15645));
        assert_eq!(minor_units(&decimal("1169.1")), Some(116_910));
        assert_eq!(minor_units(&decimal("250.0000")), Some(25_000));
        assert_eq!(minor_units(&decimal("0.01")), Some(1));
        assert_eq!(minor_units(&decimal("19.9949")), Some(1999));
        assert_eq!(minor_units(&decimal("19.9950")), Some(2000));
        assert_eq!(minor_units(&decimal("-1.00")), None);
    }

    #[test]
    fn writes_rupees_with_indian_grouping() {
        assert_eq!(amount_text(1999), "₹19.99");
        assert_eq!(amount_text(116_910), "₹1,169.10");
        assert_eq!(amount_text(12_345_678_900), "₹12,34,56,789.00");
        assert_eq!(amount_text(100), "₹1.00");
    }
}
