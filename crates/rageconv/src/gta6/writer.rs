//! Port of rageconv/gta6/writer.py (Gta6Writer: newly allocated nodes, re-encoded pointers).
use super::allocator::layout_part;
use super::graph::Graph;
use super::layout::{encode_ptr, Body, NodeId, Part, FV};
use super::reader::page_map_schema;
use crate::container::rsc8::Rsc8;

/// Nodes that are written: everything reachable from the root, plus unreferenced islands and the page map.
pub fn live_nodes(graph: &Graph) -> Vec<NodeId> {
    let mut reach = graph.reachable();
    let mut seen = vec![false; graph.arena.len()];
    for &n in &reach {
        seen[n] = true;
    }
    for &n in &graph.nodes {
        if !seen[n] && graph.node(n).kind == "island" {
            reach.push(n);
        }
    }
    if let Some(pm) = graph.page_map {
        if !seen[pm] {
            reach.push(pm);
        }
    }
    reach
}

fn apply_glue(graph: &Graph, seq: Vec<NodeId>) -> Vec<NodeId> {
    let ids: std::collections::HashSet<NodeId> = seq.iter().copied().collect();
    let mut followers: std::collections::HashMap<NodeId, Vec<NodeId>> = Default::default();
    let mut glued = std::collections::HashSet::new();
    for &n in &seq {
        if let Some(a) = graph.node(n).glue_after {
            if ids.contains(&a) {
                followers.entry(a).or_default().push(n);
                glued.insert(n);
            }
        }
    }
    if glued.is_empty() {
        return seq;
    }
    let mut out = vec![];
    fn emit(n: NodeId, f: &std::collections::HashMap<NodeId, Vec<NodeId>>, out: &mut Vec<NodeId>) {
        out.push(n);
        if let Some(v) = f.get(&n) {
            for &x in v {
                emit(x, f, out);
            }
        }
    }
    for &n in &seq {
        if !glued.contains(&n) {
            emit(n, &followers, &mut out);
        }
    }
    assert_eq!(out.len(), seq.len(), "glue cycle");
    out
}

fn order(graph: &Graph, order: &str) -> Result<(Vec<NodeId>, Vec<NodeId>), String> {
    let order = if order == "original" { "native" } else { order };
    let nodes = live_nodes(graph);
    let mut seq: Vec<NodeId>;
    if order == "native" {
        seq = nodes.clone();
        seq.sort_by_key(|&n| {
            let x = graph.node(n);
            (x.part == Part::Gpu, x.orig.unwrap_or(1 << 40))
        });
    } else if order == "canonical" || order == "reverse" {
        let reach = graph.reachable();
        let mut seen = vec![false; graph.arena.len()];
        for &n in &reach {
            seen[n] = true;
        }
        let rest: Vec<NodeId> = nodes.iter().copied().filter(|&n| !seen[n]).collect();
        seq = if order == "reverse" { reach.iter().rev().copied().collect() } else { reach.clone() };
        if !rest.is_empty() {
            let native_ok: Vec<NodeId> = graph.nodes.iter().copied().filter(|&n| graph.node(n).orig.is_some()).collect();
            for n in rest {
                let part = graph.node(n).part;
                let mut lst: Vec<NodeId> = native_ok.iter().copied().filter(|&m| graph.node(m).part == part).collect();
                lst.sort_by_key(|&m| graph.node(m).orig);
                let i = lst.iter().position(|&m| m == n).ok_or("node not in the native list")?;
                let mut pos = 0;
                for prev in lst[..i].iter().rev() {
                    if let Some(p) = seq.iter().position(|x| x == prev) {
                        pos = p + 1;
                        break;
                    }
                }
                seq.insert(pos, n);
            }
        }
    } else {
        return Err(order.to_string());
    }
    if order != "native" {
        seq = apply_glue(graph, seq);
    }
    let mut cpu: Vec<NodeId> = seq.iter().copied().filter(|&n| graph.node(n).part == Part::Cpu).collect();
    let gpu: Vec<NodeId> = seq.iter().copied().filter(|&n| graph.node(n).part == Part::Gpu).collect();
    let root = graph.root;
    if !cpu.is_empty() && cpu[0] != root {
        cpu.retain(|&n| n != root);
        cpu.insert(0, root);
    }
    Ok((cpu, gpu))
}

fn set_page_map(graph: &mut Graph, pm: NodeId, ncpu: usize, ngpu: usize) {
    let schema = page_map_schema(ncpu + ngpu);
    let node = graph.node_mut(pm);
    if node.schema.as_ref().map(|s| s.size) != Some(schema.size) {
        let unk = node.try_get("unk_0a").cloned().unwrap_or(FV::Bytes(vec![0; 6]));
        let mut f = schema.defaults();
        let set = |f: &mut Vec<FV>, n: &str, v: FV| f[schema.idx(n).unwrap()] = v;
        set(&mut f, "vtable", FV::Int(0));
        set(&mut f, "unk_0a", unk);
        set(&mut f, "page_slots", FV::List(vec![FV::Int(0); ncpu + ngpu]));
        node.schema = Some(schema.clone());
        node.body = Body::Struct(f);
    }
    node.set("cpu_pages", FV::Int(ncpu as i128));
    node.set("gpu_pages", FV::Int(ngpu as i128));
}

/// Pages and the offset of every placed node.
pub struct Built {
    pub cpu: Vec<u8>,
    pub gpu: Vec<u8>,
    pub pages: (Vec<usize>, Vec<usize>),
    pub addr: Vec<Option<usize>>,
}

/// writer.build_parts: allocate and encode. The page map node is updated in place, as in Python.
pub fn build_parts(graph: &mut Graph, order_name: &str) -> Result<Built, String> {
    let (cpu_nodes, gpu_nodes) = order(graph, order_name)?;
    let pm = graph.page_map.ok_or("graph has no page map")?;
    let cnt = |g: &Graph, n: &str| g.node(pm).get(n).int().unwrap() as usize;
    let mut counts = (cnt(graph, "cpu_pages"), cnt(graph, "gpu_pages"));
    let mut lay = None;
    for _ in 0..4 {
        set_page_map(graph, pm, counts.0, counts.1);
        let lc = layout_part(graph, &cpu_nodes);
        let lg = layout_part(graph, &gpu_nodes);
        let new_counts = (lc.pages.len(), if lg.size > 0 { lg.pages.len() } else { 0 });
        let same = new_counts == counts;
        lay = Some((lc, lg));
        if same {
            break;
        }
        counts = new_counts;
        lay = None;
    }
    let (lc, lg) = lay.ok_or("page counts do not converge")?;
    let mut addr = vec![None; graph.arena.len()];
    for (&n, &o) in lc.offsets.iter().chain(lg.offsets.iter()) {
        addr[n] = Some(o);
    }
    let parts: Vec<Part> = graph.arena.iter().map(|n| n.part).collect();
    let mut bufs = vec![];
    for (nodes, l) in [(&cpu_nodes, &lc), (&gpu_nodes, &lg)] {
        let mut b = vec![0u8; l.size];
        for &n in nodes {
            let (body, ptrs) = graph.node(n).encode();
            let o = addr[n].unwrap();
            b[o..o + body.len()].copy_from_slice(&body);
            for (po, v) in ptrs {
                let p = encode_ptr(&addr, &parts, &v)?;
                b[o + po..o + po + 8].copy_from_slice(&p.to_le_bytes());
            }
        }
        bufs.push(b);
    }
    let gpu = bufs.pop().unwrap();
    let cpu = bufs.pop().unwrap();
    let pages = (lc.pages.clone(), if lg.size > 0 { lg.pages.clone() } else { vec![] });
    Ok(Built { cpu, gpu, pages, addr })
}

/// writer.write_resource: stored RPF9 resource (16-byte prefix + one zlib stream per page).
pub fn write_resource(graph: &mut Graph, order: &str, level: u32) -> Result<Vec<u8>, String> {
    let b = build_parts(graph, order)?;
    let split = |buf: &[u8], sizes: &[usize]| {
        let mut o = 0;
        sizes
            .iter()
            .map(|&s| {
                let p = buf[o..o + s].to_vec();
                o += s;
                p
            })
            .collect::<Vec<_>>()
    };
    let cp = split(&b.cpu, &b.pages.0);
    let gp = split(&b.gpu, &b.pages.1);
    Ok(Rsc8::new(cp, gp, true).serialize(level, None))
}
