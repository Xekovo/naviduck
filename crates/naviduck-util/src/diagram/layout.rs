use std::collections::{HashMap, HashSet, VecDeque};

use super::{Point, Rect, Size, snap_to_grid};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoLayoutOptions {
    /// Layout optimization passes, 1..=5 (default 3).
    pub quality: u8,
    /// Spacing tier between objects, 1..=7 (default 3).
    pub distance: u8,
    /// Expand page counts / canvas dimension to fit laid-out nodes.
    pub auto_dimension: bool,
    /// Resize table/entity cards to fit their content before laying out.
    pub auto_size_to_fit: bool,
}

impl Default for AutoLayoutOptions {
    fn default() -> Self {
        Self {
            quality: 3,
            distance: 3,
            auto_dimension: true,
            auto_size_to_fit: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutNode {
    pub id: u64,
    pub size: Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutEdge {
    pub from: u64,
    pub to: u64,
}

/// Computes non-overlapping world origins for `nodes` connected by `edges`.
/// Disconnected components are placed in separate non-overlapping regions.
pub fn auto_layout(
    nodes: &[LayoutNode],
    edges: &[LayoutEdge],
    options: &AutoLayoutOptions,
) -> Vec<(u64, Point)> {
    if nodes.is_empty() {
        return Vec::new();
    }
    let quality = options.quality.clamp(1, 5);
    let distance = options.distance.clamp(1, 7) as f32;
    let gap_x = 24.0 + distance * 16.0;
    let gap_y = 20.0 + distance * 14.0;
    let margin = 40.0;

    let index_by_id: HashMap<u64, usize> =
        nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();

    // Build undirected adjacency for connected components, and directed edges (excluding self-loops).
    let mut undirected: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut directed: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for e in edges {
        let (Some(&u), Some(&v)) = (index_by_id.get(&e.from), index_by_id.get(&e.to)) else {
            continue;
        };
        if u == v {
            continue;
        }
        undirected[u].push(v);
        undirected[v].push(u);
        directed[u].push(v);
    }

    let mut visited = vec![false; nodes.len()];
    let mut components: Vec<Vec<usize>> = Vec::new();
    for start in 0..nodes.len() {
        if visited[start] {
            continue;
        }
        let mut comp = Vec::new();
        let mut queue = VecDeque::new();
        visited[start] = true;
        queue.push_back(start);
        while let Some(u) = queue.pop_front() {
            comp.push(u);
            for &v in &undirected[u] {
                if !visited[v] {
                    visited[v] = true;
                    queue.push_back(v);
                }
            }
        }
        comp.sort_unstable();
        components.push(comp);
    }

    // Isolated nodes (singletons with no edges) are packed into a compact grid component at the end
    // rather than creating dozens of tiny one-node columns.
    let mut connected_comps = Vec::new();
    let mut singletons = Vec::new();
    for comp in components {
        if comp.len() == 1 && undirected[comp[0]].is_empty() {
            singletons.push(comp[0]);
        } else {
            connected_comps.push(comp);
        }
    }

    let mut placed_rects: Vec<(usize, Rect)> = Vec::with_capacity(nodes.len());
    let mut cursor_x = margin;
    let mut cursor_y = margin;
    let mut row_max_h = 0.0f32;
    let row_wrap_width = 1100.0f32;

    for comp in connected_comps {
        let local_rects = layout_component(&comp, nodes, &directed, quality, gap_x, gap_y);
        let bounds = local_rects
            .iter()
            .skip(1)
            .fold(local_rects[0].1, |acc, (_, r)| acc.union(r));
        if cursor_x > margin && cursor_x + bounds.width > row_wrap_width {
            cursor_x = margin;
            cursor_y += row_max_h + gap_y * 1.5;
            row_max_h = 0.0;
        }
        let shift_x = snap_to_grid(cursor_x - bounds.x, 10.0);
        let shift_y = snap_to_grid(cursor_y - bounds.y, 10.0);
        for (idx, rect) in local_rects {
            placed_rects.push((idx, rect.translated(Point::new(shift_x, shift_y))));
        }
        cursor_x += bounds.width + gap_x * 1.5;
        row_max_h = row_max_h.max(bounds.height);
    }

    if !singletons.is_empty() {
        if cursor_x > margin {
            cursor_x = margin;
            cursor_y += row_max_h + gap_y * 1.5;
        }
        let cols = (singletons.len() as f32).sqrt().ceil().max(1.0) as usize;
        let mut sx = cursor_x;
        let mut sy = cursor_y;
        let mut row_h = 0.0f32;
        for (i, &node_ix) in singletons.iter().enumerate() {
            if i > 0 && i % cols == 0 {
                sx = cursor_x;
                sy += row_h + gap_y;
                row_h = 0.0;
            }
            let sz = nodes[node_ix].size;
            let rect = Rect::new(
                snap_to_grid(sx, 10.0),
                snap_to_grid(sy, 10.0),
                sz.width,
                sz.height,
            );
            placed_rects.push((node_ix, rect));
            sx += sz.width + gap_x;
            row_h = row_h.max(sz.height);
        }
    }

    placed_rects.sort_by_key(|(idx, _)| *idx);
    placed_rects
        .into_iter()
        .map(|(idx, rect)| (nodes[idx].id, rect.origin()))
        .collect()
}

fn layout_component(
    comp: &[usize],
    nodes: &[LayoutNode],
    directed: &[Vec<usize>],
    quality: u8,
    gap_x: f32,
    gap_y: f32,
) -> Vec<(usize, Rect)> {
    let comp_set: HashSet<usize> = comp.iter().copied().collect();
    // Break cycles via DFS to get an acyclic edge set.
    let mut state: HashMap<usize, u8> = HashMap::new();
    let mut dag_edges: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut rev_edges: HashMap<usize, Vec<usize>> = HashMap::new();

    fn dfs_acyclic(
        u: usize,
        directed: &[Vec<usize>],
        comp_set: &HashSet<usize>,
        state: &mut HashMap<usize, u8>,
        dag_edges: &mut HashMap<usize, Vec<usize>>,
        rev_edges: &mut HashMap<usize, Vec<usize>>,
    ) {
        state.insert(u, 1);
        for &v in &directed[u] {
            if !comp_set.contains(&v) {
                continue;
            }
            match state.get(&v).copied().unwrap_or(0) {
                0 => {
                    dag_edges.entry(u).or_default().push(v);
                    rev_edges.entry(v).or_default().push(u);
                    dfs_acyclic(v, directed, comp_set, state, dag_edges, rev_edges);
                }
                1 => {
                    // Back-edge: reverse direction to preserve layering without cycles.
                    dag_edges.entry(v).or_default().push(u);
                    rev_edges.entry(u).or_default().push(v);
                }
                _ => {
                    dag_edges.entry(u).or_default().push(v);
                    rev_edges.entry(v).or_default().push(u);
                }
            }
        }
        state.insert(u, 2);
    }

    for &u in comp {
        if state.get(&u).copied().unwrap_or(0) == 0 {
            dfs_acyclic(
                u,
                directed,
                &comp_set,
                &mut state,
                &mut dag_edges,
                &mut rev_edges,
            );
        }
    }

    // Assign layer ranks via topological longest path.
    let mut indeg: HashMap<usize, usize> = comp.iter().map(|&u| (u, 0)).collect();
    for (&_, targets) in &dag_edges {
        for &v in targets {
            *indeg.entry(v).or_default() += 1;
        }
    }
    let mut queue: VecDeque<usize> = comp.iter().copied().filter(|u| indeg[u] == 0).collect();
    let mut rank: HashMap<usize, usize> = comp.iter().map(|&u| (u, 0)).collect();
    while let Some(u) = queue.pop_front() {
        let u_rank = rank[&u];
        if let Some(targets) = dag_edges.get(&u) {
            for &v in targets {
                let next_rank = u_rank + 1;
                if next_rank > rank[&v] {
                    rank.insert(v, next_rank);
                }
                if let Some(d) = indeg.get_mut(&v) {
                    *d = d.saturating_sub(1);
                    if *d == 0 {
                        queue.push_back(v);
                    }
                }
            }
        }
    }

    let max_rank = rank.values().copied().max().unwrap_or(0);
    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for &u in comp {
        layers[rank[&u]].push(u);
    }

    // Barycenter crossing reduction sweeps.
    let sweeps = quality as usize * 2;
    for _ in 0..sweeps {
        // Forward sweep
        for l in 1..layers.len() {
            let prev_pos: HashMap<usize, usize> = layers[l - 1]
                .iter()
                .enumerate()
                .map(|(i, &u)| (u, i))
                .collect();
            layers[l].sort_by(|&a, &b| {
                let ba = barycenter(rev_edges.get(&a), &prev_pos);
                let bb = barycenter(rev_edges.get(&b), &prev_pos);
                ba.partial_cmp(&bb)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.cmp(&b))
            });
        }
        // Backward sweep
        for l in (0..layers.len().saturating_sub(1)).rev() {
            let next_pos: HashMap<usize, usize> = layers[l + 1]
                .iter()
                .enumerate()
                .map(|(i, &u)| (u, i))
                .collect();
            layers[l].sort_by(|&a, &b| {
                let ba = barycenter(dag_edges.get(&a), &next_pos);
                let bb = barycenter(dag_edges.get(&b), &next_pos);
                ba.partial_cmp(&bb)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.cmp(&b))
            });
        }
    }

    // Place layers horizontally (or top-to-bottom); top-to-bottom layers match classic ER layouts.
    let mut placed = Vec::with_capacity(comp.len());
    let mut y = 0.0f32;
    let layer_widths: Vec<f32> = layers
        .iter()
        .map(|layer| {
            let sum_w: f32 = layer.iter().map(|&u| nodes[u].size.width).sum();
            sum_w + layer.len().saturating_sub(1) as f32 * gap_x
        })
        .collect();
    let max_layer_w = layer_widths.iter().copied().fold(0.0f32, f32::max);

    for (layer_ix, layer) in layers.iter().enumerate() {
        let mut x = (max_layer_w - layer_widths[layer_ix]) / 2.0;
        let mut row_h = 0.0f32;
        for &u in layer {
            let sz = nodes[u].size;
            placed.push((
                u,
                Rect::new(
                    snap_to_grid(x, 10.0),
                    snap_to_grid(y, 10.0),
                    sz.width,
                    sz.height,
                ),
            ));
            x += sz.width + gap_x;
            row_h = row_h.max(sz.height);
        }
        y += row_h + gap_y;
    }

    // Guarantee zero overlaps even after grid snapping.
    for i in 0..placed.len() {
        for j in (i + 1)..placed.len() {
            let a = placed[i].1;
            let b = placed[j].1;
            if a.intersects(&b) {
                placed[j].1.x = snap_to_grid(a.right() + gap_x, 10.0);
            }
        }
    }

    placed
}

fn barycenter(neighbors: Option<&Vec<usize>>, positions: &HashMap<usize, usize>) -> f32 {
    let Some(neighbors) = neighbors else {
        return f32::MAX;
    };
    let mut sum = 0.0f32;
    let mut count = 0usize;
    for n in neighbors {
        if let Some(&pos) = positions.get(n) {
            sum += pos as f32;
            count += 1;
        }
    }
    if count == 0 {
        f32::MAX
    } else {
        sum / count as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u64, w: f32, h: f32) -> LayoutNode {
        LayoutNode {
            id,
            size: Size::new(w, h),
        }
    }

    #[test]
    fn auto_layout_separates_connected_components_and_handles_cycles_without_overlap() {
        let nodes = vec![
            node(1, 180.0, 90.0),
            node(2, 180.0, 110.0),
            node(3, 180.0, 80.0),
            node(4, 160.0, 70.0),
            node(5, 160.0, 70.0),
            node(6, 150.0, 60.0),
        ];
        // Cycle 1->2->3->1, plus disconnected 4->5 and isolated 6.
        let edges = vec![
            LayoutEdge { from: 1, to: 2 },
            LayoutEdge { from: 2, to: 3 },
            LayoutEdge { from: 3, to: 1 },
            LayoutEdge { from: 4, to: 5 },
        ];
        for distance in [1, 3, 7] {
            let positions = auto_layout(
                &nodes,
                &edges,
                &AutoLayoutOptions {
                    quality: 5,
                    distance,
                    auto_dimension: true,
                    auto_size_to_fit: true,
                },
            );
            assert_eq!(positions.len(), nodes.len());
            let rects: Vec<Rect> = positions
                .iter()
                .zip(nodes.iter())
                .map(|((_, pos), n)| Rect::from_origin_size(*pos, n.size))
                .collect();
            for i in 0..rects.len() {
                for j in (i + 1)..rects.len() {
                    assert!(
                        !rects[i].intersects(&rects[j]),
                        "overlap at distance {distance}: {:?} vs {:?}",
                        rects[i],
                        rects[j]
                    );
                }
            }
        }
    }
}
