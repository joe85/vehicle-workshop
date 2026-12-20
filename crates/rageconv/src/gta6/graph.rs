//! Port of the `Graph` part of rageconv/gta6/graph.py (the native-reader `GraphBuilder` is not on the conversion
//! path). Nodes live in `arena`; `nodes` lists the graph's nodes in Python list order.
use super::layout::{Node, NodeId, FV};
use crate::value::Dict;

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub arena: Vec<Node>,
    pub root: NodeId,
    pub nodes: Vec<NodeId>,
    pub page_map: Option<NodeId>,
    pub meta: Dict,
}

impl Graph {
    pub fn node(&self, id: NodeId) -> &Node {
        &self.arena[id]
    }
    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.arena[id]
    }
    /// Push a node into the arena (not into `nodes`).
    pub fn alloc(&mut self, n: Node) -> NodeId {
        self.arena.push(n);
        self.arena.len() - 1
    }

    /// Nodes reachable from the root through Refs, in depth-first discovery order.
    pub fn reachable(&self) -> Vec<NodeId> {
        let mut seen = vec![false; self.arena.len()];
        let mut order = vec![];
        let mut stack = vec![self.root];
        while let Some(n) = stack.pop() {
            if seen[n] {
                continue;
            }
            seen[n] = true;
            order.push(n);
            let kids: Vec<NodeId> = self.arena[n]
                .refs()
                .into_iter()
                .filter_map(|v| if let FV::Ref(r) = v { Some(r.target) } else { None })
                .collect();
            stack.extend(kids.into_iter().rev());
        }
        order
    }
}
