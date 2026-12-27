//! From text to [`Cql`]. It takes what Confluence takes, which isn't what its help says: `and`
//! goes before `or`, and `not` only works after `and`.

use super::{
    CqlError,
    fields::{DATE_FUNCTIONS, Field},
};
use crate::jql::{Clause, DEEPEST, Op, Order, Value, parse::Token};

/// Words that need quotes when they are a value.
const RESERVED: &str = "after and as avg before begin by commit contains count distinct else empty \
    end explain from having if in inner insert into is isnull left like limit max min not null or \
    order outer right select sum then was where update";

/// Longest first, so `!=` isn't read as `!`.
const SYMBOLS: [&str; 12] = [
    "!=", "!~", "<=", ">=", "=", "<", ">", "~", "!", "(", ")", ",",
];

const DATE: &str = "Write a date as 2026-12-27 or \"2026-12-27 09:00\"";

/// A query as written.
#[derive(Clone, PartialEq)]
pub struct Cql {
    /// As it was typed, for asking Confluence.
    pub text: String,
    pub(super) clause: Clause,
    pub(super) order: Vec<Order>,
}

impl Cql {
    /// Everything there is.
    pub(in crate::wiki) fn everything() -> Cql {
        Cql {
            text: String::new(),
            clause: Clause::And(Vec::new()),
            order: Vec::new(),
        }
    }

    /// Takes out the words that `siteSearch ~` looks for, when everything else has to be true too.
    /// Jirst finds those in its own way.
    pub(in crate::wiki) fn take_words(&mut self) -> Option<String> {
        let is_search = |clause: &Clause| {
            let is_text = |value: &Value| matches!(value, Value::Word(_) | Value::Quoted(_));
            matches!(clause, Clause::Term { field, op: Op::Like, value }
                if is_text(value) && field.eq_ignore_ascii_case("siteSearch"))
        };
        let taken = match &mut self.clause {
            Clause::And(parts) => {
                let at = parts.iter().position(is_search)?;
                // Two of them are two searches.
                if parts[at + 1..].iter().any(is_search) {
                    return None;
                }
                parts.remove(at)
            }
            one if is_search(one) => std::mem::replace(one, Clause::And(Vec::new())),
            _ => return None,
        };
        match taken {
            Clause::Term {
                value: Value::Word(text) | Value::Quoted(text),
                ..
            } => Some(text),
            _ => None,
        }
    }

    pub(in crate::wiki) fn clause(&self) -> &Clause {
        &self.clause
    }

    pub(in crate::wiki) fn has_order(&self) -> bool {
        !self.order.is_empty()
    }

    /// The labels that it looks for, to say what a list is about.
    pub(in crate::wiki) fn labels(&self) -> Vec<&str> {
        fn add<'a>(clause: &'a Clause, out: &mut Vec<&'a str>) {
            match clause {
                Clause::And(parts) | Clause::Or(parts) => {
                    parts.iter().for_each(|part| add(part, out));
                }
                Clause::Term { field, op, value }
                    if field.eq_ignore_ascii_case("label") && matches!(op, Op::Equal | Op::In) =>
                {
                    let values = match value {
                        Value::List(all) => &all[..],
                        one => std::slice::from_ref(one),
                    };
                    out.extend(values.iter().filter_map(|value| match value {
                        Value::Word(text) | Value::Quoted(text) => Some(&**text),
                        _ => None,
                    }));
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        add(&self.clause, &mut out);
        out
    }
}

/// What can come next at the end of a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// After `and` it can also be `not`.
    Field {
        not: bool,
    },
    Operator(String),
    /// The word `in`, after `not`.
    In,
    Value(String, Op),
    OrderField,
    /// Nothing that can be suggested.
    Other,
}

pub fn parse(text: &str) -> Result<Cql, CqlError> {
    let (parsed, _) = read(text);
    let (clause, order) = parsed?;
    let text = text.into();
    Ok(Cql {
        text,
        clause,
        order,
    })
}

/// The query, and what was expected where reading it stopped.
pub(super) fn read(text: &str) -> (Result<(Clause, Vec<Order>), CqlError>, Place) {
    let tokens = match tokens(text) {
        Ok(tokens) => tokens,
        Err(error) => return (Err(error), Place::Other),
    };
    let mut parser = Parser {
        tokens,
        next: 0,
        depth: 0,
        place: Place::Other,
    };
    let query = parser.query();
    (query, parser.place)
}

fn tokens(text: &str) -> Result<Vec<(usize, Token)>, CqlError> {
    let mut all = Vec::new();
    let mut at = 0;
    while let Some(first) = text[at..].chars().next() {
        let rest = &text[at..];
        if first.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        let (token, length) = if let Some(symbol) = SYMBOLS.iter().find(|it| rest.starts_with(**it))
        {
            (Token::Symbol(symbol), symbol.len())
        } else if matches!(first, '"' | '\'') {
            let (value, length) = quoted(&rest[1..], first).ok_or(CqlError {
                at,
                message: "This quote isn't closed",
            })?;
            (Token::Quoted(value), length + 1)
        } else {
            let length = word(rest).ok_or(CqlError {
                at,
                message: "This needs quotes",
            })?;
            (Token::Word(rest[..length].into()), length)
        };
        all.push((at, token));
        at += length;
    }
    all.push((at, Token::End));
    Ok(all)
}

/// The text up to the quote, and how many bytes it takes with it. Only a quote and a backslash
/// can be escaped. Another backslash stays, for the syntax of texts.
fn quoted(text: &str, quote: char) -> Option<(String, usize)> {
    let mut value = String::new();
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == quote {
            return Some((value, at + 1));
        }
        let escaped = c == '\\';
        match chars.peek() {
            Some((_, next @ ('"' | '\'' | '\\'))) if escaped => {
                value.push(*next);
                chars.next();
            }
            _ => value.push(c),
        }
    }
    None
}

/// How long the word is that this starts with: a name, a number or a date.
fn word(text: &str) -> Option<usize> {
    let in_word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.');
    let length = text.find(|c| !in_word(c)).unwrap_or(text.len());
    let word = &text[..length];
    if word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return Some(length);
    }
    if let Some(day) = text.get(..10)
        && is_day(day)
        && day.contains('-')
        && !text[10..].starts_with(|c| in_word(c) || c == '-')
    {
        return Some(10);
    }
    let is_number = !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    is_number.then_some(length)
}

/// `2026-12-27` or `2026/12/27`.
fn is_day(text: &str) -> bool {
    let shape: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    shape == "0000-00-00" || shape == "0000/00/00"
}

fn is_date(text: &str) -> bool {
    match text.split_once(' ') {
        None => is_day(text),
        Some((day, time)) => {
            let shape: String = time
                .chars()
                .map(|c| if c.is_ascii_digit() { '0' } else { c })
                .collect();
            is_day(day) && matches!(&*shape, "0:00" | "00:00")
        }
    }
}

struct Parser {
    /// With where each starts. The last one is always `End`.
    tokens: Vec<(usize, Token)>,
    next: usize,
    depth: usize,
    /// What the next token has to be.
    place: Place,
}

type Read<T> = Result<T, CqlError>;

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.next].1
    }

    fn error<T>(&self, message: &'static str) -> Read<T> {
        let at = self.tokens[self.next].0;
        Err(CqlError { at, message })
    }

    fn symbol(&mut self, symbol: &str) -> bool {
        let found = matches!(self.peek(), Token::Symbol(it) if *it == symbol);
        self.next += usize::from(found);
        found
    }

    fn word(&mut self, word: &str) -> bool {
        let found = matches!(self.peek(), Token::Word(it) if it.eq_ignore_ascii_case(word));
        self.next += usize::from(found);
        found
    }

    fn query(&mut self) -> Read<(Clause, Vec<Order>)> {
        let clause = self.any()?;
        let order = self.order()?;
        match self.peek() {
            Token::End => Ok((clause, order)),
            Token::Word(_) | Token::Quoted(_) if order.is_empty() => {
                self.error("Put AND or OR before this, or quotes around a value with spaces")
            }
            _ => self.error("This doesn't belong here"),
        }
    }

    /// Runs one level deeper, so a hostile query can't use up the stack.
    fn bracket(&mut self) -> Read<Clause> {
        if self.depth == DEEPEST {
            return self.error("This is nested too deep");
        }
        self.depth += 1;
        let inside = self.any()?;
        self.depth -= 1;
        self.place = Place::Other;
        match self.symbol(")") {
            true => Ok(inside),
            false => self.error("A ) is missing"),
        }
    }

    fn any(&mut self) -> Read<Clause> {
        let mut parts = vec![self.all()?];
        while self.word("or") {
            parts.push(self.all()?);
        }
        Ok(one_or(parts, Clause::Or))
    }

    fn all(&mut self) -> Read<Clause> {
        let mut parts = vec![self.part(false)?];
        while self.word("and") {
            parts.push(self.part(true)?);
        }
        Ok(one_or(parts, Clause::And))
    }

    fn part(&mut self, can_be_not: bool) -> Read<Clause> {
        self.place = Place::Field { not: can_be_not };
        let at = self.next;
        if self.word("not") || self.symbol("!") {
            if !can_be_not {
                self.next = at;
                return self.error("NOT only works after AND. Use != or put another part first");
            }
            return Ok(Clause::Not(Box::new(self.part(false)?)));
        }
        if self.symbol("(") {
            return self.bracket();
        }
        self.term()
    }

    fn term(&mut self) -> Read<Clause> {
        let name = match self.peek() {
            Token::Word(name) if !reserved(name) && !starts_with_digit(name) => name.clone(),
            _ => return self.error("A field is missing"),
        };
        self.next += 1;
        let field = Field::named(&name);
        self.place = Place::Operator(name.clone());
        let at = self.next;
        let op = self.operator()?;
        if field.is_some_and(|field| !field.operators().contains(&op)) {
            self.next = at;
            return self.error("This operator doesn't work with this field");
        }
        self.place = Place::Value(name.clone(), op);
        let at = self.next;
        let value = self.value(matches!(op, Op::In | Op::NotIn))?;
        if field.is_some_and(Field::is_date) {
            let right = match &value {
                Value::Word(text) | Value::Quoted(text) => is_date(text),
                _ => true,
            };
            if !right {
                self.next = at;
                return self.error(DATE);
            }
        }
        self.place = Place::Other;
        let field = name;
        Ok(Clause::Term { field, op, value })
    }

    fn operator(&mut self) -> Read<Op> {
        if self.word("in") {
            return Ok(Op::In);
        }
        if self.word("not") {
            self.place = Place::In;
            return match self.word("in") {
                true => Ok(Op::NotIn),
                false => self.error("IN is missing"),
            };
        }
        let op = match self.peek() {
            Token::Symbol("=") => Op::Equal,
            Token::Symbol("!=") => Op::NotEqual,
            Token::Symbol("<") => Op::Less,
            Token::Symbol(">") => Op::More,
            Token::Symbol("<=") => Op::AtMost,
            Token::Symbol(">=") => Op::AtLeast,
            Token::Symbol("~") => Op::Like,
            Token::Symbol("!~") => Op::NotLike,
            _ => return self.error("An operator is missing, such as ="),
        };
        self.next += 1;
        Ok(op)
    }

    fn value(&mut self, list: bool) -> Read<Value> {
        if !list {
            return self.one();
        }
        if !self.symbol("(") {
            let at = self.next;
            let one = self.one()?;
            // Such as `space in favouriteSpaces()`.
            let is_list = |name: &str| {
                !DATE_FUNCTIONS.contains(&name) && !matches!(name, "currentUser" | "currentSpace")
            };
            if matches!(&one, Value::Function { name, .. } if is_list(name)) {
                return Ok(one);
            }
            self.next = at;
            return self.error("A ( is missing");
        }
        let mut list = vec![self.one()?];
        while self.symbol(",") {
            list.push(self.one()?);
        }
        match self.symbol(")") {
            true => Ok(Value::List(list)),
            false => self.error("A ) is missing"),
        }
    }

    fn one(&mut self) -> Read<Value> {
        let value = match self.peek() {
            Token::Quoted(text) => Value::Quoted(text.clone()),
            Token::Word(text) if !reserved(text) => Value::Word(text.clone()),
            _ => return self.error("A value is missing, or needs quotes"),
        };
        self.next += 1;
        let Value::Word(name) = value else {
            return Ok(value);
        };
        if !self.symbol("(") {
            return Ok(Value::Word(name));
        }
        let mut args = Vec::new();
        while !self.symbol(")") {
            if !args.is_empty() && !self.symbol(",") {
                return self.error("A ) is missing");
            }
            match self.peek() {
                Token::Quoted(text) => args.push(text.clone()),
                Token::Word(text) if starts_with_digit(text) => args.push(text.clone()),
                _ => return self.error("A value is missing, or needs quotes"),
            }
            self.next += 1;
        }
        if DATE_FUNCTIONS.contains(&&*name) && args.len() > 1 {
            return self.error("This function takes one value");
        }
        Ok(Value::Function { name, args })
    }

    fn order(&mut self) -> Read<Vec<Order>> {
        let mut order = Vec::new();
        if !self.word("order") {
            return Ok(order);
        }
        if !self.word("by") {
            return self.error("BY is missing");
        }
        loop {
            self.place = Place::OrderField;
            let field = match self.peek() {
                Token::Word(name) if !reserved(name) => name.clone(),
                _ => return self.error("A field is missing"),
            };
            if Field::named(&field).is_some_and(|field| !field.can_order()) {
                return self.error("Confluence can't sort by this field");
            }
            self.next += 1;
            self.place = Place::Other;
            let descending = if self.word("desc") {
                Some(true)
            } else {
                self.word("asc").then_some(false)
            };
            order.push(Order { field, descending });
            if !self.symbol(",") {
                return Ok(order);
            }
        }
    }
}

fn starts_with_digit(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
}

fn one_or(mut parts: Vec<Clause>, many: impl FnOnce(Vec<Clause>) -> Clause) -> Clause {
    match parts.len() {
        1 => parts.remove(0),
        _ => many(parts),
    }
}

fn reserved(word: &str) -> bool {
    let mut all = RESERVED.split_ascii_whitespace();
    all.any(|it| it.eq_ignore_ascii_case(word))
}

/// Whether a value can be written without quotes.
pub(super) fn is_plain(text: &str) -> bool {
    word(text) == Some(text.len()) && !reserved(text)
}
