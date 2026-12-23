//! Parses an expression by operator precedence, within a depth limit.

use std::collections::BTreeMap;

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
    pub max_depth: usize,
}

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
        cost: 1 + tokens.len() / 16,
        site,
    })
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
