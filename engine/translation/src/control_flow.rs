//! Shared shader control-flow analysis. All traversals use explicit stacks so
//! deeply nested or generated programs do not consume the host thread's stack.

pub(crate) const UNREACHABLE: usize = usize::MAX;

/// Compact adjacency lists. Edge order is preserved, including duplicate edges.
struct Edges {
    offsets: Vec<usize>,
    targets: Vec<usize>,
}

impl Edges {
    fn at(&self, block: usize) -> &[usize] {
        &self.targets[self.offsets[block]..self.offsets[block + 1]]
    }
}

pub(crate) struct Graph {
    outgoing: Edges,
    incoming: Edges,
}

impl Graph {
    pub(crate) fn new<I: IntoIterator<Item = usize>>(
        count: usize,
        mut successors: impl FnMut(usize) -> I,
    ) -> Self {
        let mut offsets = Vec::with_capacity(count + 1);
        let mut targets = Vec::new();
        let mut degrees = vec![0; count];
        offsets.push(0);
        for block in 0..count {
            for target in successors(block) {
                assert!(target < count, "control-flow target outside graph");
                degrees[target] += 1;
                targets.push(target);
            }
            offsets.push(targets.len());
        }
        let mut back_offsets = vec![0; count + 1];
        for block in 0..count {
            back_offsets[block + 1] = back_offsets[block] + degrees[block];
        }
        let mut cursor = back_offsets[..count].to_vec();
        let mut back_targets = vec![0; targets.len()];
        for block in 0..count {
            for &target in &targets[offsets[block]..offsets[block + 1]] {
                back_targets[cursor[target]] = block;
                cursor[target] += 1;
            }
        }
        Self {
            outgoing: Edges { offsets, targets },
            incoming: Edges {
                offsets: back_offsets,
                targets: back_targets,
            },
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.outgoing.offsets.len() - 1
    }

    pub(crate) fn successors(&self, block: usize) -> &[usize] {
        self.outgoing.at(block)
    }

    pub(crate) fn predecessors(&self, block: usize) -> &[usize] {
        self.incoming.at(block)
    }

    /// Same successor-order DFS layout used by IR and DXIL emission.
    pub(crate) fn reverse_postorder(&self, root: usize) -> Vec<usize> {
        if root >= self.len() {
            return Vec::new();
        }
        let mut seen = vec![false; self.len()];
        let mut post = Vec::with_capacity(self.len());
        self.visit_postorder(root, &mut seen, &mut post, None);
        post.reverse();
        post
    }

    fn visit_postorder(
        &self,
        root: usize,
        seen: &mut [bool],
        post: &mut Vec<usize>,
        included: Option<&[bool]>,
    ) {
        seen[root] = true;
        let mut stack = vec![(root, 0)];
        while let Some((block, next)) = stack.last_mut() {
            if let Some(&target) = self.successors(*block).get(*next) {
                *next += 1;
                if !seen[target] && included.is_none_or(|mask| mask[target]) {
                    seen[target] = true;
                    stack.push((target, 0));
                }
            } else {
                post.push(*block);
                stack.pop();
            }
        }
    }

    /// Lengauer-Tarjan semidominators with iterative path compression.
    /// The entry dominates itself; blocks not reached from root keep the sentinel.
    pub(crate) fn immediate_dominators(&self, root: usize) -> Vec<usize> {
        let n = self.len();
        let mut result = vec![UNREACHABLE; n];
        if root >= n {
            return result;
        }
        if n <= 64 {
            return self.small_dominators(root);
        }
        // DFS numbers start at 1, leaving 0 as the union-find sentinel.
        let mut number = vec![0; n];
        let mut vertex = vec![root];
        let mut parent = vec![0; n + 1];
        number[root] = 1;
        vertex.push(root);
        let mut stack = vec![(root, 0)];
        while let Some((block, edge)) = stack.last_mut() {
            if let Some(&target) = self.successors(*block).get(*edge) {
                *edge += 1;
                if number[target] == 0 {
                    let index = vertex.len();
                    parent[index] = number[*block];
                    number[target] = index;
                    vertex.push(target);
                    stack.push((target, 0));
                }
            } else {
                stack.pop();
            }
        }
        let reached = vertex.len();
        let mut semi: Vec<_> = (0..reached).collect();
        let mut label = semi.clone();
        let mut ancestor = vec![0; reached];
        let mut idom = vec![0; reached];
        // Intrusive buckets avoid one allocation per block.
        let mut bucket = vec![0; reached];
        let mut next = vec![0; reached];
        let mut path = Vec::new();
        for w in (2..reached).rev() {
            for &predecessor in self.predecessors(vertex[w]) {
                let v = number[predecessor];
                if v != 0 {
                    let u = evaluate(v, &mut ancestor, &mut label, &semi, &mut path);
                    semi[w] = semi[w].min(semi[u]);
                }
            }
            next[w] = bucket[semi[w]];
            bucket[semi[w]] = w;
            ancestor[w] = parent[w];
            let mut v = std::mem::take(&mut bucket[parent[w]]);
            while v != 0 {
                let u = evaluate(v, &mut ancestor, &mut label, &semi, &mut path);
                idom[v] = if semi[u] < semi[v] { u } else { parent[w] };
                v = next[v];
            }
        }
        for w in 2..reached {
            if idom[w] != semi[w] {
                idom[w] = idom[idom[w]];
            }
            result[vertex[w]] = vertex[idom[w]];
        }
        result[root] = root;
        result
    }

    /// A word per node is cheaper than union-find setup for tiny shaders.
    /// Larger programs use semidominators to avoid quadratic bit-vector space.
    fn small_dominators(&self, root: usize) -> Vec<usize> {
        let mut reachable = 0u64;
        let mut pending = 1u64 << root;
        while pending != 0 {
            let b = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            if reachable >> b & 1 != 0 {
                continue;
            }
            reachable |= 1 << b;
            for &target in self.successors(b) {
                pending |= (1 << target) & !reachable;
            }
        }
        let mut dom = [reachable; 64];
        dom[root] = 1 << root;
        loop {
            let mut changed = false;
            let mut work = reachable & !(1 << root);
            while work != 0 {
                let b = work.trailing_zeros() as usize;
                work &= work - 1;
                let mut next = reachable;
                for &p in self.predecessors(b) {
                    if reachable >> p & 1 != 0 {
                        next &= dom[p];
                    }
                }
                next |= 1 << b;
                changed |= next != dom[b];
                dom[b] = next;
            }
            if !changed {
                break;
            }
        }
        let mut result = vec![UNREACHABLE; self.len()];
        result[root] = root;
        let mut work = reachable & !(1 << root);
        while work != 0 {
            let b = work.trailing_zeros() as usize;
            work &= work - 1;
            let mut strict = dom[b] & !(1 << b);
            let mut deepest = 0;
            while strict != 0 {
                let d = strict.trailing_zeros() as usize;
                strict &= strict - 1;
                let depth = dom[d].count_ones();
                if depth > deepest {
                    deepest = depth;
                    result[b] = d;
                }
            }
        }
        result
    }

    /// Strongly connected regions of an induced subgraph, in ascending order
    /// of their first member. Singletons without a self-edge are included too.
    pub(crate) fn components(&self, included: &[bool]) -> Vec<Vec<usize>> {
        assert_eq!(included.len(), self.len());
        let mut seen = vec![false; self.len()];
        let mut post = Vec::new();
        for root in 0..self.len() {
            if included[root] && !seen[root] {
                self.visit_postorder(root, &mut seen, &mut post, Some(included));
            }
        }
        seen.fill(false);
        let mut groups = Vec::new();
        let mut stack = Vec::new();
        for root in post.into_iter().rev() {
            if seen[root] {
                continue;
            }
            let mut group = Vec::new();
            seen[root] = true;
            stack.push(root);
            while let Some(block) = stack.pop() {
                group.push(block);
                for &predecessor in self.predecessors(block) {
                    if included[predecessor] && !seen[predecessor] {
                        seen[predecessor] = true;
                        stack.push(predecessor);
                    }
                }
            }
            group.sort_unstable();
            groups.push(group);
        }
        groups.sort_unstable_by_key(|group| group[0]);
        groups
    }
}

fn evaluate(
    v: usize,
    ancestor: &mut [usize],
    label: &mut [usize],
    semi: &[usize],
    path: &mut Vec<usize>,
) -> usize {
    path.clear();
    let mut cursor = v;
    while ancestor[cursor] != 0 && ancestor[ancestor[cursor]] != 0 {
        path.push(cursor);
        cursor = ancestor[cursor];
    }
    for &node in path.iter().rev() {
        let parent = ancestor[node];
        if semi[label[parent]] < semi[label[node]] {
            label[node] = label[parent];
        }
        ancestor[node] = ancestor[parent];
    }
    label[v]
}

/// Backward bit-vector liveness. Only a changed input set can affect the
/// predecessors. One queued bit per block bounds duplicate work on joins.
pub(crate) fn liveness<const WORDS: usize>(
    graph: &Graph,
    order: &[usize],
    uses: &[[u64; WORDS]],
    defs: &[[u64; WORDS]],
) -> (Vec<[u64; WORDS]>, Vec<[u64; WORDS]>) {
    use std::collections::VecDeque;
    assert_eq!(graph.len(), uses.len());
    assert_eq!(graph.len(), defs.len());
    if graph.len() <= 64 {
        return sweep_liveness(graph, order, uses, defs, false);
    }
    let mut rank = vec![UNREACHABLE; graph.len()];
    for (position, &block) in order.iter().enumerate() {
        rank[block] = position;
    }
    if order.iter().all(|&block| {
        graph
            .successors(block)
            .iter()
            .all(|&target| rank[target] > rank[block])
    }) {
        // Reverse topological propagation solves an acyclic graph in one pass.
        return sweep_liveness(graph, order, uses, defs, true);
    }
    let mut inputs = vec![[0; WORDS]; graph.len()];
    let mut outputs = inputs.clone();
    let mut reached = vec![false; graph.len()];
    let mut queued = vec![false; graph.len()];
    let mut work = VecDeque::with_capacity(order.len());
    for &block in order.iter().rev() {
        reached[block] = true;
        queued[block] = true;
        work.push_back(block);
    }
    while let Some(block) = work.pop_front() {
        queued[block] = false;
        let mut output = [0; WORDS];
        for &target in graph.successors(block) {
            for (out, &input) in output.iter_mut().zip(&inputs[target]) {
                *out |= input;
            }
        }
        let input = std::array::from_fn(|w| uses[block][w] | output[w] & !defs[block][w]);
        outputs[block] = output;
        if input != inputs[block] {
            inputs[block] = input;
            for &predecessor in graph.predecessors(block) {
                if reached[predecessor] && !queued[predecessor] {
                    queued[predecessor] = true;
                    work.push_back(predecessor);
                }
            }
        }
    }
    (inputs, outputs)
}

fn sweep_liveness<const WORDS: usize>(
    graph: &Graph,
    order: &[usize],
    uses: &[[u64; WORDS]],
    defs: &[[u64; WORDS]],
    acyclic: bool,
) -> (Vec<[u64; WORDS]>, Vec<[u64; WORDS]>) {
    let mut input = vec![[0; WORDS]; graph.len()];
    let mut output = input.clone();
    loop {
        let mut changed = false;
        for &block in order.iter().rev() {
            let mut out = [0; WORDS];
            for &target in graph.successors(block) {
                for (word, &bits) in out.iter_mut().zip(&input[target]) {
                    *word |= bits;
                }
            }
            let inn = std::array::from_fn(|w| uses[block][w] | out[w] & !defs[block][w]);
            changed |= input[block] != inn || output[block] != out;
            input[block] = inn;
            output[block] = out;
        }
        if acyclic || !changed {
            return (input, output);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random(state: &mut u64) -> usize {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state as usize
    }

    fn reachable(g: &Graph, root: usize, excluded: usize) -> Vec<bool> {
        let mut seen = vec![false; g.len()];
        if root >= g.len() || root == excluded {
            return seen;
        }
        seen[root] = true;
        let mut stack = vec![root];
        while let Some(b) = stack.pop() {
            for &s in g.successors(b) {
                if s != excluded && !seen[s] {
                    seen[s] = true;
                    stack.push(s);
                }
            }
        }
        seen
    }

    // Removing d disconnects b precisely when d dominates b. This oracle
    // does not use DFS numbers, semidominators, or the implementation's tree.
    fn reference_idoms(g: &Graph, root: usize) -> Vec<usize> {
        let seen = reachable(g, root, UNREACHABLE);
        let without: Vec<_> = (0..g.len()).map(|d| reachable(g, root, d)).collect();
        (0..g.len())
            .map(|b| {
                if !seen[b] {
                    return UNREACHABLE;
                }
                if b == root {
                    return root;
                }
                let strict: Vec<_> = (0..g.len())
                    .filter(|&d| d != b && seen[d] && !without[d][b])
                    .collect();
                *strict
                    .iter()
                    .find(|&&d| strict.iter().all(|&other| other == d || !without[other][d]))
                    .unwrap()
            })
            .collect()
    }

    fn check(g: &Graph, root: usize) {
        assert_eq!(g.immediate_dominators(root), reference_idoms(g, root));
        let order = g.reverse_postorder(root);
        let seen = reachable(g, root, UNREACHABLE);
        assert_eq!(order.len(), seen.iter().filter(|&&b| b).count());
        for (b, &s) in seen.iter().enumerate() {
            assert_eq!(order.contains(&b), s);
        }
    }

    #[test]
    fn every_directed_graph_of_up_to_four_blocks_matches_vertex_removal() {
        for n in 1..=4 {
            for bits in 0u64..(1 << (n * n)) {
                let g = Graph::new(n, |b| (0..n).filter(move |&s| bits >> (b * n + s) & 1 != 0));
                check(&g, 0);
            }
        }
    }

    #[test]
    fn random_graphs_with_duplicates_and_nonzero_roots_match_reference() {
        let mut state = 0x7a69_e32f_938c_1111;
        for n in [2, 3, 8, 17, 32, 64, 65, 97, 128] {
            for _ in 0..80 {
                let mut edges = vec![Vec::new(); n];
                for list in &mut edges {
                    for _ in 0..random(&mut state) % 5 {
                        list.push(random(&mut state) % n);
                    }
                }
                let g = Graph::new(n, |b| edges[b].iter().copied());
                check(&g, random(&mut state) % n);
            }
        }
    }

    #[test]
    fn empty_graph_and_missing_root_are_empty_analyses() {
        let g = Graph::new(0, |_| []);
        assert!(g.immediate_dominators(0).is_empty());
        assert!(g.reverse_postorder(0).is_empty());
        assert!(g.components(&[]).is_empty());
        let g = Graph::new(2, |_| []);
        assert_eq!(g.immediate_dominators(2), [UNREACHABLE; 2]);
    }

    #[test]
    fn deep_control_flow_uses_no_recursive_host_stack() {
        let count = 100_000;
        let g = Graph::new(count, |b| (b + 1 < count).then_some(b + 1));
        let d = g.immediate_dominators(0);
        assert_eq!(d[0], 0);
        for (b, &parent) in d.iter().enumerate().skip(1) {
            assert_eq!(parent, b - 1);
        }
        assert_eq!(g.reverse_postorder(0), (0..count).collect::<Vec<_>>());
        assert_eq!(g.components(&vec![true; count]).len(), count);
    }

    #[test]
    fn induced_components_match_mutual_reachability() {
        let mut state = 0x1111_aaaa_9876_bcde;
        for n in [1, 3, 8, 32] {
            for _ in 0..100 {
                let mask: Vec<_> = (0..n).map(|_| random(&mut state) % 4 != 0).collect();
                let edges: Vec<Vec<_>> = (0..n)
                    .map(|_| {
                        (0..random(&mut state) % 5)
                            .map(|_| random(&mut state) % n)
                            .collect()
                    })
                    .collect();
                let g = Graph::new(n, |b| edges[b].iter().copied());
                let included = &mask;
                let induced = Graph::new(n, |b| {
                    edges[b]
                        .iter()
                        .copied()
                        .filter(move |&s| included[b] && included[s])
                });
                let reach: Vec<_> = (0..n)
                    .map(|b| reachable(&induced, b, UNREACHABLE))
                    .collect();
                let mut expected: Vec<Vec<usize>> = Vec::new();
                for b in 0..n {
                    if !mask[b] || expected.iter().any(|group| group.contains(&b)) {
                        continue;
                    }
                    expected.push(
                        (b..n)
                            .filter(|&s| mask[s] && reach[b][s] && reach[s][b])
                            .collect(),
                    );
                }
                assert_eq!(g.components(&mask), expected);
            }
        }
    }

    fn reference_live<const W: usize>(
        g: &Graph,
        order: &[usize],
        uses: &[[u64; W]],
        defs: &[[u64; W]],
    ) -> (Vec<[u64; W]>, Vec<[u64; W]>) {
        let mut input = vec![[0; W]; g.len()];
        let mut output = input.clone();
        loop {
            let mut changed = false;
            for &b in order.iter().rev() {
                let mut out = [0; W];
                for &s in g.successors(b) {
                    for w in 0..W {
                        out[w] |= input[s][w];
                    }
                }
                let inn = std::array::from_fn(|w| uses[b][w] | out[w] & !defs[b][w]);
                changed |= input[b] != inn || output[b] != out;
                input[b] = inn;
                output[b] = out;
            }
            if !changed {
                return (input, output);
            }
        }
    }

    #[test]
    fn worklist_liveness_matches_full_sweeps_with_loops_and_unreachable_blocks() {
        let mut state = 0xbadc_77bb_eeee_1234;
        for n in [1, 2, 8, 31, 97] {
            for _ in 0..100 {
                let edges: Vec<Vec<_>> = (0..n)
                    .map(|_| {
                        (0..random(&mut state) % 4)
                            .map(|_| random(&mut state) % n)
                            .collect()
                    })
                    .collect();
                let g = Graph::new(n, |b| edges[b].iter().copied());
                let uses: Vec<[u64; 9]> = (0..n)
                    .map(|_| {
                        std::array::from_fn(|_| {
                            random(&mut state) as u64 & random(&mut state) as u64
                        })
                    })
                    .collect();
                let defs: Vec<[u64; 9]> = (0..n)
                    .map(|_| std::array::from_fn(|_| random(&mut state) as u64))
                    .collect();
                let order = g.reverse_postorder(0);
                assert_eq!(
                    liveness(&g, &order, &uses, &defs),
                    reference_live(&g, &order, &uses, &defs)
                );
            }
        }
    }
}
