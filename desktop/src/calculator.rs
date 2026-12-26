/// Safe, zero-panic integer/decimal calculator engine for Bari Biz! Kassa.
#[derive(Debug, Clone)]
pub struct CalcEngine {
    pub display: String,
    pub expression: String,
    accumulator: Option<f64>,
    pending_op: Option<char>,
    reset_on_digit: bool,
}

impl Default for CalcEngine {
    fn default() -> Self {
        Self {
            display: "0".to_string(),
            expression: String::new(),
            accumulator: None,
            pending_op: None,
            reset_on_digit: false,
        }
    }
}

impl CalcEngine {
    pub fn press(&mut self, key: &str) {
        match key {
            "C" => {
                *self = Self::default();
            }
            "BS" => {
                if self.reset_on_digit {
                    self.display = "0".to_string();
                    self.reset_on_digit = false;
                } else if self.display.len() <= 1 || self.display == "Xato" {
                    self.display = "0".to_string();
                } else {
                    self.display.pop();
                    if self.display.is_empty() || self.display == "-" {
                        self.display = "0".to_string();
                    }
                }
            }
            "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                if self.reset_on_digit || self.display == "0" || self.display == "Xato" {
                    self.display = key.to_string();
                    self.reset_on_digit = false;
                } else if self.display.len() < 15 {
                    self.display.push_str(key);
                }
            }
            "000" => {
                if self.reset_on_digit || self.display == "0" || self.display == "Xato" {
                    self.display = "0".to_string();
                    self.reset_on_digit = false;
                } else if self.display.len() <= 12 {
                    self.display.push_str("000");
                }
            }
            "." => {
                if self.reset_on_digit || self.display == "Xato" {
                    self.display = "0.".to_string();
                    self.reset_on_digit = false;
                } else if !self.display.contains('.') && self.display.len() < 14 {
                    self.display.push('.');
                }
            }
            "%" => {
                if let Ok(cur) = self.display.parse::<f64>() {
                    let val = if let Some(acc) = self.accumulator {
                        acc * (cur / 100.0)
                    } else {
                        cur / 100.0
                    };
                    self.display = format_number(val);
                    self.reset_on_digit = true;
                }
            }
            "+" | "-" | "*" | "/" => {
                let op = key.chars().next().unwrap_or('+');
                let cur = self.display.parse::<f64>().unwrap_or(0.0);
                if let (Some(acc), Some(prev_op)) = (self.accumulator, self.pending_op) {
                    if !self.reset_on_digit {
                        match apply_op(acc, cur, prev_op) {
                            Some(res) => {
                                self.accumulator = Some(res);
                                self.display = format_number(res);
                            }
                            None => {
                                self.display = "Xato".to_string();
                                self.expression.clear();
                                self.accumulator = None;
                                self.pending_op = None;
                                self.reset_on_digit = true;
                                return;
                            }
                        }
                    }
                } else {
                    self.accumulator = Some(cur);
                }
                self.pending_op = Some(op);
                self.expression = format!(
                    "{} {}",
                    format_number(self.accumulator.unwrap_or(cur)),
                    op_symbol(op)
                );
                self.reset_on_digit = true;
            }
            "=" => {
                if let (Some(acc), Some(op)) = (self.accumulator, self.pending_op) {
                    let cur = self.display.parse::<f64>().unwrap_or(0.0);
                    let lhs = format_number(acc);
                    let rhs = format_number(cur);
                    match apply_op(acc, cur, op) {
                        Some(res) => {
                            self.expression = format!("{lhs} {} {rhs} =", op_symbol(op));
                            self.display = format_number(res);
                        }
                        None => {
                            self.expression = format!("{lhs} {} {rhs}", op_symbol(op));
                            self.display = "Xato".to_string();
                        }
                    }
                    self.accumulator = None;
                    self.pending_op = None;
                    self.reset_on_digit = true;
                }
            }
            _ => {}
        }
    }

    pub fn integer_result(&self) -> i64 {
        self.display
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.round().max(0.0) as i64)
            .unwrap_or(0)
    }

    pub fn formatted_display(&self) -> String {
        if self.display == "Xato" {
            return self.display.clone();
        }
        if let Some((int_part, frac_part)) = self.display.split_once('.') {
            format!("{}.{}", group_thousands(int_part), frac_part)
        } else {
            group_thousands(&self.display)
        }
    }
}

fn op_symbol(op: char) -> &'static str {
    match op {
        '*' => "×",
        '/' => "÷",
        '-' => "−",
        _ => "+",
    }
}

fn apply_op(a: f64, b: f64, op: char) -> Option<f64> {
    let res = match op {
        '+' => a + b,
        '-' => a - b,
        '*' => a * b,
        '/' => {
            if b.abs() < f64::EPSILON {
                return None;
            }
            a / b
        }
        _ => b,
    };
    if res.is_finite() && res.abs() <= 1e14 {
        Some(res)
    } else {
        None
    }
}

fn format_number(v: f64) -> String {
    if !v.is_finite() || v.abs() > 1e14 {
        return "Xato".to_string();
    }
    let rounded = (v * 100.0).round() / 100.0;
    if (rounded.fract()).abs() < 1e-9 {
        format!("{}", rounded as i64)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn group_thousands(raw: &str) -> String {
    let neg = raw.starts_with('-');
    let digits = if neg { &raw[1..] } else { raw };
    let mut out = String::with_capacity(raw.len() + raw.len() / 3 + 1);
    if neg {
        out.push('-');
    }
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_calculator_operations_and_uzs_000() {
        let mut calc = CalcEngine::default();
        calc.press("1");
        calc.press("2");
        calc.press("000");
        calc.press("*");
        calc.press("3");
        calc.press("=");
        assert_eq!(calc.integer_result(), 36_000);
        assert_eq!(calc.formatted_display(), "36 000");

        // Division by zero never panics
        calc.press("/");
        calc.press("0");
        calc.press("=");
        assert_eq!(calc.display, "Xato");
        assert_eq!(calc.integer_result(), 0);

        // Huge overflow produces "Xato" instead of saturating to i64::MAX
        calc.press("C");
        for ch in ["9", "9", "9", "9", "9", "9", "9", "9", "9", "9"] {
            calc.press(ch);
        }
        calc.press("*");
        for ch in ["9", "9", "9", "9", "9", "9", "9", "9", "9", "9"] {
            calc.press(ch);
        }
        calc.press("=");
        assert_eq!(calc.display, "Xato");
        assert_eq!(calc.integer_result(), 0);
    }
}
