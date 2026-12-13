//! Expression syntax used in the Shader field and in scene documents.
//! Definitions are single-assignment. Edges can only point backwards.
use super::{CHANNELS, Graph, LIMIT, Node, Op};
use std::collections::BTreeMap;
type Result<T> = std::result::Result<T, &'static str>;
struct Parser<'a> {
    text: &'a str,
    graph: Graph,
    names: BTreeMap<&'a str, usize>,
}
impl<'a> Parser<'a> {
    fn take(&mut self, s: &str) -> bool {
        self.text = self.text.trim_start();
        if let Some(t) = self.text.strip_prefix(s) {
            self.text = t;
            true
        } else {
            false
        }
    }
    fn name(&mut self) -> Result<&'a str> {
        let s = self.text.trim_start();
        let n = s
            .bytes()
            .take_while(|v| v.is_ascii_alphanumeric() || *v == b'_')
            .count();
        if n == 0 || s.as_bytes()[0].is_ascii_digit() {
            return Err("expected a shader name");
        }
        self.text = &s[n..];
        Ok(&s[..n])
    }
    fn number(&mut self) -> Result<f32> {
        let s = self.text.trim_start();
        let mut end = 0;
        for (i, c) in s.bytes().enumerate() {
            if c.is_ascii_digit()
                || matches!(c, b'.' | b'e' | b'E')
                || (matches!(c, b'+' | b'-')
                    && (i == 0 || matches!(s.as_bytes()[i - 1], b'e' | b'E')))
            {
                end = i + 1;
            } else {
                break;
            }
        }
        self.text = &s[end..];
        s[..end].parse().map_err(|_| "invalid number")
    }
    fn push(&mut self, op: Op, inputs: Vec<usize>, value: [f32; 3]) -> Result<usize> {
        if self.graph.nodes.len() >= LIMIT {
            return Err("shader exceeds 24 nodes");
        }
        self.graph.nodes.push(Node { op, inputs, value });
        Ok(self.graph.nodes.len() - 1)
    }
    fn expression(&mut self, depth: usize) -> Result<usize> {
        if depth >= LIMIT {
            return Err("expression is too deeply nested");
        }
        if self
            .text
            .trim_start()
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_digit() || b"+-.".contains(b))
        {
            let v = self.number()?;
            return self.push(Op::Constant, vec![], [v; 3]);
        }
        let name = self.name()?;
        if let Some(&id) = self.names.get(name) {
            return Ok(id);
        }
        let op = Op::ALL
            .into_iter()
            .find(|op| op.name() == name)
            .ok_or("unknown function or register")?;
        let mut value = [0.; 3];
        let mut inputs = vec![];
        if op.arity() != 0 || op == Op::Constant {
            if !self.take("(") {
                return Err("expected opening parenthesis");
            }
            let count = if op == Op::Constant { 3 } else { op.arity() };
            for (i, v) in value.iter_mut().enumerate().take(count) {
                if i > 0 && !self.take(",") {
                    return Err("missing function argument");
                }
                if op == Op::Constant {
                    *v = self.number()?;
                } else {
                    inputs.push(self.expression(depth + 1)?);
                }
            }
            if !self.take(")") {
                return Err("expected closing parenthesis");
            }
        }
        self.push(op, inputs, value)
    }
}
impl std::str::FromStr for Graph {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self> {
        if s.len() > 8192 {
            return Err("shader source is too long");
        }
        let mut p = Parser {
            text: s,
            graph: Self::default(),
            names: BTreeMap::new(),
        };
        while !p.text.trim().is_empty() {
            let name = p.name()?;
            if !p.take("=") {
                return Err("expected assignment");
            }
            let id = p.expression(0)?;
            if let Some(out) = CHANNELS.iter().position(|v| *v == name) {
                if p.graph.outputs[out].replace(id).is_some() {
                    return Err("duplicate shader output");
                }
            } else if p.names.len() >= LIMIT
                || Op::ALL.iter().any(|v| v.name() == name)
                || p.names.insert(name, id).is_some()
            {
                return Err("duplicate or reserved name");
            }
            if !p.take(";") && !p.text.is_empty() {
                return Err("separate assignments with a semicolon");
            }
        }
        p.graph.validate()?;
        Ok(p.graph)
    }
}
#[test]
fn graph_roundtrips_fanout_and_rejects_invalid_links() {
    let mut graph: Graph =
        "stripe=checker(mul(uv,8));color=mix(base,rgb(1,0.25,0.5),stripe);rough=stripe"
            .parse()
            .unwrap();
    assert_eq!(graph.source().parse(), Ok(graph.clone()));
    assert!(graph.remove(0).is_err());
    graph.nodes[2].inputs[0] = 2;
    assert!(graph.validate().is_err());
    for text in [
        "color=foo",
        "a=a;color=a",
        "color=rgb(1,0)",
        "rough=1e89",
        "a=uv",
        "metal=0;metal=1",
        "color=sin(base,uv)",
        "color=uv;discard;",
    ] {
        assert!(text.parse::<Graph>().is_err(), "{text}");
    }
    let nested = format!("rough={}1{}", "sin(".repeat(400), ")".repeat(400));
    assert!(nested.parse::<Graph>().is_err());
}
