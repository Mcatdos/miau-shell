//! Sums in the search box of the launcher.

/// The result of `text`, if it is an operation and not just a number or the name of an application.
pub fn answer(text: &str) -> Option<String> {
    let clean = text.trim().trim_start_matches('=').trim_end_matches('=');
    if !clean.contains(|c: char| c.is_ascii_digit() || c == 'π') {
        return None;
    }
    let rest = tokens(clean)?;
    // A sign in front of a number is not an operation
    let signed = usize::from(rest.first() == Some(&Token::Op('-')));
    let operates = rest[signed..].iter().any(|t| matches!(t, Token::Op(_)) || *t == Token::Word("de".into()));
    if !operates && !clean.contains('π') {
        return None;
    }
    let mut p = Parser { rest, at: 0 };
    let value = p.sum()?;
    (p.at == p.rest.len() && value.is_finite()).then(|| show(value))
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Op(char),
    Word(String),
}

fn tokens(text: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c.is_ascii_digit() || c == '.' || c == ',' {
            let mut n = String::new();
            while let Some(&d) = chars.peek().filter(|d| d.is_ascii_digit() || matches!(d, '.' | ',')) {
                n.push(d);
                chars.next();
            }
            out.push(Token::Number(number(&n)?));
        } else if c.is_alphabetic() {
            let mut w = String::new();
            while let Some(&d) = chars.peek().filter(|d| d.is_alphabetic()) {
                w.extend(d.to_lowercase());
                chars.next();
            }
            // "3x4"
            out.push(if w == "x" { Token::Op('*') } else { Token::Word(w) });
        } else {
            chars.next();
            out.push(Token::Op(match c {
                '×' | '·' => '*',
                '÷' => '/',
                '−' => '-',
                '+' | '-' | '*' | '/' | '^' | '%' | '(' | ')' | '√' => c,
                _ => return None,
            }));
        }
    }
    Some(out)
}

/// In Mexico the point is for decimals and the comma for thousands; a lonely comma that does not leave
/// three digits behind can only be for decimals.
fn number(text: &str) -> Option<f64> {
    let commas = text.matches(',').count();
    let decimal = commas == 1 && !text.contains('.') && text.split(',').nth(1).is_some_and(|d| d.len() != 3);
    let clean = if decimal { text.replace(',', ".") } else { text.replace(',', "") };
    clean.parse().ok()
}

struct Parser {
    rest: Vec<Token>,
    at: usize,
}

impl Parser {
    fn take(&mut self, op: char) -> bool {
        let found = self.rest.get(self.at) == Some(&Token::Op(op));
        self.at += usize::from(found);
        found
    }

    fn sum(&mut self) -> Option<f64> {
        let mut total = self.product()?.0;
        loop {
            let sign = if self.take('+') {
                1.0
            } else if self.take('-') {
                -1.0
            } else {
                return Some(total);
            };
            // 200 + 16% is 232, like in any calculator
            let (value, percent) = self.product()?;
            total += sign * if percent { total * value } else { value };
        }
    }

    /// Says too whether it was only a percentage.
    fn product(&mut self) -> Option<(f64, bool)> {
        let (mut total, mut percent) = self.power()?;
        loop {
            let of = self.rest.get(self.at) == Some(&Token::Word("de".into()));
            if self.take('*') || of {
                self.at += usize::from(of);
                total *= self.power()?.0;
            } else if self.take('/') {
                total /= self.power()?.0;
            } else if matches!(self.rest.get(self.at), Some(Token::Op('(' | '√') | Token::Word(_))) {
                // 2(3+4), 2π
                total *= self.power()?.0;
            } else {
                return Some((total, percent));
            }
            percent = false;
        }
    }

    fn power(&mut self) -> Option<(f64, bool)> {
        if self.take('-') {
            let (v, p) = self.power()?;
            return Some((-v, p));
        }
        let mut base = self.atom()?;
        if self.take('^') {
            base = base.powf(self.power()?.0);
        }
        let percent = self.take('%');
        Some((if percent { base / 100.0 } else { base }, percent))
    }

    fn atom(&mut self) -> Option<f64> {
        let token = self.rest.get(self.at)?.clone();
        self.at += 1;
        match token {
            Token::Number(n) => Some(n),
            Token::Op('(') => {
                let v = self.sum()?;
                self.take(')');
                Some(v)
            }
            Token::Op('√') => self.atom().map(f64::sqrt),
            Token::Word(w) => match w.as_str() {
                "pi" | "π" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                // Angles in degrees
                "raiz" | "raíz" | "sqrt" => self.atom().map(f64::sqrt),
                "sen" | "sin" => self.atom().map(|v| v.to_radians().sin()),
                "cos" => self.atom().map(|v| v.to_radians().cos()),
                "tan" => self.atom().map(|v| v.to_radians().tan()),
                "log" => self.atom().map(f64::log10),
                "ln" => self.atom().map(f64::ln),
                _ => None,
            },
            Token::Op(_) => None,
        }
    }
}

/// Without the noise of the last decimals, and with commas between the thousands.
fn show(v: f64) -> String {
    if v != 0.0 && (v.abs() >= 1e15 || v.abs() < 1e-9) {
        return format!("{v:e}");
    }
    let digits = 10usize.saturating_sub(v.abs().max(1.0).log10() as usize);
    let text = format!("{v:.digits$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    let (sign, text) = text.strip_prefix('-').map_or(("", text), |t| ("-", t));
    let (whole, rest) = text.find('.').map_or((text, ""), |i| text.split_at(i));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if out == "0" && rest.is_empty() {
        return out;
    }
    format!("{sign}{out}{rest}")
}

#[cfg(test)]
mod tests {
    use super::answer;

    #[test]
    fn operations() {
        for (text, result) in [
            ("2+3*4", "14"),
            ("(2+3)*4 =", "20"),
            ("0.1+0.2", "0.3"),
            ("1/3", "0.3333333333"),
            ("2^3^2", "512"),
            ("-3^2+1", "-8"),
            ("1500*1.16", "1,740"),
            ("1,500 + 2", "1,502"),
            ("2,5*2", "5"),
            ("16% de 350", "56"),
            ("200+16%", "232"),
            ("80 x 3", "240"),
            ("√144+1", "13"),
            ("sen(30)*2", "1"),
            ("2π", "6.2831853072"),
            ("12-5", "7"),
            ("10-10", "0"),
            ("2(3+4)", "14"),
            ("123456789*1000", "123,456,789,000"),
        ] {
            assert_eq!(answer(text).as_deref(), Some(result), "{text}");
        }
    }

    #[test]
    fn what_is_not_an_operation() {
        for text in ["", "42", "-5", "firefox", "c++", "g++ 13", "7-zip", "2048", "1/0", "3+", "gta 5", "obs-studio 3"] {
            assert_eq!(answer(text), None, "{text}");
        }
    }
}
