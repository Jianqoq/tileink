//! A bounded, straight-line fragment program. Graph edges refer to earlier
//! registers, so documents cannot express loops or access arbitrary resources.
mod parser;
pub const LIMIT: usize = 24;
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub op: Op,
    pub inputs: Vec<usize>,
    pub value: [f32; 3],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Op {
    Constant,
    Base,
    UV,
    World,
    Normal,
    Add,
    Sub,
    Mul,
    Div,
    Mix,
    Sin,
    Fract,
    Checker,
    Dot,
    Abs,
    Saturate,
    X,
    Y,
    Z,
    Smoothstep,
}
impl Op {
    pub const ALL: [Self; 20] = [
        Self::Constant,
        Self::Base,
        Self::UV,
        Self::World,
        Self::Normal,
        Self::Add,
        Self::Sub,
        Self::Mul,
        Self::Div,
        Self::Mix,
        Self::Sin,
        Self::Fract,
        Self::Checker,
        Self::Dot,
        Self::Abs,
        Self::Saturate,
        Self::X,
        Self::Y,
        Self::Z,
        Self::Smoothstep,
    ];
    #[must_use]
    pub const fn name(self) -> &'static str {
        [
            "rgb",
            "base",
            "uv",
            "world",
            "normal",
            "add",
            "sub",
            "mul",
            "div",
            "mix",
            "sin",
            "fract",
            "checker",
            "dot",
            "abs",
            "saturate",
            "x",
            "y",
            "z",
            "smoothstep",
        ][self as usize]
    }
    #[must_use]
    pub const fn arity(self) -> usize {
        match self {
            Self::Constant | Self::Base | Self::UV | Self::World | Self::Normal => 0,
            Self::Add | Self::Sub | Self::Mul | Self::Div | Self::Dot => 2,
            Self::Mix | Self::Smoothstep => 3,
            _ => 1,
        }
    }
}
pub const CHANNELS: [&str; 4] = ["color", "metal", "rough", "emission"];
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub outputs: [Option<usize>; 4],
}
impl Graph {
    /// # Errors
    /// Detect cycles, dangling links, invalid constants and oversized programs.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.nodes.is_empty() || self.nodes.len() > LIMIT {
            return Err("expected 1 to 24 shader nodes");
        }
        for (i, node) in self.nodes.iter().enumerate() {
            if node
                .value
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 65504.)
                || node.inputs.len() != node.op.arity()
                || node.inputs.iter().any(|&a| a >= i)
            {
                return Err("invalid shader value or forward reference");
            }
        }
        if self
            .outputs
            .iter()
            .flatten()
            .any(|&i| i >= self.nodes.len())
            || self.outputs.iter().all(Option::is_none)
        {
            return Err("missing shader output");
        }
        Ok(())
    }
    /// Reorder the DAG after connecting a newly created node to an earlier one.
    /// Return the destination's new index. Failure leaves the graph untouched.
    /// # Errors
    /// Reject missing pins, invalid programs and connections creating cycles.
    pub fn connect(&mut self, to: usize, pin: usize, from: usize) -> Result<usize, &'static str> {
        self.validate()?;
        let n = self.nodes.len();
        if from >= n || to >= n || pin >= self.nodes[to].inputs.len() {
            return Err("missing shader socket");
        }
        let mut nodes = self.nodes.clone();
        nodes[to].inputs[pin] = from;
        let mut ids = vec![usize::MAX; n];
        let mut ordered = Vec::with_capacity(n);
        while ordered.len() < n {
            let Some(i) = (0..n).find(|&i| {
                ids[i] == usize::MAX && nodes[i].inputs.iter().all(|&j| ids[j] != usize::MAX)
            }) else {
                return Err("link would create a cycle");
            };
            ids[i] = ordered.len();
            let mut node = nodes[i].clone();
            for j in &mut node.inputs {
                *j = ids[*j];
            }
            ordered.push(node);
        }
        self.nodes = ordered;
        self.outputs = self.outputs.map(|out| out.map(|i| ids[i]));
        Ok(ids[to])
    }
    /// # Errors
    /// Reject removing nodes which still feed another node or output.
    pub fn remove(&mut self, i: usize) -> Result<(), &'static str> {
        if i >= self.nodes.len()
            || self.nodes.iter().any(|n| n.inputs.contains(&i))
            || self.outputs.contains(&Some(i))
        {
            return Err("disconnect the node before removing it");
        }
        self.nodes.remove(i);
        for id in self
            .nodes
            .iter_mut()
            .flat_map(|n| &mut n.inputs)
            .chain(self.outputs.iter_mut().flatten())
        {
            if *id > i {
                *id -= 1;
            }
        }
        Ok(())
    }
    #[must_use]
    pub fn source(&self) -> String {
        use std::fmt::Write;
        let mut text = String::new();
        for (i, node) in self.nodes.iter().enumerate() {
            let _ = write!(text, "n{i}={}", node.op.name());
            if node.op == Op::Constant {
                let [r, g, b] = node.value;
                let _ = write!(text, "({r},{g},{b})");
            } else if !node.inputs.is_empty() {
                text.push('(');
                for (j, r) in node.inputs.iter().enumerate() {
                    if j > 0 {
                        text.push(',');
                    }
                    let _ = write!(text, "n{r}");
                }
                text.push(')');
            }
            text.push(';');
        }
        for (name, id) in CHANNELS.into_iter().zip(self.outputs) {
            if let Some(i) = id {
                let _ = write!(text, "{name}=n{i};");
            }
        }
        text
    }
    pub(super) fn encode(&self, row: &mut super::material::Row) {
        row[12][0] = self.nodes.len() as f32;
        row[13] = self.outputs.map(|id| id.map_or(0., |i| (i + 1) as f32));
        for (i, n) in self.nodes.iter().enumerate() {
            let mut args = if n.op == Op::Constant {
                n.value
            } else {
                [0.; 3]
            };
            for (v, &index) in args.iter_mut().zip(&n.inputs) {
                *v = (index + 1) as f32;
            }
            row[super::material::GRAPH_OFFSET + i] =
                [f32::from(n.op as u8), args[0], args[1], args[2]];
        }
    }
}

#[test]
fn later_nodes_can_feed_earlier_pins_but_failed_cycles_are_atomic() {
    let mut g: Graph = "a=sin(base);color=abs(a);rough=0.7".parse().unwrap();
    assert_eq!(g.connect(1, 0, 3), Ok(2));
    assert_eq!(g.outputs, [Some(3), None, Some(1), None]);
    assert_eq!(g.nodes[2].inputs, [1]);
    let saved = g.clone();
    assert!(g.connect(2, 0, 3).is_err());
    assert!(g.connect(1, 0, 2).is_err());
    assert_eq!(g, saved);
    g.remove(0).unwrap();
    assert_eq!(g.source().parse(), Ok(g));
}
