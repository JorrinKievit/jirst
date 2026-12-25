//! What each part of a query is, also while someone is still typing it.

use std::ops::Range;

use super::parse::{PREDICATES, Token, reserved, scan};

/// A part of a query with one colour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// In bytes.
    pub range: Range<usize>,
    pub kind: PieceKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceKind {
    Field,
    Operator,
    Keyword,
    Function,
    Value,
    /// A value in quotes.
    Text,
    Bracket,
    /// It can't be here.
    Wrong,
}

/// Everything in a query except the spaces, in order. A query with a mistake has them too.
pub fn pieces(text: &str) -> Vec<Piece> {
    let mut all = Vec::new();
    Walk::default().go(text, |range, kind| all.push(Piece { range, kind }));
    all
}

/// What can come next in a query.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Place {
    /// A field, `NOT` or a bracket.
    #[default]
    Field,
    Operator,
    /// Only `IN`.
    In,
    Value,
    /// A comma or the end of a list.
    AfterItem,
    /// The bracket after the name of a function.
    Call,
    Argument,
    AfterArgument,
    /// `AND`, `OR` or `ORDER BY`.
    Joint,
    /// Only `BY`.
    By,
    OrderField,
    Direction,
    AfterDirection,
    /// Between `[` and `]` of a field.
    InField,
    CloseField,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Group,
    List,
    Arguments,
}

/// Follows a query from token to token, and goes on after a mistake.
#[derive(Default)]
pub(crate) struct Walk {
    pub place: Place,
    /// The last field, without quotes.
    pub field: String,
    /// The last operator in lower case, such as `was not in`.
    pub op: String,
    /// Such as `after`, for the value that follows it.
    pub predicate: Option<&'static str>,
    /// The last term has `was` or `changed`.
    pub history: bool,
    /// Something came before this.
    pub started: bool,
    ordering: bool,
    open: Vec<Open>,
}

impl Walk {
    /// Goes over a text up to its end.
    pub fn over(text: &str) -> Walk {
        let mut walk = Walk::default();
        walk.go(text, |_, _| {});
        walk
    }

    fn go(&mut self, text: &str, mut each: impl FnMut(Range<usize>, PieceKind)) {
        let tokens = scan(text);
        for (at, scanned) in tokens.iter().enumerate() {
            let next = tokens.get(at + 1).and_then(|next| next.token.as_ref());
            let call = matches!(next, Some(Token::Symbol("(")));
            let kind = match &scanned.token {
                Some(token) => self.read(token, call),
                None => {
                    // What comes after it is still in the right place.
                    self.read(&Token::Quoted(String::new()), call);
                    None
                }
            };
            self.started = true;
            each(scanned.range.clone(), kind.unwrap_or(PieceKind::Wrong));
        }
    }

    /// Whether the value belongs to a list that is open.
    pub fn in_list(&self) -> bool {
        self.open.last() == Some(&Open::List)
    }

    pub fn in_brackets(&self) -> bool {
        !self.open.is_empty()
    }

    /// `None` when it can't be here. Then it stays in the same place. `call`: a `(` comes next.
    fn read(&mut self, token: &Token, call: bool) -> Option<PieceKind> {
        let (word, symbol) = match token {
            Token::Word(word) => (word.to_ascii_lowercase(), ""),
            Token::Symbol(symbol) => (String::new(), *symbol),
            Token::Quoted(_) | Token::End => Default::default(),
        };
        let name = match token {
            Token::Word(name) if name.eq_ignore_ascii_case("cf") || !reserved(name) => Some(name),
            Token::Quoted(name) => Some(name),
            _ => None,
        };
        let value_kind = match token {
            Token::Quoted(_) => PieceKind::Text,
            _ => PieceKind::Value,
        };
        let (kind, place) = match (self.place, &*word, symbol) {
            (Place::Field, "not", _) | (Place::Field, _, "!") => (PieceKind::Keyword, Place::Field),
            (Place::Field, _, "(") => {
                self.open.push(Open::Group);
                (PieceKind::Bracket, Place::Field)
            }
            (Place::Field, "order", _) if !self.started => (PieceKind::Keyword, Place::By),
            (Place::Field, ..) => {
                self.field = name?.clone();
                self.predicate = None;
                self.history = false;
                (PieceKind::Field, Place::Operator)
            }

            (Place::Operator | Place::Direction, _, "[") => {
                self.ordering = self.place == Place::Direction;
                self.field += "[";
                (PieceKind::Field, Place::InField)
            }
            (Place::InField, ..) => {
                self.field += name?;
                (PieceKind::Field, Place::CloseField)
            }
            (Place::CloseField, _, "]") => {
                self.field += "]";
                let place = match self.ordering {
                    true => Place::Direction,
                    false => Place::Operator,
                };
                (PieceKind::Field, place)
            }

            (Place::Operator, "changed", _) => {
                (self.op, self.history) = (word, true);
                (PieceKind::Operator, Place::Joint)
            }
            (Place::Operator, "not", _) => {
                self.op = word;
                (PieceKind::Operator, Place::In)
            }
            (Place::Operator, "is" | "in" | "was", _)
            | (Place::Operator, _, "=" | "!=" | "<" | ">" | "<=" | ">=" | "~" | "!~") => {
                self.history = word == "was";
                self.op = word + symbol;
                (PieceKind::Operator, Place::Value)
            }
            (Place::In, "in", _) => {
                self.op += " in";
                (PieceKind::Operator, Place::Value)
            }
            (Place::Value, "not", _) if self.takes_not() => {
                self.op += " not";
                (PieceKind::Operator, Place::Value)
            }
            (Place::Value, "in", _) if self.takes_in() => {
                self.op += " in";
                (PieceKind::Operator, Place::Value)
            }

            (Place::Value, _, "(") => {
                self.open.push(Open::List);
                (PieceKind::Bracket, Place::Value)
            }
            (Place::Value, "empty" | "null", _) => (PieceKind::Keyword, self.after_value()),
            (Place::Value, ..) if call && matches!(token, Token::Word(_)) => {
                name?;
                (PieceKind::Function, Place::Call)
            }
            (Place::Value, ..) => {
                name?;
                (value_kind, self.after_value())
            }
            (Place::Call, _, "(") => {
                self.open.push(Open::Arguments);
                (PieceKind::Bracket, Place::Argument)
            }

            (Place::AfterItem, _, ",") => (PieceKind::Bracket, Place::Value),
            (Place::AfterItem, _, ")") => {
                self.open.pop();
                (PieceKind::Bracket, self.after_value())
            }
            (Place::Argument | Place::AfterArgument, _, ")") => {
                self.open.pop();
                (PieceKind::Bracket, self.after_value())
            }
            (Place::Argument, ..) => {
                name?;
                (value_kind, Place::AfterArgument)
            }
            (Place::AfterArgument, _, ",") => (PieceKind::Bracket, Place::Argument),

            (Place::Joint, "and" | "or", _) | (Place::Joint, _, "&&" | "||" | "&" | "|") => {
                (PieceKind::Keyword, Place::Field)
            }
            (Place::Joint, _, ")") if self.open.last() == Some(&Open::Group) => {
                self.open.pop();
                self.history = false;
                (PieceKind::Bracket, Place::Joint)
            }
            (Place::Joint, "order", _) if self.open.is_empty() => (PieceKind::Keyword, Place::By),
            (Place::Joint, word, _) if self.history => {
                self.predicate = Some(PREDICATES.into_iter().find(|it| *it == word)?);
                (PieceKind::Keyword, Place::Value)
            }

            (Place::By, "by", _) => (PieceKind::Keyword, Place::OrderField),
            (Place::OrderField, ..) => {
                self.field = name?.clone();
                (PieceKind::Field, Place::Direction)
            }
            (Place::Direction, "asc" | "desc", _) => (PieceKind::Keyword, Place::AfterDirection),
            (Place::Direction | Place::AfterDirection, _, ",") => {
                (PieceKind::Bracket, Place::OrderField)
            }
            _ => return None,
        };
        self.place = place;
        Some(kind)
    }

    /// Whether `NOT` can follow the operator.
    pub fn takes_not(&self) -> bool {
        matches!(&*self.op, "is" | "was") && self.at_operand()
    }

    /// Whether `IN` can follow the operator.
    pub fn takes_in(&self) -> bool {
        matches!(&*self.op, "was" | "was not") && self.at_operand()
    }

    /// Right after the operator, and not in a list or after a predicate.
    fn at_operand(&self) -> bool {
        self.predicate.is_none() && !self.in_list()
    }

    fn after_value(&self) -> Place {
        match self.in_list() {
            true => Place::AfterItem,
            false => Place::Joint,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every part with the first letter of its kind.
    fn show(text: &str) -> String {
        let all = pieces(text).into_iter().map(|piece| {
            let kind = format!("{:?}", piece.kind).to_lowercase();
            format!("{}:{}", &kind[..1], &text[piece.range])
        });
        all.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn every_piece_has_its_kind() {
        for (text, shown) in [
            (
                "NOT (type = Bug or labels in (a, \"b c\", EMPTY)) order by cf[1] desc, key",
                "k:NOT b:( f:type o:= v:Bug k:or f:labels o:in b:( v:a b:, t:\"b c\" b:, k:EMPTY \
                 b:) b:) k:order k:by f:cf f:[ f:1 f:] k:desc b:, f:key",
            ),
            (
                "due <= endOfDay(\"1d\") and assignee in (membersOf(a), currentUser())",
                "f:due o:<= f:endOfDay b:( t:\"1d\" b:) k:and f:assignee o:in b:( f:membersOf \
                 b:( v:a b:) b:, f:currentUser b:( b:) b:)",
            ),
            (
                "status was not in (Done) by kim after -1d and a is not null",
                "f:status o:was o:not o:in b:( v:Done b:) k:by v:kim k:after v:-1d k:and f:a \
                 o:is o:not k:null",
            ),
            ("a = b c = d", "f:a o:= v:b w:c w:= w:d"),
            ("a = and", "f:a o:= w:and"),
        ] {
            assert_eq!(show(text), shown, "{text}");
        }
    }

    #[test]
    fn pieces_of_half_a_query() {
        assert_eq!(show("status = \"In pro"), "f:status o:= t:\"In pro");
        assert_eq!(show("foo ("), "f:foo w:(");
        assert_eq!(show("a = foo ("), "f:a o:= f:foo b:(");
        assert_eq!(show("a = \"x\\q\" or b"), "f:a o:= w:\"x\\q\" k:or f:b");

        // The same ones every time.
        let mut seed: u32 = 57;
        let mut random = |below: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as usize % below
        };
        let parts = [
            "status", "\"", "'", "\\", "\\u00", "(", ")", "[", "]", ",", "=", "!", "in", "not",
            "was", "changed", "by", "order", "é", "日本", "\u{a0}", "\u{7}", "\u{feff}", "@", " ",
            "\n", "and", "EMPTY", "cf", "😀", "-1d", "is",
        ];
        for _ in 0..10_000 {
            let count = random(12);
            let text: String = (0..count).map(|_| parts[random(parts.len())]).collect();
            let mut end = 0;
            for Piece { range, .. } in pieces(&text) {
                assert!(range.start >= end && range.end > range.start, "{text:?}");
                assert!(text[end..range.start].trim().is_empty(), "{text:?}");
                end = range.end;
            }
            assert!(text[end..].trim().is_empty(), "{text:?}");
        }
    }
}
