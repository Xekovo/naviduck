//! Bounded deterministic regex-subset parser and generator (`91-data-generation.md` §3.1).
//!
//! Supported subset:
//! - Literals and escapes (`\d`, `\w`, `\s`, `\.`, `\-`, `\\`, etc.)
//! - Character classes `[A-Z]`, `[a-z0-9_-]`, `[^...]`
//! - Quantifiers `{m}`, `{m,n}`, `{m,}`, `?`, `+`, `*` (unbounded upper limits clamped to 16)
//! - Grouping and alternation `(A|B|C)`
//! - Optional outer `^` / `$` anchors
//!
//! Explicitly rejected with clear validation messages:
//! - Lookarounds `(?=...)`, `(?!...)`, `(?<=...)`, `(?<!...)` and inline flags `(?...)`
//! - Backreferences `\1`..`\9`
//! - Unbalanced parentheses/brackets or inverted character ranges `[z-a]`

use rand::Rng as _;
use rand_chacha::ChaCha8Rng;

const UNBOUNDED_MAX_REPEAT: usize = 16;
const EXPLICIT_MAX_REPEAT: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegexAst {
    Concat(Vec<RegexAst>),
    Alt(Vec<RegexAst>),
    Repeat {
        node: Box<RegexAst>,
        min: usize,
        max: usize,
    },
    CharClass(Vec<char>),
    Literal(char),
}

pub fn validate_regex_pattern(pattern: &str) -> Result<RegexAst, String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err("regex pattern cannot be empty".into());
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut start = 0usize;
    let mut end = chars.len();
    if chars.first() == Some(&'^') {
        start += 1;
    }
    if end > start && chars[end - 1] == '$' && (end < 2 || chars[end - 2] != '\\') {
        end -= 1;
    }
    let mut parser = Parser {
        chars: &chars[start..end],
        pos: 0,
    };
    let ast = parser.parse_alt()?;
    if parser.pos < parser.chars.len() {
        return Err(format!(
            "unexpected token '{}' at position {}",
            parser.chars[parser.pos], parser.pos
        ));
    }
    Ok(ast)
}

pub fn generate_from_ast(ast: &RegexAst, rng: &mut ChaCha8Rng) -> String {
    let mut out = String::new();
    emit(ast, rng, &mut out);
    out
}

fn emit(ast: &RegexAst, rng: &mut ChaCha8Rng, out: &mut String) {
    match ast {
        RegexAst::Concat(items) => {
            for item in items {
                emit(item, rng, out);
            }
        }
        RegexAst::Alt(branches) => {
            if branches.is_empty() {
                return;
            }
            let idx = rng.random_range(0..branches.len());
            emit(&branches[idx], rng, out);
        }
        RegexAst::Repeat { node, min, max } => {
            let count = if min == max {
                *min
            } else {
                rng.random_range(*min..=*max)
            };
            for _ in 0..count {
                emit(node, rng, out);
            }
        }
        RegexAst::CharClass(pool) => {
            if !pool.is_empty() {
                let idx = rng.random_range(0..pool.len());
                out.push(pool[idx]);
            }
        }
        RegexAst::Literal(ch) => out.push(*ch),
    }
}

struct Parser<'a> {
    chars: &'a [char],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_alt(&mut self) -> Result<RegexAst, String> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.next();
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().expect("single branch"))
        } else {
            Ok(RegexAst::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<RegexAst, String> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            let atom = self.parse_atom()?;
            let repeated = self.parse_quantifier(atom)?;
            items.push(repeated);
        }
        Ok(RegexAst::Concat(items))
    }

    fn parse_atom(&mut self) -> Result<RegexAst, String> {
        let ch = self
            .next()
            .ok_or_else(|| "unexpected end of regex".to_string())?;
        match ch {
            '(' => {
                if self.peek() == Some('?') {
                    return Err(
                        "lookarounds and (?...) groups are not supported in regex generator".into(),
                    );
                }
                let inner = self.parse_alt()?;
                if self.next() != Some(')') {
                    return Err("unclosed '(' in regex pattern".into());
                }
                Ok(inner)
            }
            '[' => self.parse_char_class(),
            '\\' => self.parse_escape(),
            '.' => Ok(RegexAst::CharClass(printable_ascii())),
            '*' | '+' | '?' | '{' => Err(format!("quantifier '{ch}' has no preceding token")),
            '^' | '$' => Err(format!("mid-pattern anchor '{ch}' is not supported")),
            other => Ok(RegexAst::Literal(other)),
        }
    }

    fn parse_escape(&mut self) -> Result<RegexAst, String> {
        let esc = self
            .next()
            .ok_or_else(|| "trailing '\\' in regex pattern".to_string())?;
        match esc {
            'd' => Ok(RegexAst::CharClass(('0'..='9').collect())),
            'w' => {
                let mut pool: Vec<char> = ('A'..='Z').collect();
                pool.extend('a'..='z');
                pool.extend('0'..='9');
                pool.push('_');
                Ok(RegexAst::CharClass(pool))
            }
            's' => Ok(RegexAst::CharClass(vec![' '])),
            '1'..='9' => Err("backreferences (\\1..\\9) are not supported".into()),
            't' => Ok(RegexAst::Literal('\t')),
            'n' => Ok(RegexAst::Literal('\n')),
            other => Ok(RegexAst::Literal(other)),
        }
    }

    fn parse_char_class(&mut self) -> Result<RegexAst, String> {
        let negated = if self.peek() == Some('^') {
            self.next();
            true
        } else {
            false
        };
        let mut pool = Vec::new();
        let mut closed = false;
        while let Some(ch) = self.next() {
            if ch == ']' {
                closed = true;
                break;
            }
            let first = if ch == '\\' {
                match self.next() {
                    Some('d') => {
                        pool.extend('0'..='9');
                        continue;
                    }
                    Some('w') => {
                        pool.extend('A'..='Z');
                        pool.extend('a'..='z');
                        pool.extend('0'..='9');
                        pool.push('_');
                        continue;
                    }
                    Some('s') => {
                        pool.push(' ');
                        continue;
                    }
                    Some(c) => c,
                    None => return Err("unclosed '[' in regex pattern".into()),
                }
            } else {
                ch
            };

            if self.peek() == Some('-') && self.chars.get(self.pos + 1).is_some_and(|c| *c != ']') {
                self.next(); // consume '-'
                let last_raw = self
                    .next()
                    .ok_or_else(|| "unclosed '[' after '-'".to_string())?;
                let last = if last_raw == '\\' {
                    self.next()
                        .ok_or_else(|| "unclosed '[' after escape".to_string())?
                } else {
                    last_raw
                };
                if first > last {
                    return Err(format!("invalid character range '{first}-{last}'"));
                }
                for c in first..=last {
                    pool.push(c);
                }
            } else {
                pool.push(first);
            }
        }
        if !closed {
            return Err("unclosed '[' in regex pattern".into());
        }
        if negated {
            let excluded = pool;
            pool = printable_ascii()
                .into_iter()
                .filter(|c| !excluded.contains(c))
                .collect();
        }
        pool.sort_unstable();
        pool.dedup();
        if pool.is_empty() {
            return Err("character class matches no characters".into());
        }
        Ok(RegexAst::CharClass(pool))
    }

    fn parse_quantifier(&mut self, atom: RegexAst) -> Result<RegexAst, String> {
        let Some(q) = self.peek() else {
            return Ok(atom);
        };
        let (min, max) = match q {
            '?' => {
                self.next();
                (0, 1)
            }
            '*' => {
                self.next();
                (0, UNBOUNDED_MAX_REPEAT)
            }
            '+' => {
                self.next();
                (1, UNBOUNDED_MAX_REPEAT)
            }
            '{' => {
                self.next();
                let (m, n) = self.parse_brace_bounds()?;
                (m, n)
            }
            _ => return Ok(atom),
        };
        if matches!(self.peek(), Some('?' | '*' | '+' | '{')) {
            return Err("stacked quantifiers are not supported".into());
        }
        Ok(RegexAst::Repeat {
            node: Box::new(atom),
            min,
            max,
        })
    }

    fn parse_brace_bounds(&mut self) -> Result<(usize, usize), String> {
        let min = self.read_usize()?;
        if min > EXPLICIT_MAX_REPEAT {
            return Err(format!(
                "quantifier count {min} exceeds limit {EXPLICIT_MAX_REPEAT}"
            ));
        }
        match self.next() {
            Some('}') => Ok((min, min)),
            Some(',') => {
                if self.peek() == Some('}') {
                    self.next();
                    let max = min
                        .saturating_add(UNBOUNDED_MAX_REPEAT)
                        .min(EXPLICIT_MAX_REPEAT);
                    return Ok((min, max));
                }
                let max = self.read_usize()?;
                if self.next() != Some('}') {
                    return Err("unclosed '{m,n}' quantifier".into());
                }
                if max < min {
                    return Err(format!("invalid quantifier range {{{min},{max}}}"));
                }
                if max > EXPLICIT_MAX_REPEAT {
                    return Err(format!(
                        "quantifier max {max} exceeds limit {EXPLICIT_MAX_REPEAT}"
                    ));
                }
                Ok((min, max))
            }
            _ => Err("invalid '{...}' quantifier syntax".into()),
        }
    }

    fn read_usize(&mut self) -> Result<usize, String> {
        let mut digits = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                digits.push(c);
                self.next();
            } else {
                break;
            }
        }
        if digits.is_empty() {
            return Err("expected number inside '{...}' quantifier".into());
        }
        digits
            .parse::<usize>()
            .map_err(|_| "quantifier number overflow".to_string())
    }
}

fn printable_ascii() -> Vec<char> {
    (' '..='~').collect()
}
