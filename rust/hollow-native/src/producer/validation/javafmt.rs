// SPDX-License-Identifier: Apache-2.0

//! Java's text forms of the values validators report, so that messages and
//! details read as Java's (Go's `internal/javafmt`).

use std::fmt;

use crate::read::FieldValue;

/// A float written as Java's `Float.toString` writes it.
#[derive(Clone, Copy, Debug)]
pub(super) struct JavaFloat(pub(super) f32);

impl fmt::Display for JavaFloat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&float(
            f64::from(self.0),
            format!("{}", self.0),
            format!("{:e}", self.0),
        ))
    }
}

/// A double written as Java's `Double.toString` writes it.
pub(super) fn double(v: f64) -> String {
    float(v, format!("{v}"), format!("{v:e}"))
}

/// Java's form of a float or double, given its shortest plain and
/// exponent forms.
fn float(v: f64, plain: String, exp: String) -> String {
    if v.is_nan() {
        return "NaN".to_owned();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    if v == 0.0 {
        return if v.is_sign_negative() { "-0.0" } else { "0.0" }.to_owned();
    }
    if (1e-3..1e7).contains(&v.abs()) {
        return if plain.contains('.') {
            plain
        } else {
            plain + ".0"
        };
    }
    let (mantissa, exponent) = exp.split_once('e').unwrap_or((&exp, "0"));
    let mantissa = if mantissa.contains('.') {
        mantissa.to_owned()
    } else {
        format!("{mantissa}.0")
    };
    format!("{mantissa}E{exponent}")
}

/// Java's `String.format("%.Nf", float)`: the float's shortest decimal
/// digits rounded half up to `prec` places.
pub(super) fn fixed(v: f32, prec: usize) -> String {
    if !v.is_finite() {
        return JavaFloat(v).to_string();
    }
    let digits = format!("{}", v.abs());
    let neg = v.is_sign_negative();
    let (int_part, frac) = digits.split_once('.').unwrap_or((&digits, ""));
    let sign = |neg: bool| if neg { "-" } else { "" };
    let dot = if prec > 0 { "." } else { "" };
    if frac.len() <= prec {
        return format!("{}{int_part}{dot}{frac:0<prec$}", sign(neg));
    }
    let mut num: Vec<u8> = format!("{int_part}{}", &frac[..prec]).into_bytes();
    if frac.as_bytes()[prec] >= b'5' {
        let mut i = num.len();
        loop {
            if i == 0 {
                num.insert(0, b'1');
                break;
            }
            i -= 1;
            if num[i] == b'9' {
                num[i] = b'0';
            } else {
                num[i] += 1;
                break;
            }
        }
    }
    let s = String::from_utf8(num).unwrap_or_default();
    let (whole, frac) = s.split_at(s.len() - prec);
    let neg = neg && !s.bytes().all(|b| b == b'0');
    format!("{}{whole}{dot}{frac}", sign(neg))
}

/// A key value as Java's `String.valueOf` writes it; `null` for none.
pub(super) fn value(v: Option<&FieldValue<'_>>) -> String {
    match v {
        None => "null".to_owned(),
        Some(FieldValue::Int(v)) => v.to_string(),
        Some(FieldValue::Long(v)) => v.to_string(),
        Some(FieldValue::Bool(v)) => v.to_string(),
        Some(FieldValue::Float(v)) => JavaFloat(*v).to_string(),
        Some(FieldValue::Double(v)) => double(*v),
        Some(FieldValue::String(s)) => s.to_string(),
        Some(FieldValue::Bytes(b)) => format!("{b:?}"),
        Some(FieldValue::Ref(o)) => o.to_string(),
    }
}

/// A key as Java's `Arrays.toString` writes it.
pub(super) fn key(values: &[Option<FieldValue<'_>>]) -> String {
    let parts: Vec<String> = values.iter().map(|v| value(v.as_ref())).collect();
    format!("[{}]", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_read_as_javas() {
        let cases = [
            (100.0, "100.0"),
            (33.333_332, "33.333332"),
            (0.249_687_9, "0.2496879"),
            (1e7, "1.0E7"),
            (1.5e-5, "1.5E-5"),
            (-0.0, "-0.0"),
        ];
        for (v, want) in cases {
            assert_eq!(JavaFloat(v).to_string(), want);
        }
        assert_eq!(fixed(0.125, 2), "0.13");
        assert_eq!(fixed(33.333_332, 2), "33.33");
        assert_eq!(fixed(99.995, 2), "100.00");
        assert_eq!(fixed(-100.0, 2), "-100.00");
        assert_eq!(fixed(-0.001, 2), "0.00");
        assert_eq!(double(0.5), "0.5");
    }
}
