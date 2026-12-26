//! A decimal number with Foundation `Decimal` semantics: a mantissa below 2^128 (38–39 significant digits) times a
//! power of ten from 10^-128 to 10^127, kept compact (no trailing zeros). Results that need more digits are rounded
//! half away from zero (`.plain`); division truncates the quotient of `mantissa × 10^38 / divisor`, as Foundation's
//! `NSDecimalDivide` does. Exponents above 127 are an overflow (`None`, Foundation's NaN); results below 10^-128 lose
//! digits down to zero.

use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Decimal {
    negative: bool,
    mantissa: u128,
    exponent: i32,
}

const MAX_EXPONENT: i32 = 127;
const MIN_EXPONENT: i32 = -128;
/// Digits of `u128::MAX`.
const MAX_DIGITS: &[u8] = b"340282366920938463463374607431768211455";

/// Decimal digits, most significant first, no leading zeros (empty is zero).
type Digits = Vec<u8>;

fn digits_of(m: u128) -> Digits {
    if m == 0 {
        return Vec::new();
    }
    m.to_string().bytes().map(|b| b - b'0').collect()
}

fn trim(mut d: Digits) -> Digits {
    let lead = d.iter().take_while(|&&x| x == 0).count();
    d.drain(..lead);
    d
}

fn cmp_mag(a: &[u8], b: &[u8]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn add_mag(a: &[u8], b: &[u8]) -> Digits {
    let mut out = Vec::with_capacity(a.len().max(b.len()) + 1);
    let (mut i, mut j, mut carry) = (a.len(), b.len(), 0u8);
    while i > 0 || j > 0 || carry > 0 {
        let x = if i > 0 {
            i -= 1;
            a[i]
        } else {
            0
        };
        let y = if j > 0 {
            j -= 1;
            b[j]
        } else {
            0
        };
        let s = x + y + carry;
        out.push(s % 10);
        carry = s / 10;
    }
    out.reverse();
    trim(out)
}

/// a - b, with a ≥ b.
fn sub_mag(a: &[u8], b: &[u8]) -> Digits {
    let mut out = Vec::with_capacity(a.len());
    let (mut i, mut j, mut borrow) = (a.len(), b.len(), 0i8);
    while i > 0 {
        i -= 1;
        let y = if j > 0 {
            j -= 1;
            b[j] as i8
        } else {
            0
        };
        let mut d = a[i] as i8 - y - borrow;
        borrow = 0;
        if d < 0 {
            d += 10;
            borrow = 1;
        }
        out.push(d as u8);
    }
    out.reverse();
    trim(out)
}

fn mul_mag(a: &[u8], b: &[u8]) -> Digits {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let mut acc = vec![0u32; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate().rev() {
        for (j, &y) in b.iter().enumerate().rev() {
            acc[i + j + 1] += x as u32 * y as u32;
        }
    }
    for k in (1..acc.len()).rev() {
        acc[k - 1] += acc[k] / 10;
        acc[k] %= 10;
    }
    trim(acc.into_iter().map(|x| x as u8).collect())
}

/// Truncating quotient of a / b (b non-zero).
fn div_mag(a: &[u8], b: &[u8]) -> Digits {
    let mut q = Vec::with_capacity(a.len());
    let mut r: Digits = Vec::new();
    for &d in a {
        r.push(d);
        r = trim(r);
        let mut n = 0;
        while cmp_mag(&r, b) != Ordering::Less {
            r = sub_mag(&r, b);
            n += 1;
        }
        q.push(n);
    }
    trim(q)
}

fn shift(d: &[u8], zeros: usize) -> Digits {
    if d.is_empty() {
        return Vec::new();
    }
    let mut v = d.to_vec();
    v.extend(std::iter::repeat_n(0, zeros));
    v
}

impl Decimal {
    pub(crate) const ZERO: Decimal = Decimal {
        negative: false,
        mantissa: 0,
        exponent: 0,
    };

    fn compact(negative: bool, mut mantissa: u128, mut exponent: i32) -> Decimal {
        if mantissa == 0 {
            return Decimal::ZERO;
        }
        while mantissa % 10 == 0 && exponent < MAX_EXPONENT {
            mantissa /= 10;
            exponent += 1;
        }
        Decimal {
            negative,
            mantissa,
            exponent,
        }
    }

    /// Rounds `digits × 10^exponent` to a representable value. None on overflow.
    fn fit(negative: bool, digits: Digits, exponent: i32) -> Option<Decimal> {
        let digits = trim(digits);
        if digits.is_empty() {
            return Some(Decimal::ZERO);
        }
        let len = digits.len();
        let mut k = len.saturating_sub(MAX_DIGITS.len());
        if (exponent as i64 + k as i64) < MIN_EXPONENT as i64 {
            k = (MIN_EXPONENT as i64 - exponent as i64) as usize;
        }
        loop {
            let kept: Digits = if k == 0 {
                digits.clone()
            } else if k > len {
                Vec::new()
            } else {
                let mut kept = digits[..len - k].to_vec();
                if digits[len - k] >= 5 {
                    kept = add_mag(&kept, &[1]);
                }
                kept
            };
            let ascii: Vec<u8> = kept.iter().map(|d| d + b'0').collect();
            if cmp_mag(
                &kept,
                &MAX_DIGITS.iter().map(|d| d - b'0').collect::<Vec<_>>(),
            ) == Ordering::Greater
            {
                k += 1;
                continue;
            }
            let mantissa: u128 = if kept.is_empty() {
                0
            } else {
                std::str::from_utf8(&ascii).ok()?.parse().ok()?
            };
            let mut exponent = exponent as i64 + k as i64;
            let mut mantissa = mantissa;
            if mantissa == 0 {
                return Some(Decimal::ZERO);
            }
            while exponent > MAX_EXPONENT as i64 {
                mantissa = mantissa.checked_mul(10)?;
                exponent -= 1;
            }
            return Some(Decimal::compact(negative, mantissa, exponent as i32));
        }
    }

    /// Parses `[+|-] digits [. digits]` (already validated by `TemplateNumber::parse`).
    pub(crate) fn parse(s: &str) -> Option<Decimal> {
        let (negative, body) = match s.as_bytes().first()? {
            b'-' => (true, &s[1..]),
            b'+' => (false, &s[1..]),
            _ => (false, s),
        };
        let (int, frac) = body.split_once('.').unwrap_or((body, ""));
        let digits: Digits = int.bytes().chain(frac.bytes()).map(|b| b - b'0').collect();
        Decimal::fit(negative, digits, -(frac.len() as i32))
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.mantissa == 0
    }

    fn signed_digits(&self, exponent: i32) -> Digits {
        shift(
            &digits_of(self.mantissa),
            (self.exponent - exponent) as usize,
        )
    }

    pub(crate) fn add(self, other: Decimal) -> Option<Decimal> {
        let e = self.exponent.min(other.exponent);
        let (a, b) = (self.signed_digits(e), other.signed_digits(e));
        if self.negative == other.negative {
            return Decimal::fit(self.negative, add_mag(&a, &b), e);
        }
        match cmp_mag(&a, &b) {
            Ordering::Equal => Some(Decimal::ZERO),
            Ordering::Greater => Decimal::fit(self.negative, sub_mag(&a, &b), e),
            Ordering::Less => Decimal::fit(other.negative, sub_mag(&b, &a), e),
        }
    }

    pub(crate) fn negated(self) -> Decimal {
        if self.is_zero() {
            self
        } else {
            Decimal {
                negative: !self.negative,
                ..self
            }
        }
    }

    pub(crate) fn sub(self, other: Decimal) -> Option<Decimal> {
        self.add(other.negated())
    }

    pub(crate) fn mul(self, other: Decimal) -> Option<Decimal> {
        let d = mul_mag(&digits_of(self.mantissa), &digits_of(other.mantissa));
        Decimal::fit(
            self.negative != other.negative,
            d,
            self.exponent + other.exponent,
        )
    }

    /// None on overflow; the caller rejects a zero divisor first.
    pub(crate) fn div(self, other: Decimal) -> Option<Decimal> {
        if other.is_zero() {
            return None;
        }
        let a = shift(&digits_of(self.mantissa), 38);
        let q = div_mag(&a, &digits_of(other.mantissa));
        Decimal::fit(
            self.negative != other.negative,
            q,
            self.exponent - other.exponent - 38,
        )
    }

    /// `NSDecimalRound(…, scale, .plain)`: half away from zero, at most `places` fraction digits.
    pub(crate) fn rounded(self, places: i32) -> Decimal {
        if self.exponent >= -places {
            return self;
        }
        let k = (-places - self.exponent) as usize;
        let d = digits_of(self.mantissa);
        let kept = if k > d.len() {
            Vec::new()
        } else {
            let mut kept = d[..d.len() - k].to_vec();
            if d[d.len() - k] >= 5 {
                kept = add_mag(&kept, &[1]);
            }
            kept
        };
        Decimal::fit(self.negative, kept, -places).unwrap_or(Decimal::ZERO)
    }

    /// The integer value, if this is a whole number that fits.
    pub(crate) fn to_i64(self) -> Option<i64> {
        if self.exponent < 0 {
            return None;
        }
        let m = i64::try_from(self.mantissa)
            .ok()?
            .checked_mul(10i64.checked_pow(self.exponent as u32)?)?;
        Some(if self.negative { -m } else { m })
    }

    pub(crate) fn is_negative(&self) -> bool {
        self.negative
    }

    /// Integer digits and fraction digits of the absolute value, as plain strings (fraction without trailing zeros).
    pub(crate) fn parts(&self) -> (String, String) {
        let digits = self.mantissa.to_string();
        if self.exponent >= 0 {
            let int = if self.mantissa == 0 {
                "0".to_string()
            } else {
                digits + &"0".repeat(self.exponent as usize)
            };
            return (int, String::new());
        }
        let frac_len = (-self.exponent) as usize;
        if digits.len() > frac_len {
            let (i, f) = digits.split_at(digits.len() - frac_len);
            (i.to_string(), f.to_string())
        } else {
            (
                "0".to_string(),
                "0".repeat(frac_len - digits.len()) + &digits,
            )
        }
    }
}

impl Ord for Decimal {
    fn cmp(&self, other: &Self) -> Ordering {
        let sign = |d: &Decimal| {
            if d.is_zero() {
                0
            } else if d.negative {
                -1
            } else {
                1
            }
        };
        let (sa, sb) = (sign(self), sign(other));
        if sa != sb || sa == 0 {
            return sa.cmp(&sb);
        }
        let e = self.exponent.min(other.exponent);
        let mag = cmp_mag(&self.signed_digits(e), &other.signed_digits(e));
        if sa < 0 { mag.reverse() } else { mag }
    }
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// `Decimal.description`: plain digits, `.` as the decimal point, no exponent notation.
impl std::fmt::Display for Decimal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (int, frac) = self.parts();
        if self.negative && !self.is_zero() {
            f.write_str("-")?;
        }
        f.write_str(&int)?;
        if !frac.is_empty() {
            write!(f, ".{frac}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        Decimal::parse(s).unwrap()
    }

    #[test]
    fn arithmetic_matches_foundation() {
        assert_eq!(d("0.1").add(d("0.2")).unwrap().to_string(), "0.3");
        assert_eq!(d("1").div(d("8")).unwrap().to_string(), "0.125");
        assert_eq!(
            d("1").div(d("3")).unwrap().to_string(),
            format!("0.{}", "3".repeat(38))
        );
        assert_eq!(
            d("2")
                .mul(d("0.5"))
                .unwrap()
                .mul(d("3"))
                .unwrap()
                .to_string(),
            "3"
        );
        assert_eq!(d("1").sub(d("3")).unwrap().to_string(), "-2");
        assert_eq!(d("-0").to_string(), "0");
        assert_eq!(d(".5").to_string(), "0.5");
        assert_eq!(d("1.50").to_string(), "1.5");
        assert_eq!(d("2.675").rounded(2).to_string(), "2.68");
        assert_eq!(d("-2.5").rounded(0).to_string(), "-3");
        assert_eq!(d("-0.4").rounded(0).to_string(), "0");
        assert!(d("1.0") == d("1"));
        assert!(d("-1") < d("0.5") && d("10") > d("9") && d("-2") < d("-1"));
        let huge = d(&"9".repeat(38));
        assert!(
            huge.mul(huge)
                .and_then(|x| x.mul(huge))
                .and_then(|x| x.mul(huge))
                .and_then(|x| x.mul(huge))
                .is_none()
        );
        assert_eq!(d("100").to_i64(), Some(100));
        assert_eq!(d("1.5").to_i64(), None);
        // More digits than fit are rounded to 39 (below 2^128) or 38.
        let big = d(&"9".repeat(38)).add(d("0.5")).unwrap();
        assert_eq!(big.to_string(), format!("1{}", "0".repeat(38)));
    }
}
