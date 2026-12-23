//! Parses an expression by operator precedence, within a depth limit.

use std::collections::BTreeMap;
use std::ops::Range;

use super::token::{Placed, Token, tokens};
use super::{Binary, Expr, Formatter, Node};
use crate::diagnostic::{DiagnosticKind, quoted};

/// What a name may refer to where an expression stands.
#[derive(Clone, Copy)]
pub(crate) struct Names<'a> {
    pub data: &'a std::collections::BTreeSet<String>,
    pub formatters: &'a BTreeMap<String, Formatter>,
    /// Item and index names of the enclosing `v-for`s, outermost first.
    pub loops: &'a [(String, Option<String>)],
    /// Names of the local state; empty when templates have none, and
    /// `state` is then a name like any other.
    pub state: &'a std::collections::BTreeSet<String>,
    pub max_depth: usize,
}

/// What local state is called in expressions.
pub(crate) const STATE: &str = "state";

/// Why an expression is refused: byte offset in it, kind, message.
pub(crate) type Refusal = (usize, DiagnosticKind, String);

/// Parse `source`. `site` is the expression's place in the warning table.
pub(crate) fn parse(source: &str, names: Names<'_>, site: usize) -> Result<Expr, Refusal> {
    let tokens = tokens(source).map_err(|(at, message)| refuse(at, message))?;
    if tokens.is_empty() {
        return Err(refuse(0, "expression is empty"));
    }
    let mut parser = Parser {
        end: source.trim_end().len(),
        tokens: &tokens,
        next: 0,
        nesting: 0,
        names,
        reads_data: false,
        reads_locals: false,
        reads_state: false,
        state_keys: Vec::new(),
    };
    let (node, _) = parser.conditional()?;
    if let Some((token, at)) = parser.tokens.get(parser.next) {
        return Err(refuse(
            *at,
            match token {
                Token::Open => "only the host's formatters can be called",
                _ => "expected an operator or the end of the expression",
            },
        ));
    }
    Ok(Expr {
        node,
        reads_data: parser.reads_data,
        reads_locals: parser.reads_locals,
        reads_state: parser.reads_state,
        state_keys: parser.state_keys,
        cost: 1 + tokens.len() / 16,
        site,
    })
}

/// The name in `name` or `name(a, b)`, and where each argument stands.
pub(crate) fn split_call(source: &str) -> Result<(String, Vec<Range<usize>>), Refusal> {
    let expected = "expected `name` or `name(argument, …)`";
    let tokens = tokens(source).map_err(|(at, message)| refuse(at, message))?;
    let mut rest = tokens.iter();
    let Some((Token::Name(name), _)) = rest.next() else {
        return Err(refuse(0, expected));
    };
    let mut arguments = Vec::new();
    match rest.next() {
        None => Ok((name.clone(), arguments)),
        Some((Token::Open, at)) => {
            let mut start = at + 1;
            let mut open = 0usize;
            while let Some((token, at)) = rest.next() {
                match token {
                    Token::Open | Token::OpenSquare => open += 1,
                    Token::Close if open == 0 => {
                        if let Some((_, at)) = rest.next() {
                            return Err(refuse(*at, expected));
                        }
                        // `name()` has none; `name(a,)` has an empty one,
                        // which is refused for that.
                        if !arguments.is_empty() || !source[start..*at].trim().is_empty() {
                            arguments.push(start..*at);
                        }
                        return Ok((name.clone(), arguments));
                    }
                    Token::Close | Token::CloseSquare => open = open.saturating_sub(1),
                    Token::Comma if open == 0 => {
                        arguments.push(start..*at);
                        start = at + 1;
                    }
                    _ => {}
                }
            }
            Err(refuse(source.trim_end().len(), "expected `)`"))
        }
        Some((_, at)) => Err(refuse(*at, expected)),
    }
}

fn refuse(at: usize, message: impl Into<String>) -> Refusal {
    (at, DiagnosticKind::Expression, message.into())
}

/// A node and how deep the tree under it goes, itself included.
type Built = (Node, usize);

struct Parser<'a> {
    tokens: &'a [Placed],
    next: usize,
    end: usize,
    /// Brackets, prefixes and conditional arms open right now: what bounds
    /// the parser's own recursion.
    nesting: usize,
    names: Names<'a>,
    reads_data: bool,
    reads_locals: bool,
    reads_state: bool,
    state_keys: Vec<String>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.next).map(|(token, _)| token)
    }

    /// Where the next token starts, or where the expression ends.
    fn at(&self) -> usize {
        self.tokens.get(self.next).map_or(self.end, |(_, at)| *at)
    }

    fn take(&mut self, expected: &Token) -> bool {
        let found = self.peek() == Some(expected);
        self.next += usize::from(found);
        found
    }

    fn expect(&mut self, expected: &Token, what: &str) -> Result<(), Refusal> {
        if self.take(expected) {
            Ok(())
        } else {
            Err(refuse(self.at(), format!("expected {what}")))
        }
    }

    fn too_deep(&self, at: usize) -> Refusal {
        (
            at,
            DiagnosticKind::Limit,
            format!(
                "expression nests deeper than {} levels",
                self.names.max_depth
            ),
        )
    }

    /// `node` one level above the deepest of `below`, if that is allowed.
    fn grow(&self, node: Node, below: usize, at: usize) -> Result<Built, Refusal> {
        if below >= self.names.max_depth {
            return Err(self.too_deep(at));
        }
        Ok((node, below + 1))
    }

    /// Run `parse` one bracket, prefix or arm further in.
    fn nested(
        &mut self,
        parse: impl FnOnce(&mut Self) -> Result<Built, Refusal>,
    ) -> Result<Built, Refusal> {
        if self.nesting >= self.names.max_depth {
            return Err(self.too_deep(self.at()));
        }
        self.nesting += 1;
        let built = parse(self)?;
        self.nesting -= 1;
        Ok(built)
    }

    fn conditional(&mut self) -> Result<Built, Refusal> {
        let test = self.binary(0)?;
        let at = self.at();
        if !self.take(&Token::Question) {
            return Ok(test);
        }
        let then = self.nested(Self::conditional)?;
        self.expect(&Token::Colon, "`:`")?;
        let otherwise = self.nested(Self::conditional)?;
        let below = test.1.max(then.1).max(otherwise.1);
        self.grow(
            Node::Conditional(Box::new(test.0), Box::new(then.0), Box::new(otherwise.0)),
            below,
            at,
        )
    }

    /// Precedence climbing: operators of at least `level`, left to right.
    /// The recursion goes one level up each time, so it adds at most one
    /// frame per level to what [`Self::nested`] bounds.
    fn binary(&mut self, level: u8) -> Result<Built, Refusal> {
        let mut left = self.unary()?;
        while let Some(&Token::Operator(operator)) = self.peek() {
            let own = precedence(operator);
            if own < level {
                break;
            }
            let at = self.at();
            self.next += 1;
            let right = self.binary(own + 1)?;
            let below = left.1.max(right.1);
            let node = Node::Binary(operator, Box::new(left.0), Box::new(right.0));
            left = self.grow(node, below, at)?;
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Built, Refusal> {
        let at = self.at();
        let wrap: fn(Box<Node>) -> Node = match self.peek() {
            Some(Token::Not) => Node::Not,
            Some(Token::Operator(Binary::Subtract)) => Node::Negate,
            _ => return self.postfix(),
        };
        self.next += 1;
        let (node, below) = self.nested(Self::unary)?;
        self.grow(wrap(Box::new(node)), below, at)
    }

    fn postfix(&mut self) -> Result<Built, Refusal> {
        let mut value = self.primary()?;
        if matches!(value.0, Node::State) {
            self.state_field()?;
        }
        loop {
            let at = self.at();
            value = if self.take(&Token::Dot) {
                let Some(Token::Name(name)) = self.peek().cloned() else {
                    return Err(refuse(self.at(), "expected a field name after `.`"));
                };
                self.next += 1;
                self.grow(Node::Member(Box::new(value.0), name), value.1, at)?
            } else if self.take(&Token::OpenSquare) {
                let index = self.nested(Self::conditional)?;
                self.expect(&Token::CloseSquare, "`]`")?;
                let below = value.1.max(index.1);
                let node = Node::At(Box::new(value.0), Box::new(index.0));
                self.grow(node, below, at)?
            } else {
                return Ok(value);
            };
        }
    }

    /// Check the field read of `state`, which must be a declared one. Alone,
    /// `state` stands for all of it.
    fn state_field(&mut self) -> Result<(), Refusal> {
        let mut ahead = self.tokens[self.next..].iter();
        let field = match (ahead.next(), ahead.next(), ahead.next()) {
            (Some((Token::Dot, _)), Some((Token::Name(name), at)), _)
            | (
                Some((Token::OpenSquare, _)),
                Some((Token::Text(name), at)),
                Some((Token::CloseSquare, _)),
            ) => Some((name, *at)),
            (Some((Token::OpenSquare, at)), ..) => {
                return Err(refuse(*at, "write the name out: `state.name`"));
            }
            _ => None,
        };
        match field {
            Some((name, _)) if self.names.state.contains(name) => {
                self.state_keys.push(name.clone());
                Ok(())
            }
            Some((name, at)) => Err((
                at,
                DiagnosticKind::UnknownName,
                format!("{} is not declared as local state", quoted(name)),
            )),
            None => {
                self.state_keys.extend(self.names.state.iter().cloned());
                Ok(())
            }
        }
    }

    fn primary(&mut self) -> Result<Built, Refusal> {
        let at = self.at();
        let Some((token, _)) = self.tokens.get(self.next) else {
            return Err(refuse(at, "expected a value"));
        };
        let token = token.clone();
        self.next += 1;
        let leaf = match token {
            Token::Number(value) => Node::Number(value),
            Token::Text(value) => Node::Text(value.into()),
            Token::Open => {
                let inner = self.nested(Self::conditional)?;
                self.expect(&Token::Close, "`)`")?;
                return Ok(inner);
            }
            Token::Name(name) if self.peek() == Some(&Token::Open) => {
                return self.format(&name, at);
            }
            Token::Name(name) => self.name(name, at)?,
            Token::OpenSquare => {
                return Err(refuse(at, "list literals are not available in templates"));
            }
            _ => return Err(refuse(at, "expected a value")),
        };
        self.grow(leaf, 0, at)
    }

    /// A keyword, the innermost loop variable of that name, or data.
    fn name(&mut self, name: String, at: usize) -> Result<Node, Refusal> {
        match name.as_str() {
            "true" => return Ok(Node::Bool(true)),
            "false" => return Ok(Node::Bool(false)),
            "null" | "undefined" => return Ok(Node::Null),
            _ => {}
        }
        for (depth, (item, index)) in self.names.loops.iter().enumerate().rev() {
            if *item == name || index.as_ref() == Some(&name) {
                self.reads_locals = true;
                return Ok(if *item == name {
                    Node::Item(depth)
                } else {
                    Node::Index(depth)
                });
            }
        }
        if name == STATE && !self.names.state.is_empty() {
            self.reads_state = true;
            return Ok(Node::State);
        }
        if self.names.data.contains(&name) {
            self.reads_data = true;
            return Ok(Node::Data(name));
        }
        let message = if self.names.formatters.contains_key(&name) {
            format!("formatter {} needs its arguments", quoted(&name))
        } else {
            format!("{} is not a name this template has", quoted(&name))
        };
        Err((at, DiagnosticKind::UnknownName, message))
    }

    /// `name(…)`, where `name` must be a formatter.
    fn format(&mut self, name: &str, at: usize) -> Result<Built, Refusal> {
        let Some(formatter) = self.names.formatters.get(name).cloned() else {
            return Err((
                at,
                DiagnosticKind::UnknownName,
                format!("{} is not a formatter this template has", quoted(name)),
            ));
        };
        self.next += 1;
        let mut arguments = Vec::new();
        let mut below = 0;
        while !self.take(&Token::Close) {
            if !arguments.is_empty() {
                self.expect(&Token::Comma, "`,` or `)`")?;
            }
            let (argument, depth) = self.nested(Self::conditional)?;
            arguments.push(argument);
            below = below.max(depth);
        }
        self.grow(Node::Format(formatter, arguments), below, at)
    }
}

fn precedence(operator: Binary) -> u8 {
    match operator {
        Binary::Or => 1,
        Binary::And => 2,
        Binary::Equal | Binary::NotEqual => 3,
        Binary::Less | Binary::LessEqual | Binary::Greater | Binary::GreaterEqual => 4,
        Binary::Add | Binary::Subtract => 5,
        Binary::Multiply | Binary::Divide => 6,
    }
}
