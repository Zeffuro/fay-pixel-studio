pub(crate) enum Value<'a> {
    Text(&'a str),
    Count(u64),
    Amount(f64),
}

impl Value<'_> {
    pub(crate) fn formatted(self, spec: &str, as_string: bool) -> Option<String> {
        if spec.is_empty() || as_string {
            let text = match self {
                Self::Text(s) => s.to_owned(),
                Self::Count(n) => n.to_string(),
                Self::Amount(n) => n.to_string(),
            };
            return if spec.is_empty() {
                Some(text)
            } else {
                Spec::parse(spec, true)?.text(&text)
            };
        }
        let spec = Spec::parse(spec, matches!(self, Self::Text(_)))?;
        match self {
            Self::Text(s) => spec.text(s),
            Self::Count(n) if matches!(spec.kind, Some('f' | 'F' | '%')) => spec.amount(n as f64),
            Self::Count(n) => spec.count(n),
            Self::Amount(n) => spec.amount(n),
        }
    }
}

struct Spec {
    fill: char,
    align: char,
    sign: Option<char>,
    alternate: bool,
    width: usize,
    separator: Option<char>,
    precision: Option<usize>,
    kind: Option<char>,
}

fn take(input: &mut &str, choices: &str) -> Option<char> {
    let mut chars = input.chars();
    let ch = chars.next().filter(|c| choices.contains(*c))?;
    *input = chars.as_str();
    Some(ch)
}

fn number(input: &mut &str, default: Option<usize>) -> Option<usize> {
    let tail = input.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = &input[..input.len() - tail.len()];
    *input = tail;
    if digits.is_empty() {
        return default;
    }
    digits.parse().ok().filter(|&n| n <= 100)
}

impl Spec {
    fn parse(mut input: &str, text: bool) -> Option<Self> {
        if input.chars().nth(10).is_some() || input.contains(['{', '}']) {
            return None;
        }
        let mut chars = input.chars();
        let first = chars.next();
        let fill = if chars.clone().next().is_some_and(|c| "<>=^".contains(c)) {
            input = chars.as_str();
            first
        } else {
            None
        };
        let align = take(&mut input, "<>=^");
        let sign = take(&mut input, "+- ");
        let alternate = take(&mut input, "#").is_some();
        let zero = take(&mut input, "0").is_some();
        let width = number(&mut input, Some(0))?;
        let separator = take(&mut input, ",_");
        let precision = if take(&mut input, ".").is_some() {
            Some(number(&mut input, None)?)
        } else {
            None
        };
        let kind = take(&mut input, "sdboxXfF%");
        if !input.is_empty()
            || text && (align == Some('=') || sign.is_some() || alternate || separator.is_some())
        {
            return None;
        }
        let fill = fill.unwrap_or(if zero { '0' } else { ' ' });
        let align = align.unwrap_or(if text {
            '<'
        } else if zero {
            '='
        } else {
            '>'
        });
        Some(Self {
            fill,
            align,
            sign,
            alternate,
            width,
            separator,
            precision,
            kind,
        })
    }

    fn text(&self, text: &str) -> Option<String> {
        if !matches!(self.kind, None | Some('s')) {
            return None;
        }
        let end = self
            .precision
            .and_then(|n| text.char_indices().nth(n))
            .map_or(text.len(), |(i, _)| i);
        Some(self.pad("", &text[..end]))
    }

    fn count(&self, n: u64) -> Option<String> {
        if self.precision.is_some() {
            return None;
        }
        let (prefix, digits) = match self.kind {
            None | Some('d') => ("", n.to_string()),
            Some('b') => ("0b", format!("{n:b}")),
            Some('o') => ("0o", format!("{n:o}")),
            Some('x') => ("0x", format!("{n:x}")),
            Some('X') => ("0X", format!("{n:X}")),
            _ => return None,
        };
        if !prefix.is_empty() && self.separator == Some(',') {
            return None;
        }
        Some(self.numeric(false, prefix, digits))
    }

    fn amount(&self, n: f64) -> Option<String> {
        let magnitude = n.abs();
        let digits = match self.kind {
            None if self.precision.is_none() && !self.alternate => magnitude.to_string(),
            Some(kind @ ('f' | 'F' | '%')) => {
                let value = if kind == '%' {
                    magnitude * 100.
                } else {
                    magnitude
                };
                let precision = self.precision.unwrap_or(6);
                let mut digits = format!("{value:.precision$}");
                if self.alternate && precision == 0 && value.is_finite() {
                    digits.push('.');
                }
                if kind == '%' {
                    digits.push('%');
                }
                if kind == 'F' {
                    digits.make_ascii_uppercase();
                } else {
                    digits.make_ascii_lowercase();
                }
                digits
            }
            _ => return None,
        };
        Some(self.numeric(n.is_sign_negative(), "", digits))
    }

    fn numeric(&self, negative: bool, base: &str, mut digits: String) -> String {
        let mut prefix = match (negative, self.sign) {
            (true, _) => "-",
            (_, Some('+')) => "+",
            (_, Some(' ')) => " ",
            _ => "",
        }
        .to_owned();
        if self.alternate {
            prefix.push_str(base);
        }
        if let Some(separator) = self.separator {
            let group = if base.is_empty() { 3 } else { 4 };
            let end = digits.find(['.', '%']).unwrap_or(digits.len());
            let (whole, tail) = digits.split_at(end);
            let mut width = 0;
            if self.align == '=' && self.fill == '0' {
                let room = self.width.saturating_sub(prefix.len() + tail.len());
                width = room - room.saturating_sub(1) / (group + 1);
            }
            let mut grouped = format!("{whole:0>width$}");
            for i in (1..grouped.len()).rev().skip(group - 1).step_by(group) {
                grouped.insert(i, separator);
            }
            grouped.push_str(tail);
            digits = grouped;
        }
        self.pad(&prefix, &digits)
    }

    fn pad(&self, prefix: &str, value: &str) -> String {
        let extra = self
            .width
            .saturating_sub(prefix.len() + value.chars().count());
        let left = match self.align {
            '<' => 0,
            '^' => extra / 2,
            _ => extra,
        };
        let fill = self.fill.to_string();
        let before = fill.repeat(left);
        let after = fill.repeat(extra - left);
        if self.align == '=' {
            format!("{prefix}{before}{value}")
        } else {
            format!("{before}{prefix}{value}{after}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Value::*;

    #[test]
    fn text_alignment_and_precision_use_unicode_characters() {
        let name = "Á⚽{icon:goal}";
        assert_eq!(Text(name).formatted("", false).unwrap(), name);
        assert_eq!(
            Text(name).formatted("💙^7.2s", false).unwrap(),
            "💙💙Á⚽💙💙💙"
        );
        assert_eq!(Text(name).formatted(">4.2", false).unwrap(), "  Á⚽");
        assert_eq!(Count(123).formatted("4.2s", true).unwrap(), "12  ");
        assert_eq!(Amount(10.).formatted("", false).unwrap(), "10");
    }

    #[test]
    fn signs_zero_padding_and_grouping_apply_to_numeric_fields() {
        assert_eq!(Count(7).formatted("02d", false).unwrap(), "07");
        assert_eq!(Count(12345).formatted(",d", false).unwrap(), "12,345");
        assert_eq!(Count(255).formatted("#06X", false).unwrap(), "0X00FF");
        assert_eq!(Count(3).formatted(".2f", false).unwrap(), "3.00");
        assert_eq!(
            Amount(1.125).formatted("+08.2f", false).unwrap(),
            "+0001.12"
        );
        assert_eq!(
            Amount(-1234.5).formatted("012,.2f", false).unwrap(),
            "-0,001,234.50"
        );
        assert_eq!(Amount(0.25).formatted("*<6.0%", false).unwrap(), "25%***");
    }

    #[test]
    fn invalid_or_excessive_specs_are_rejected() {
        for bad in [
            "101",
            ".101f",
            "9999999999",
            "00000000001",
            "{<5",
            ".f",
            "5fZ",
        ] {
            assert!(Amount(2.).formatted(bad, false).is_none(), "{bad}");
        }
        for bad in ["=4", "+4", "4d", "4.2f", ",", "#5"] {
            assert!(Text("X").formatted(bad, false).is_none(), "{bad}");
        }
        assert!(Count(2).formatted(".2d", false).is_none());
        assert!(Amount(2.).formatted(".2f", true).is_none());
        assert_eq!(
            Text("X")
                .formatted("💫>100", false)
                .unwrap()
                .chars()
                .count(),
            100
        );
        assert_eq!(Amount(1.).formatted(".100f", false).unwrap().len(), 102);
    }
}
