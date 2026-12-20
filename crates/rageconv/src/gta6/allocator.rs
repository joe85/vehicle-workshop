//! Port of rageconv/gta6/allocator.py (ResourceAllocator: fresh offsets for every node of a part).
use super::graph::Graph;
use super::layout::NodeId;
use std::collections::HashMap;

pub const PIECE: usize = 0x10000;

fn align(x: usize, a: usize) -> usize {
    x.div_ceil(a) * a
}

#[derive(Clone, Debug)]
pub struct PartLayout {
    /// node -> offset
    pub offsets: HashMap<NodeId, usize>,
    /// padded to 16
    pub size: usize,
    pub pages: Vec<usize>,
}

pub fn split_pages(total: usize) -> Vec<usize> {
    let head = total - total % PIECE;
    let v: Vec<usize> = [head, total % PIECE].into_iter().filter(|&x| x > 0).collect();
    if v.is_empty() {
        vec![0]
    } else {
        v
    }
}

/// Place `nodes` (allocation order) into a head page of whole 64 KiB pieces and a tail page.
pub fn layout_part(graph: &Graph, nodes: &[NodeId]) -> PartLayout {
    let mut pos = 0;
    let mut seq = HashMap::new();
    let sizes: Vec<usize> = nodes.iter().map(|&n| graph.node(n).size()).collect();
    let aligns: Vec<usize> = nodes.iter().map(|&n| graph.node(n).align.max(1)).collect();
    for (i, &n) in nodes.iter().enumerate() {
        pos = align(pos, aligns[i]);
        seq.insert(n, pos);
        pos += sizes[i];
    }
    let total = align(pos, 16);
    if total <= PIECE || total % PIECE == 0 {
        return PartLayout { offsets: seq, size: total, pages: vec![total] };
    }
    let mut head = total - total % PIECE;
    // units: a node with glue_prev directly follows its predecessor
    let mut units: Vec<Vec<usize>> = vec![];
    for (i, &n) in nodes.iter().enumerate() {
        if !units.is_empty() && graph.node(n).glue_prev {
            units.last_mut().unwrap().push(i);
        } else {
            units.push(vec![i]);
        }
    }
    let fit = |start: usize, unit: &[usize]| -> (Vec<usize>, usize) {
        let mut pos = start;
        let mut out = vec![];
        for &i in unit {
            pos = align(pos, aligns[i]);
            out.push(pos);
            pos += sizes[i];
        }
        (out, pos)
    };
    loop {
        let mut offs = HashMap::new();
        let mut hpos = 0;
        let mut tpos = 0;
        let mut tail_units = vec![];
        for u in &units {
            let (ps, end) = fit(hpos, u);
            if end <= head {
                for (&i, o) in u.iter().zip(ps) {
                    offs.insert(nodes[i], o);
                }
                hpos = end;
            } else {
                tail_units.push(u);
            }
        }
        for u in tail_units {
            let (ps, end) = fit(tpos, u);
            tpos = end;
            for (&i, o) in u.iter().zip(ps) {
                offs.insert(nodes[i], head + o);
            }
        }
        let tail = align(tpos, 16);
        if tail < PIECE {
            if tail == 0 {
                return PartLayout { offsets: offs, size: head, pages: vec![head] };
            }
            return PartLayout { offsets: offs, size: head + tail, pages: vec![head, tail] };
        }
        head += PIECE;
    }
}
