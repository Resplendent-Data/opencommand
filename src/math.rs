//! Zero-dependency on-the-fly math evaluator for OpenCommand.
//!
//! Designed for Spotlight-style instant evaluation on every keystroke:
//! - Standard arithmetic (`+`, `-`, `*`, `/`, `%`, `^`, `**`, unary `-`/`+`, `!`)
//! - Implicit multiplication (`2(3+4)`, `3pi`, `2sqrt(9)`)
//! - Natural percentages (`20% of 150`, `150 + 20%`, `150 - 15%`, `25%`)
//! - Currency passthrough (`$49.99 * 3` -> `$149.97`, `$120 + 15%` -> `$138`)
//! - Number suffixes (`1.5k * 12`, `2.4m / 12`) & commas (`1,250 * 4`)
//! - Radix literals (`0xff`, `0b1010_1100`, `0o755`)
//! - Functions (`sqrt`, `cbrt`, `abs`, `sin`, `cos`, `tan`, `sind`, `cosd`, `tand`,
//!   `asin`, `acos`, `atan`, `ln`, `log`, `log10`, `log2`, `exp`, `floor`, `ceil`,
//!   `round`, `min`, `max`, `avg`, `sum`, `pow`, `hypot`, `deg`, `rad`)
//! - Constants (`pi`/`π`, `tau`/`τ`, `phi`/`φ`, `e`)
//! - Auto-closes trailing unclosed parentheses (`sqrt(144` -> `12`)
//! - Suppresses floating-point dust (`0.1 + 0.2` -> `0.3`)

#[derive(Clone, Debug, PartialEq)]
pub struct MathResult {
    /// Human-friendly formatted value (with thousands separators and optional `$`).
    pub display: String,
    /// Clean raw numeric value suitable for pasting into spreadsheets or code.
    pub raw: String,
    /// Normalized expression echo shown alongside the answer.
    pub expression: String,
    /// Compact contextual detail (e.g., `"0xFF · 0b11111111"`, `"1.25 million"`, `"Currency"`).
    pub detail: String,
    /// Evaluated IEEE-754 double.
    pub value: f64,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number { value: f64, radix: u8, has_suffix: bool },
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Bang,
    LParen,
    RParen,
    Comma,
}

#[derive(Clone, Copy, Debug)]
struct EvalVal {
    value: f64,
    is_percent: bool,
}

impl EvalVal {
    const fn plain(value: f64) -> Self {
        Self { value, is_percent: false }
    }

    const fn percent(fraction: f64) -> Self {
        Self { value: fraction, is_percent: true }
    }
}

/// Evaluates `input` as a math expression if it looks like a calculation.
/// Returns `None` for plain app-search queries, incomplete expressions, or non-finite values.
pub fn evaluate(input: &str) -> Option<MathResult> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return None;
    }

    let (forced, body) = match trimmed.strip_prefix('=') {
        Some(rest) => (true, rest.trim()),
        None => (false, trimmed),
    };
    if body.is_empty() {
        return None;
    }

    let (tokens, meta) = tokenize(body)?;
    if tokens.is_empty() {
        return None;
    }

    // Avoid hijacking single-letter or bare-number app searches (e.g. "e", "1", "2026")
    // unless explicitly prefixed with `=` or carrying a computational signal.
    if !forced && !has_computation_signal(&tokens, &meta) {
        return None;
    }

    let mut parser = Parser { tokens: &tokens, pos: 0 };
    let eval = parser.parse_expr()?;
    if parser.pos != tokens.len() {
        return None;
    }

    let value = clean_float(eval.value);
    if !value.is_finite() {
        return None;
    }

    let (display, raw) = format_number(value, meta.is_currency);
    let expression = prettify_expression(body);
    let detail = build_detail(value, &meta);

    Some(MathResult { display, raw, expression, detail, value })
}

#[derive(Default)]
struct LexMeta {
    is_currency: bool,
    used_non_decimal_radix: Option<u8>,
    used_percent: bool,
    used_operator: bool,
    used_function_or_const: bool,
}

fn has_computation_signal(tokens: &[Token], meta: &LexMeta) -> bool {
    if meta.used_operator || meta.used_non_decimal_radix.is_some() || meta.used_percent {
        return true;
    }
    if tokens.len() == 1 {
        return match &tokens[0] {
            Token::Number { has_suffix: true, .. } => true,
            Token::Ident(name) => matches!(name.as_str(), "pi" | "tau" | "phi"),
            _ => false,
        };
    }
    // Multiple tokens (e.g. `sqrt(9)`, `2pi`, `sqrt 16`, `$40` with parens, etc.)
    meta.used_function_or_const || tokens.iter().any(|t| matches!(t, Token::Number { .. }))
}

fn tokenize(input: &str) -> Option<(Vec<Token>, LexMeta)> {
    let mut tokens = Vec::with_capacity(16);
    let mut meta = LexMeta::default();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        match ch {
            '$' => {
                // Currency sign before a number or opening paren.
                let next = chars.get(i + 1).copied();
                if next.is_some_and(|c| c.is_ascii_digit() || c == '.' || c == '(') {
                    meta.is_currency = true;
                    i += 1;
                } else {
                    return None;
                }
            }
            '+' => {
                tokens.push(Token::Plus);
                meta.used_operator = true;
                i += 1;
            }
            '-' | '−' | '–' => {
                tokens.push(Token::Minus);
                meta.used_operator = true;
                i += 1;
            }
            '*' => {
                if chars.get(i + 1) == Some(&'*') {
                    tokens.push(Token::Caret);
                    i += 2;
                } else {
                    tokens.push(Token::Star);
                    i += 1;
                }
                meta.used_operator = true;
            }
            '×' | '·' => {
                tokens.push(Token::Star);
                meta.used_operator = true;
                i += 1;
            }
            '/' | '÷' => {
                tokens.push(Token::Slash);
                meta.used_operator = true;
                i += 1;
            }
            '%' => {
                tokens.push(Token::Percent);
                meta.used_percent = true;
                i += 1;
            }
            '^' => {
                tokens.push(Token::Caret);
                meta.used_operator = true;
                i += 1;
            }
            '!' => {
                tokens.push(Token::Bang);
                meta.used_operator = true;
                i += 1;
            }
            '(' | '[' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' | ']' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            'π' => {
                tokens.push(Token::Ident("pi".into()));
                meta.used_function_or_const = true;
                i += 1;
            }
            'τ' => {
                tokens.push(Token::Ident("tau".into()));
                meta.used_function_or_const = true;
                i += 1;
            }
            'φ' => {
                tokens.push(Token::Ident("phi".into()));
                meta.used_function_or_const = true;
                i += 1;
            }
            '√' => {
                tokens.push(Token::Ident("sqrt".into()));
                meta.used_function_or_const = true;
                i += 1;
            }
            c if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit())) => {
                let (tok, next_i) = lex_number(&chars, i, &mut meta)?;
                tokens.push(tok);
                i = next_i;
            }
            c if c.is_ascii_alphabetic() => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect::<String>().to_ascii_lowercase();
                if word == "x" && is_infix_position(tokens.last()) {
                    tokens.push(Token::Star);
                    meta.used_operator = true;
                } else if word == "mod" && is_infix_position(tokens.last()) {
                    tokens.push(Token::Percent);
                    meta.used_operator = true;
                } else if word == "of" {
                    tokens.push(Token::Ident(word));
                    meta.used_operator = true;
                } else if is_known_ident(&word) {
                    tokens.push(Token::Ident(word));
                    meta.used_function_or_const = true;
                } else {
                    // Unknown alphabetic word -> likely an app name, not math.
                    return None;
                }
            }
            _ => return None,
        }
    }

    Some((tokens, meta))
}

fn is_infix_position(prev: Option<&Token>) -> bool {
    matches!(prev, Some(Token::Number { .. } | Token::RParen | Token::Bang | Token::Percent | Token::Ident(_)))
}

fn is_known_ident(word: &str) -> bool {
    matches!(
        word,
        "pi" | "tau"
            | "phi"
            | "e"
            | "sqrt"
            | "cbrt"
            | "abs"
            | "sin"
            | "cos"
            | "tan"
            | "sind"
            | "cosd"
            | "tand"
            | "asin"
            | "acos"
            | "atan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "ln"
            | "log"
            | "log10"
            | "log2"
            | "exp"
            | "floor"
            | "ceil"
            | "round"
            | "trunc"
            | "sign"
            | "deg"
            | "rad"
            | "min"
            | "max"
            | "avg"
            | "sum"
            | "pow"
            | "hypot"
            | "clamp"
    )
}

fn lex_number(chars: &[char], start: usize, meta: &mut LexMeta) -> Option<(Token, usize)> {
    let mut i = start;
    // Check 0x / 0b / 0o radix prefixes.
    if chars[i] == '0' && i + 1 < chars.len() {
        let prefix = chars[i + 1].to_ascii_lowercase();
        let radix = match prefix {
            'x' => Some(16u32),
            'b' => Some(2u32),
            'o' => Some(8u32),
            _ => None,
        };
        if let Some(base) = radix {
            i += 2;
            let mut digits = String::new();
            while i < chars.len() {
                let c = chars[i];
                if c == '_' {
                    i += 1;
                    continue;
                }
                if c.is_digit(base) {
                    digits.push(c);
                    i += 1;
                } else {
                    break;
                }
            }
            if digits.is_empty() {
                return None;
            }
            let parsed = u128::from_str_radix(&digits, base).ok()?;
            meta.used_non_decimal_radix = Some(base as u8);
            return Some((
                Token::Number { value: parsed as f64, radix: base as u8, has_suffix: false },
                i,
            ));
        }
    }

    let mut buf = String::new();
    let mut seen_dot = false;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            buf.push(c);
            i += 1;
        } else if c == '_' {
            i += 1;
        } else if c == ',' {
            // Thousands separator only if followed by exactly 3 digits (so `max(1,2)` stays comma).
            if !seen_dot
                && i + 3 < chars.len()
                && chars[i + 1].is_ascii_digit()
                && chars[i + 2].is_ascii_digit()
                && chars[i + 3].is_ascii_digit()
                && !chars.get(i + 4).is_some_and(|n| n.is_ascii_digit())
            {
                i += 1;
            } else {
                break;
            }
        } else if c == '.' && !seen_dot {
            seen_dot = true;
            buf.push('.');
            i += 1;
        } else {
            break;
        }
    }

    // Scientific notation: `1e6`, `2.5e-3`.
    if i < chars.len() && matches!(chars[i], 'e' | 'E') {
        let save = i;
        i += 1;
        let mut exp_buf = String::from('e');
        if i < chars.len() && matches!(chars[i], '+' | '-') {
            exp_buf.push(chars[i]);
            i += 1;
        }
        let digit_start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            exp_buf.push(chars[i]);
            i += 1;
        }
        if i > digit_start {
            buf.push_str(&exp_buf);
        } else {
            // Not scientific notation (e.g. `2e` -> implicit `2 * e`).
            i = save;
        }
    }

    let mut value: f64 = buf.parse().ok()?;
    let mut has_suffix = false;

    // Magnitude suffix (`k`, `m`, `b`) when standalone right after number.
    if i < chars.len() && !chars.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic()) {
        let mult = match chars[i] {
            'k' | 'K' => Some(1e3),
            'm' | 'M' => Some(1e6),
            'b' | 'B' => Some(1e9),
            _ => None,
        };
        if let Some(m) = mult {
            value *= m;
            has_suffix = true;
            i += 1;
        }
    }

    Some((Token::Number { value, radix: 10, has_suffix }, i))
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&'a Token> {
        let tok = self.tokens.get(self.pos)?;
        self.pos += 1;
        Some(tok)
    }

    fn parse_expr(&mut self) -> Option<EvalVal> {
        self.parse_additive()
    }

    fn parse_additive(&mut self) -> Option<EvalVal> {
        let mut left = self.parse_multiplicative()?;
        loop {
            match self.peek() {
                Some(Token::Plus) => {
                    self.next();
                    let right = self.parse_multiplicative()?;
                    let value = if right.is_percent {
                        left.value + left.value * right.value
                    } else {
                        left.value + right.value
                    };
                    left = EvalVal::plain(value);
                }
                Some(Token::Minus) => {
                    self.next();
                    let right = self.parse_multiplicative()?;
                    let value = if right.is_percent {
                        left.value - left.value * right.value
                    } else {
                        left.value - right.value
                    };
                    left = EvalVal::plain(value);
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_multiplicative(&mut self) -> Option<EvalVal> {
        let mut left = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(Token::Star) => {
                    self.next();
                    let right = self.parse_unary()?;
                    left = EvalVal::plain(left.value * right.value);
                }
                Some(Token::Slash) => {
                    self.next();
                    let right = self.parse_unary()?;
                    if right.value == 0.0 {
                        return None;
                    }
                    left = EvalVal::plain(left.value / right.value);
                }
                Some(Token::Percent) if self.starts_primary_at(self.pos + 1) => {
                    // Infix modulo: `17 % 5`
                    self.next();
                    let right = self.parse_unary()?;
                    if right.value == 0.0 {
                        return None;
                    }
                    left = EvalVal::plain(left.value % right.value);
                }
                Some(Token::Ident(word)) if word == "of" && left.is_percent => {
                    // `20% of 150` -> 0.20 * 150
                    self.next();
                    let right = self.parse_unary()?;
                    left = EvalVal::plain(left.value * right.value);
                }
                // Implicit multiplication: `2(3+4)`, `3pi`, `2sqrt(9)`, `(2+3)(4+5)`
                Some(Token::LParen) | Some(Token::Ident(_)) if !matches!(self.peek(), Some(Token::Ident(w)) if w == "of") => {
                    let right = self.parse_power()?;
                    left = EvalVal::plain(left.value * right.value);
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_unary(&mut self) -> Option<EvalVal> {
        match self.peek() {
            Some(Token::Plus) => {
                self.next();
                self.parse_unary()
            }
            Some(Token::Minus) => {
                self.next();
                let v = self.parse_unary()?;
                Some(EvalVal { value: -v.value, is_percent: v.is_percent })
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> Option<EvalVal> {
        let base = self.parse_postfix()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.next();
            let exp = self.parse_unary()?;
            return Some(EvalVal::plain(base.value.powf(exp.value)));
        }
        Some(base)
    }

    fn parse_postfix(&mut self) -> Option<EvalVal> {
        let mut val = self.parse_primary()?;
        loop {
            match self.peek() {
                Some(Token::Bang) => {
                    self.next();
                    val = EvalVal::plain(factorial(val.value)?);
                }
                Some(Token::Percent) if !self.starts_primary_at(self.pos + 1) => {
                    self.next();
                    val = EvalVal::percent(val.value / 100.0);
                }
                _ => break,
            }
        }
        Some(val)
    }

    fn starts_primary_at(&self, index: usize) -> bool {
        match self.tokens.get(index) {
            Some(Token::Number { .. } | Token::LParen | Token::Plus | Token::Minus) => true,
            Some(Token::Ident(w)) => w != "of",
            _ => false,
        }
    }

    fn parse_primary(&mut self) -> Option<EvalVal> {
        match self.next()? {
            Token::Number { value, .. } => Some(EvalVal::plain(*value)),
            Token::LParen => {
                let inner = self.parse_expr()?;
                // Auto-close trailing unclosed parenthesis so `sqrt(144` evaluates on the fly.
                if matches!(self.peek(), Some(Token::RParen)) {
                    self.next();
                } else if self.pos != self.tokens.len() {
                    return None;
                }
                Some(EvalVal::plain(inner.value))
            }
            Token::Ident(name) => {
                if let Some(c) = constant_value(name) {
                    return Some(EvalVal::plain(c));
                }
                let args = if matches!(self.peek(), Some(Token::LParen)) {
                    self.next();
                    let mut list = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            list.push(self.parse_expr()?.value);
                            if matches!(self.peek(), Some(Token::Comma)) {
                                self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    if matches!(self.peek(), Some(Token::RParen)) {
                        self.next();
                    } else if self.pos != self.tokens.len() {
                        return None;
                    }
                    list
                } else {
                    // Bare unary function call: `sqrt 144`, `sin 0`, `log 1000`.
                    vec![self.parse_unary()?.value]
                };
                Some(EvalVal::plain(call_function(name, &args)?))
            }
            _ => None,
        }
    }
}

fn constant_value(name: &str) -> Option<f64> {
    match name {
        "pi" => Some(std::f64::consts::PI),
        "tau" => Some(std::f64::consts::TAU),
        "e" => Some(std::f64::consts::E),
        "phi" => Some((1.0 + 5.0_f64.sqrt()) * 0.5),
        _ => None,
    }
}

fn call_function(name: &str, args: &[f64]) -> Option<f64> {
    let one = || (args.len() == 1).then(|| args[0]);
    let two = || (args.len() == 2).then(|| (args[0], args[1]));
    match name {
        "sqrt" => one().filter(|&x| x >= 0.0).map(f64::sqrt),
        "cbrt" => one().map(f64::cbrt),
        "abs" => one().map(f64::abs),
        "sin" => one().map(f64::sin),
        "cos" => one().map(f64::cos),
        "tan" => one().map(f64::tan),
        "sind" => one().map(|x| x.to_radians().sin()),
        "cosd" => one().map(|x| x.to_radians().cos()),
        "tand" => one().map(|x| x.to_radians().tan()),
        "asin" => one().filter(|&x| (-1.0..=1.0).contains(&x)).map(f64::asin),
        "acos" => one().filter(|&x| (-1.0..=1.0).contains(&x)).map(f64::acos),
        "atan" => one().map(f64::atan),
        "sinh" => one().map(f64::sinh),
        "cosh" => one().map(f64::cosh),
        "tanh" => one().map(f64::tanh),
        "ln" => one().filter(|&x| x > 0.0).map(f64::ln),
        "log" | "log10" => one().filter(|&x| x > 0.0).map(f64::log10),
        "log2" => one().filter(|&x| x > 0.0).map(f64::log2),
        "exp" => one().map(f64::exp),
        "floor" => one().map(f64::floor),
        "ceil" => one().map(f64::ceil),
        "round" => one().map(f64::round),
        "trunc" => one().map(f64::trunc),
        "sign" => one().map(|x| if x == 0.0 { 0.0 } else { x.signum() }),
        "deg" => one().map(f64::to_degrees),
        "rad" => one().map(f64::to_radians),
        "pow" => two().map(|(a, b)| a.powf(b)),
        "hypot" => two().map(|(a, b)| a.hypot(b)),
        "min" if !args.is_empty() => args.iter().copied().reduce(f64::min),
        "max" if !args.is_empty() => args.iter().copied().reduce(f64::max),
        "sum" if !args.is_empty() => Some(args.iter().sum()),
        "avg" if !args.is_empty() => Some(args.iter().sum::<f64>() / args.len() as f64),
        "clamp" if args.len() == 3 && args[1] <= args[2] => Some(args[0].clamp(args[1], args[2])),
        _ => None,
    }
}

fn factorial(n: f64) -> Option<f64> {
    if !n.is_finite() || n < 0.0 || n > 170.0 || n.fract().abs() > 1e-12 {
        return None;
    }
    let k = n.round() as u32;
    let mut acc = 1.0f64;
    for i in 2..=k {
        acc *= f64::from(i);
    }
    Some(acc)
}

/// Removes IEEE-754 representation dust (e.g. `0.1 + 0.2 = 0.30000000000000004` -> `0.3`).
fn clean_float(v: f64) -> f64 {
    if !v.is_finite() {
        return v;
    }
    if v.abs() < 1e-13 {
        return 0.0;
    }
    let rounded = format!("{v:.12e}").parse::<f64>().unwrap_or(v);
    if rounded == 0.0 { 0.0 } else { rounded }
}

fn format_number(value: f64, is_currency: bool) -> (String, String) {
    let abs = value.abs();
    let neg = value.is_sign_negative() && value != 0.0;

    // Scientific notation for very large or tiny non-zero numbers.
    if abs != 0.0 && (abs >= 1e15 || abs < 1e-7) {
        let raw = format!("{value:.8e}");
        let pretty = clean_scientific(&raw);
        let disp = if is_currency {
            if neg { format!("-${}", pretty.trim_start_matches('-')) } else { format!("${pretty}") }
        } else {
            pretty.clone()
        };
        return (disp, pretty);
    }

    if is_currency {
        let fixed = format!("{abs:.2}");
        let raw = if neg { format!("-{fixed}") } else { fixed.clone() };
        let with_commas = add_thousands(&fixed);
        let display = if neg { format!("-${with_commas}") } else { format!("${with_commas}") };
        return (display, raw);
    }

    // Format up to 10 fractional digits, stripping trailing zeroes.
    let raw_abs = if abs.fract() == 0.0 {
        format!("{abs:.0}")
    } else {
        let s = format!("{abs:.10}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        s.to_owned()
    };

    let raw = if neg { format!("-{raw_abs}") } else { raw_abs.clone() };
    let with_commas = add_thousands(&raw_abs);
    let display = if neg { format!("-{with_commas}") } else { with_commas };
    (display, raw)
}

fn clean_scientific(s: &str) -> String {
    let Some((mantissa, exp)) = s.split_once('e') else {
        return s.to_owned();
    };
    let mantissa = if mantissa.contains('.') {
        mantissa.trim_end_matches('0').trim_end_matches('.')
    } else {
        mantissa
    };
    format!("{mantissa}e{exp}")
}

fn add_thousands(unsigned_decimal: &str) -> String {
    let (int_part, frac_part) = match unsigned_decimal.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (unsigned_decimal, None),
    };
    if int_part.len() <= 3 {
        return unsigned_decimal.to_owned();
    }
    let mut out = String::with_capacity(unsigned_decimal.len() + int_part.len() / 3);
    let rem = int_part.len() % 3;
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && idx % 3 == rem {
            out.push(',');
        }
        out.push(ch);
    }
    if let Some(frac) = frac_part {
        out.push('.');
        out.push_str(frac);
    }
    out
}

fn prettify_expression(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    let mut prev_space = false;
    for ch in raw.trim().chars() {
        match ch {
            '*' => out.push('×'),
            '/' => out.push('÷'),
            c if c.is_whitespace() => {
                if !prev_space {
                    out.push(' ');
                }
                prev_space = true;
                continue;
            }
            c => out.push(c),
        }
        prev_space = false;
    }
    out
}

fn build_detail(value: f64, meta: &LexMeta) -> String {
    if meta.is_currency {
        return "Currency".to_owned();
    }
    let abs = value.abs();
    if let Some(radix) = meta.used_non_decimal_radix
        && value >= 0.0
        && value.fract() == 0.0
        && value <= u64::MAX as f64
    {
        let n = value as u64;
        return match radix {
            16 => format!("Base 16 · 0b{n:b}"),
            2 => format!("Base 2 · 0x{n:X}"),
            8 => format!("Base 8 · 0x{n:X}"),
            _ => "Number".to_owned(),
        };
    }
    if (1e12..1e15).contains(&abs) {
        return format!("{:.2} trillion", value / 1e12);
    }
    if (1e9..1e12).contains(&abs) {
        return format!("{:.2} billion", value / 1e9);
    }
    if (1e6..1e9).contains(&abs) {
        return format!("{:.2} million", value / 1e6);
    }
    if meta.used_percent {
        return "Percentage".to_owned();
    }
    if value >= 0.0 && value.fract() == 0.0 && value <= 0xFFFF_FFFFu64 as f64 && value >= 16.0 {
        let n = value as u64;
        return format!("0x{n:X}");
    }
    "Calculator".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_arithmetic_and_precedence() {
        assert_eq!(evaluate("2 + 3 * 4").unwrap().raw, "14");
        assert_eq!(evaluate("(2 + 3) * 4").unwrap().raw, "20");
        assert_eq!(evaluate("2^3^2").unwrap().raw, "512");
        assert_eq!(evaluate("-2^2").unwrap().raw, "-4");
        assert_eq!(evaluate("(-2)^2").unwrap().raw, "4");
        assert_eq!(evaluate("0.1 + 0.2").unwrap().raw, "0.3");
        assert_eq!(evaluate("17 % 5").unwrap().raw, "2");
        assert_eq!(evaluate("5!").unwrap().raw, "120");
    }

    #[test]
    fn percentages_and_currency() {
        assert_eq!(evaluate("20% of 150").unwrap().raw, "30");
        assert_eq!(evaluate("150 + 20%").unwrap().raw, "180");
        assert_eq!(evaluate("150 - 15%").unwrap().raw, "127.5");
        assert_eq!(evaluate("$49.99 * 3").unwrap().display, "$149.97");
        assert_eq!(evaluate("$120 + 15%").unwrap().display, "$138.00");
        assert_eq!(evaluate("1,200 * 1.5").unwrap().display, "1,800");
        assert_eq!(evaluate("1.5k * 12").unwrap().display, "18,000");
    }

    #[test]
    fn functions_constants_and_implicit_mul() {
        assert_eq!(evaluate("sqrt(144)").unwrap().raw, "12");
        assert_eq!(evaluate("sqrt(144").unwrap().raw, "12");
        assert_eq!(evaluate("2(3 + 4)").unwrap().raw, "14");
        assert_eq!(evaluate("log10(1000)").unwrap().raw, "3");
        assert_eq!(evaluate("sind(90)").unwrap().raw, "1");
        assert_eq!(evaluate("max(4, 19, 7)").unwrap().raw, "19");
        assert_eq!(evaluate("0xff").unwrap().raw, "255");
        assert_eq!(evaluate("0b1010 + 6").unwrap().raw, "16");
        assert!(evaluate("pi").unwrap().raw.starts_with("3.14159265"));
    }

    #[test]
    fn avoids_false_positives_on_app_queries() {
        assert!(evaluate("safari").is_none());
        assert!(evaluate("e").is_none());
        assert!(evaluate("1").is_none());
        assert!(evaluate("1password").is_none());
        assert!(evaluate("2026").is_none());
        assert_eq!(evaluate("= 42").unwrap().raw, "42");
    }
}
