//! From text to [`Query`].

use std::ops::Range;

use super::{Clause, DEEPEST, JqlError, Op, Order, Query, Value};

/// Words that Jira refuses without quotes, besides `EMPTY` and `NULL`.
const RESERVED: &str = "abort access add after alias alter and any as asc audit avg before begin \
    between boolean break by byte catch cf changed char character check checkpoint collate \
    collation column commit connect continue count create current date decimal declare decrement \
    default defaults define delete delimiter desc difference distinct divide do double drop during \
    else encoding end equals escape exclusive exec execute exists explain false fetch file field \
    first float for from function go goto grant greater group having identified if immediate in \
    increment index initial inner inout input insert int integer intersect intersection into is \
    isempty isnull join last left less like limit lock long max min minus mode modify modulo more \
    multiply next noaudit not notin nowait number object of on option or order outer output power \
    previous prior privileges public raise raw remainder rename resource return returns revoke \
    right row rowid rownum rows select session set share size sqrt start strict string subtract \
    sum synonym table then to trans transaction trigger true uid union unique update user validate \
    values view was when whenever where while with";

/// What can follow `was` and `changed`.
pub(crate) const PREDICATES: [&str; 7] = ["after", "before", "by", "during", "from", "on", "to"];

/// Longest first, so `!=` isn't read as `!`.
const SYMBOLS: [&str; 18] = [
    "!=", "!~", "<=", ">=", "&&", "||", "=", "<", ">", "~", "!", "&", "|", "(", ")", ",", "[", "]",
];

pub fn parse(text: &str) -> Result<Query, JqlError> {
    let mut parser = Parser {
        tokens: tokens(text)?,
        next: 0,
        depth: 0,
    };
    let clause = match parser.peek() {
        Token::End => None,
        _ if parser.peek_word("order") => None,
        _ => Some(parser.any()?),
    };
    let order = parser.order()?;
    match parser.peek() {
        Token::End => Ok(Query { clause, order }),
        // `status = Done labels = x` and `summary ~ faster quotes`.
        Token::Word(_) | Token::Quoted(_) if clause.is_some() && order.is_empty() => {
            Err(parser.error("Put AND or OR before this, or quotes around a value with spaces"))
        }
        _ => Err(parser.error("This doesn't belong here")),
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum Token {
    /// Without quotes and escapes, so it can be a keyword.
    Word(String),
    Quoted(String),
    Symbol(&'static str),
    End,
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn tokens(text: &str) -> Result<Vec<(usize, Token)>, JqlError> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(first) = text[at..].chars().next() {
        if is_space(first) {
            at += 1;
            continue;
        }
        let (token, length) = token(text, at, first)?;
        tokens.push((at, token));
        at += length;
    }
    tokens.push((at, Token::End));
    Ok(tokens)
}

/// The token that starts here, and how many bytes it takes.
fn token(text: &str, at: usize, first: char) -> Result<(Token, usize), JqlError> {
    let rest = &text[at..];
    let symbol = SYMBOLS.into_iter().find(|symbol| rest.starts_with(symbol));
    if let Some(symbol) = symbol {
        return Ok((Token::Symbol(symbol), symbol.len()));
    }
    if matches!(first, '"' | '\'') {
        let (value, length, _) = characters(&rest[1..], at + 1, |c| c != first)?;
        if rest[1 + length..].is_empty() {
            let message = "This quote isn't closed";
            return Err(JqlError { at, message });
        }
        return Ok((Token::Quoted(value), length + 2));
    }
    let (value, length, escaped) = characters(rest, at, in_word)?;
    if length == 0 {
        let message = "This character needs quotes";
        return Err(JqlError { at, message });
    }
    let word = if escaped { Token::Quoted } else { Token::Word };
    Ok((word(value), length))
}

/// A token of a query that someone is still typing.
pub(crate) struct Scanned {
    pub range: Range<usize>,
    /// `None` when Jira can't read it, also when more is typed after it.
    pub token: Option<Token>,
    /// A quote that isn't closed yet, so it goes on to the end.
    pub open: bool,
}

/// Reads any text, and leaves out only the spaces between tokens.
pub(crate) fn scan(text: &str) -> Vec<Scanned> {
    let mut all = Vec::new();
    let mut at = 0;
    while let Some(first) = text[at..].chars().next() {
        if is_space(first) {
            at += 1;
            continue;
        }
        let quote = matches!(first, '"' | '\'');
        let (token, length, open) = match token(text, at, first) {
            Ok((token, length)) => (Some(token), length, false),
            Err(_) => {
                let inside = &text[at + first.len_utf8()..];
                let mut escaped = false;
                let end = inside.char_indices().find(|(_, c)| {
                    let ends = if quote { *c == first } else { !in_word(*c) };
                    let found = !escaped && *c != '\\' && ends;
                    escaped = !escaped && *c == '\\';
                    found
                });
                let end =
                    end.map(|(end, c)| first.len_utf8() + end + usize::from(quote) * c.len_utf8());
                match (end, quote) {
                    (None, true) => (Some(Token::Quoted(inside.into())), text.len() - at, true),
                    (end, _) => (None, end.unwrap_or(text.len() - at), false),
                }
            }
        };
        let range = at..at + length;
        at = range.end;
        all.push(Scanned { range, token, open });
    }
    all
}

/// Whether a word can be written without quotes.
pub(crate) fn is_plain(text: &str) -> bool {
    let plain = |c| in_word(c) && c != '\\';
    !text.is_empty() && text.chars().all(plain) && !reserved(text) && text != "-"
}

pub(crate) fn in_word(c: char) -> bool {
    !c.is_control() && c != '\u{feff}' && !" {}*/%+$#@?;'\"|&^<>=!~,[]()".contains(c)
}

/// Reads as long as `wanted` agrees. Gives the text, how many bytes it took, and whether
/// something in it was escaped.
fn characters(
    text: &str,
    start: usize,
    wanted: impl Fn(char) -> bool,
) -> Result<(String, usize, bool), JqlError> {
    let (mut value, mut escaped) = (String::new(), false);
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if !wanted(c) {
            return Ok((value, at, escaped));
        }
        if c != '\\' {
            value.push(c);
            continue;
        }
        escaped = true;
        let real = match chars.next().map(|(_, c)| c) {
            Some('n') => Some('\n'),
            Some('t') => Some('\t'),
            Some('r') => Some('\r'),
            Some(c @ ('\\' | '"' | '\'' | ' ')) => Some(c),
            Some('u') => {
                let digits: String = chars.by_ref().take(4).map(|(_, c)| c).collect();
                let hex = digits.len() == 4 && digits.chars().all(|c| c.is_ascii_hexdigit());
                let code = hex.then(|| u32::from_str_radix(&digits, 16).ok());
                code.flatten().and_then(char::from_u32)
            }
            _ => None,
        };
        value.push(real.ok_or(JqlError {
            at: start + at,
            message: "This isn't a known escape",
        })?);
    }
    Ok((value, text.len(), escaped))
}

struct Parser {
    /// With where each starts. The last one is always `End`.
    tokens: Vec<(usize, Token)>,
    next: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.next].1
    }

    fn take(&mut self) -> Token {
        let token = self.peek().clone();
        if token != Token::End {
            self.next += 1;
        }
        token
    }

    fn error(&self, message: &'static str) -> JqlError {
        let at = self.tokens[self.next].0;
        JqlError { at, message }
    }

    fn symbol(&mut self, symbol: &str) -> bool {
        let found = matches!(self.peek(), Token::Symbol(it) if *it == symbol);
        self.next += usize::from(found);
        found
    }

    fn expect(&mut self, symbol: &str, message: &'static str) -> Result<(), JqlError> {
        match self.symbol(symbol) {
            true => Ok(()),
            false => Err(self.error(message)),
        }
    }

    fn peek_word(&self, word: &str) -> bool {
        matches!(self.peek(), Token::Word(it) if it.eq_ignore_ascii_case(word))
    }

    fn word(&mut self, word: &str) -> bool {
        let found = self.peek_word(word);
        self.next += usize::from(found);
        found
    }

    /// Runs one level deeper, so a hostile query can't use up the stack.
    fn deeper<T>(
        &mut self,
        read: impl FnOnce(&mut Parser) -> Result<T, JqlError>,
    ) -> Result<T, JqlError> {
        if self.depth == DEEPEST {
            return Err(self.error("This is nested too deep"));
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    fn any(&mut self) -> Result<Clause, JqlError> {
        let mut parts = vec![self.all()?];
        while self.word("or") || self.symbol("||") || self.symbol("|") {
            parts.push(self.all()?);
        }
        Ok(one_or(parts, Clause::Or))
    }

    fn all(&mut self) -> Result<Clause, JqlError> {
        let mut parts = vec![self.part()?];
        while self.word("and") || self.symbol("&&") || self.symbol("&") {
            parts.push(self.part()?);
        }
        Ok(one_or(parts, Clause::And))
    }

    fn part(&mut self) -> Result<Clause, JqlError> {
        if self.word("not") || self.symbol("!") {
            let part = self.deeper(Parser::part)?;
            return Ok(Clause::Not(Box::new(part)));
        }
        if self.symbol("(") {
            let inside = self.deeper(Parser::any)?;
            self.expect(")", "A ) is missing")?;
            return Ok(inside);
        }
        self.term()
    }

    fn term(&mut self) -> Result<Clause, JqlError> {
        let field = self.field()?;
        if self.word("was") {
            let (not, list) = (self.word("not"), self.word("in"));
            let value = Some(self.operand()?);
            let more = self.predicates()?;
            return Ok(Clause::History {
                field,
                word: "was",
                not,
                list,
                value,
                more,
            });
        }
        if self.word("changed") {
            return Ok(Clause::History {
                field,
                word: "changed",
                not: false,
                list: false,
                value: None,
                more: self.predicates()?,
            });
        }
        let op = self.operator()?;
        let value = self.operand()?;
        Ok(Clause::Term { field, op, value })
    }

    fn operator(&mut self) -> Result<Op, JqlError> {
        if self.word("is") {
            return Ok(if self.word("not") { Op::IsNot } else { Op::Is });
        }
        if self.word("in") {
            return Ok(Op::In);
        }
        if self.word("not") {
            return match self.word("in") {
                true => Ok(Op::NotIn),
                false => Err(self.error("IN is missing")),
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
            _ => return Err(self.error("An operator is missing, such as =")),
        };
        self.next += 1;
        Ok(op)
    }

    /// What follows `was` and `changed`, such as `from a to b after "2026-12-24"`.
    fn predicates(&mut self) -> Result<Vec<(&'static str, Value)>, JqlError> {
        let mut all = Vec::new();
        while let Some(word) = PREDICATES.into_iter().find(|word| self.word(word)) {
            all.push((word, self.operand()?));
        }
        Ok(all)
    }

    fn field(&mut self) -> Result<String, JqlError> {
        const MISSING: &str = "A field is missing";
        let mut field = match self.peek() {
            Token::Quoted(name) if !name.is_empty() => {
                let name = name.clone();
                self.next += 1;
                return Ok(name);
            }
            // `cf` is reserved, except in `cf[10041]`.
            Token::Word(name) if name.eq_ignore_ascii_case("cf") => name.clone(),
            Token::Word(name) if !reserved(name) => name.clone(),
            _ => return Err(self.error(MISSING)),
        };
        let is_cf = field.eq_ignore_ascii_case("cf");
        self.next += 1;
        if self.symbol("[") {
            match self.take() {
                Token::Word(inside) => field += &format!("[{inside}]"),
                Token::Quoted(inside) if !is_cf => field += &format!("[{inside}]"),
                _ => return Err(self.error("A name is missing between [ and ]")),
            }
            self.expect("]", "A ] is missing")?;
        } else if is_cf {
            return Err(self.error("A number between [ and ] is missing"));
        }
        Ok(field)
    }

    fn operand(&mut self) -> Result<Value, JqlError> {
        if self.symbol("(") {
            let list = self.deeper(|parser| {
                let mut list = vec![parser.operand()?];
                while parser.symbol(",") {
                    list.push(parser.operand()?);
                }
                Ok(list)
            })?;
            self.expect(")", "A ) is missing")?;
            return Ok(Value::List(list));
        }
        let value = match self.peek().clone() {
            Token::Quoted(text) => Value::Quoted(text),
            Token::Word(text) if is_empty(&text) => Value::Empty,
            Token::Word(text) if !reserved(&text) => Value::Word(text),
            _ => return Err(self.error("A value is missing, or needs quotes")),
        };
        self.next += 1;
        match value {
            Value::Word(name) if self.symbol("(") => {
                let args = self.arguments()?;
                Ok(Value::Function { name, args })
            }
            value => Ok(value),
        }
    }

    fn arguments(&mut self) -> Result<Vec<String>, JqlError> {
        let mut args = Vec::new();
        if self.symbol(")") {
            return Ok(args);
        }
        loop {
            match self.peek().clone() {
                Token::Quoted(text) => args.push(text),
                Token::Word(text) if !is_empty(&text) && !reserved(&text) => args.push(text),
                _ => return Err(self.error("A value is missing, or needs quotes")),
            }
            self.next += 1;
            if self.symbol(")") {
                return Ok(args);
            }
            self.expect(",", "A ) is missing")?;
        }
    }

    fn order(&mut self) -> Result<Vec<Order>, JqlError> {
        let mut order = Vec::new();
        if !self.word("order") {
            return Ok(order);
        }
        if !self.word("by") {
            return Err(self.error("BY is missing"));
        }
        loop {
            let field = self.field()?;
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

fn one_or(mut parts: Vec<Clause>, many: impl FnOnce(Vec<Clause>) -> Clause) -> Clause {
    match parts.len() {
        1 => parts.remove(0),
        _ => many(parts),
    }
}

pub(crate) fn is_empty(word: &str) -> bool {
    word.eq_ignore_ascii_case("empty") || word.eq_ignore_ascii_case("null")
}

pub(crate) fn reserved(word: &str) -> bool {
    let mut all = RESERVED.split_ascii_whitespace();
    is_empty(word) || all.any(|it| it.eq_ignore_ascii_case(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(text: &str) -> String {
        let query = match parse(text) {
            Ok(query) => query,
            Err(error) => panic!("{text}: {error} at {}", error.at),
        };
        let mut shown = query.clause.as_ref().map(clause).unwrap_or_default();
        for Order { field, descending } in &query.order {
            let direction = match descending {
                None => "",
                Some(false) => " ASC",
                Some(true) => " DESC",
            };
            shown += &format!(" ORDER BY {field}{direction}");
        }
        shown.trim().into()
    }

    fn clause(it: &Clause) -> String {
        let all = |all: &[Clause], word: &str| {
            let all: Vec<_> = all.iter().map(clause).collect();
            format!("({})", all.join(word))
        };
        match it {
            Clause::And(parts) => all(parts, " AND "),
            Clause::Or(parts) => all(parts, " OR "),
            Clause::Not(part) => format!("NOT {}", clause(part)),
            Clause::History { field, word, .. } => format!("{field} {word}"),
            Clause::Term {
                field,
                op,
                value: it,
            } => {
                let op = match op {
                    Op::Equal => "=",
                    Op::NotEqual => "!=",
                    Op::Less => "<",
                    Op::More => ">",
                    Op::AtMost => "<=",
                    Op::AtLeast => ">=",
                    Op::Like => "~",
                    Op::NotLike => "!~",
                    Op::In => "IN",
                    Op::NotIn => "NOT IN",
                    Op::Is => "IS",
                    Op::IsNot => "IS NOT",
                };
                format!("{field} {op} {}", value(it))
            }
        }
    }

    fn value(it: &Value) -> String {
        match it {
            Value::Word(text) => text.clone(),
            Value::Quoted(text) => format!("\"{text}\""),
            Value::Empty => "EMPTY".into(),
            Value::List(all) => {
                let all: Vec<_> = all.iter().map(value).collect();
                format!("({})", all.join(", "))
            }
            Value::Function { name, args } => format!("{name}({})", args.join(", ")),
        }
    }

    fn first_value(text: &str) -> String {
        match parse(text).unwrap_or_else(|_| panic!("{text}")).clause {
            Some(Clause::Term {
                value: Value::Word(text) | Value::Quoted(text),
                ..
            }) => text,
            _ => panic!("{text}"),
        }
    }

    #[test]
    fn binds_and_before_or() {
        for (text, shown) in [
            (
                "type = Bug or type = Epic and due is empty",
                "(type = Bug OR (type = Epic AND due IS EMPTY))",
            ),
            (
                "!a=1 && not (b=2 || c=3)",
                "(NOT a = 1 AND NOT (b = 2 OR c = 3))",
            ),
            ("a=1 & b=2 | c=3", "((a = 1 AND b = 2) OR c = 3)"),
            ("not not a=1 or b=2", "(NOT NOT a = 1 OR b = 2)"),
            (
                "((a=1))and(b=\"2\")and c=3",
                "(a = 1 AND b = \"2\" AND c = 3)",
            ),
        ] {
            assert_eq!(show(text), shown, "{text}");
        }
    }

    #[test]
    fn reads_values_like_jira() {
        for (text, value) in [
            ("l = a.b", "a.b"),
            ("l = High-ish", "High-ish"),
            ("l = -5", "-5"),
            ("l>-1w", "-1w"),
            ("l = 10:30", "10:30"),
            ("l = 日本", "日本"),
            ("l = a\u{a0}b", "a\u{a0}b"),
            (r#"l = "a \"b\" \u0041""#, "a \"b\" A"),
            ("l = 'it\\'s'", "it's"),
            ("l = 'say \"x\"'", "say \"x\""),
            ("l = \"a\nb\\n\"", "a\nb\n"),
            (r"l = a\ b", "a b"),
            ("l = \"\"", ""),
            ("l = \"and\"", "and"),
            ("l = the", "the"),
        ] {
            assert_eq!(first_value(text), value, "{text}");
        }
    }

    #[test]
    fn refuses_what_jira_refuses() {
        for text in [
            "status = In Progress",
            "l = a/b",
            "l = a@b",
            "l = and",
            "l = order",
            "l in ()",
            "l in (a,)",
            "l in (a b)",
            "l <> a",
            "l => a",
            "l == a",
            "l = \"a",
            "l = 'a\"",
            "l = \"\\x\"",
            "l = a and",
            "l = a, b",
            "l = a b = c",
            "l = a or or b = c",
            "l = a order by",
            "l = a order by b,",
            "l = a order by b desc desc",
            "l = a order by empty",
            "(l = a",
            "l = a)",
            "()",
            "l",
            "l =",
            "= a",
            "not",
            "l not = a",
            "l > - 1",
            "l = +1",
            "l = f(+1)",
            "l = f(,)",
            "l = f(a,)",
            "l = f(g())",
            "l = f(empty)",
            "l = empty()",
            "l isempty",
            "l is empty empty",
            "l = a;",
            "l = a \u{feff}",
            "\"\" = a",
            "empty = a",
            "changed = a",
            "l was",
            "l was a on",
            "l changed changed",
            "cf[\"10042\"] = 3",
            "cf = 3",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn reads_every_operator() {
        for (text, shown) in [
            ("a = b", "a = b"),
            ("a!=b", "a != b"),
            ("a < b", "a < b"),
            ("a > b", "a > b"),
            ("a<=b", "a <= b"),
            ("a >= b", "a >= b"),
            ("a ~ \"b c\"", "a ~ \"b c\""),
            ("a !~ b", "a !~ b"),
            ("a In(b, \"c\", EMPTY)", "a IN (b, \"c\", EMPTY)"),
            ("a not in (b)", "a NOT IN (b)"),
            ("a in ((b, c), d)", "a IN ((b, c), d)"),
            ("a in b", "a IN b"),
            ("a = (b)", "a = (b)"),
            ("a is null", "a IS EMPTY"),
            ("a IS NOT Empty", "a IS NOT EMPTY"),
            ("a is \"EMPTY\"", "a IS \"EMPTY\""),
            ("a = NULL", "a = EMPTY"),
            ("a in f()", "a IN f()"),
            ("a = f ( x, \"y z\", -1 )", "a = f(x, y z, -1)"),
            ("a was b", "a was"),
            ("a was not in (b, c) and d = 1", "(a was AND d = 1)"),
            (
                "a was not empty before x after y by f() during (a, b) on \"d\" from q to r",
                "a was",
            ),
            ("a changed", "a changed"),
            (
                "a changed from b to c after \"x\" or d = 1",
                "(a changed OR d = 1)",
            ),
            ("\"Story Points\" = 3", "Story Points = 3"),
            ("'a' = 3", "a = 3"),
            ("cf[10041] = 3", "cf[10041] = 3"),
            ("cf [ 10041 ] = 3", "cf[10041] = 3"),
            ("\"Points[Number]\" = 3", "Points[Number] = 3"),
            (
                "Flagged[Checkboxes] is empty",
                "Flagged[Checkboxes] IS EMPTY",
            ),
            ("\"empty\" = 1", "empty = 1"),
            ("Flagged[\"Checkboxes\"] = 1", "Flagged[Checkboxes] = 1"),
            ("", ""),
            (" ", ""),
            ("order by a", "ORDER BY a"),
            (
                "a = 1 ORDER  BY \"x y\" DESC, cf[1] asc,b",
                "a = 1 ORDER BY x y DESC ORDER BY cf[1] ASC ORDER BY b",
            ),
        ] {
            assert_eq!(show(text), shown, "{text}");
        }
    }

    #[test]
    fn deep_nesting_is_an_error() {
        for start in ["(", "not ", "a in ("] {
            assert!(parse(&start.repeat(10_000)).is_err());
        }
        let deep = |depth| format!("{}a = 1{}", "(".repeat(depth), ")".repeat(depth));
        assert!(parse(&deep(DEEPEST)).is_ok());
        assert!(parse(&deep(DEEPEST + 1)).is_err());
        // Long isn't deep.
        assert!(parse(&vec!["a = 1"; 10_000].join(" or ")).is_ok());
    }

    #[test]
    fn says_where_it_stopped() {
        assert_eq!(parse("a = 1 b").err().unwrap().at, 6);
        assert_eq!(parse("日 = \"x").err().unwrap().at, 6);
        assert_eq!(parse("a =").err().unwrap().at, 3);
    }
}
