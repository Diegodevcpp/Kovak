//! CPU benchmark; can also be compiled directly with rustc -O --edition 2024.
#[allow(dead_code)]
#[path = "../src/control_flow.rs"]
mod control_flow;
use control_flow::Graph;
use std::hint::black_box;
use std::time::Instant;

fn previous(edges: &[Vec<usize>]) -> Vec<usize> {
    let n = edges.len();
    let mut seen = vec![false; n];
    let mut post = Vec::new();
    let mut stack = vec![(0, 0)];
    seen[0] = true;
    while let Some((block, next)) = stack.last_mut() {
        if let Some(&target) = edges[*block].get(*next) {
            *next += 1;
            if !seen[target] {
                seen[target] = true;
                stack.push((target, 0));
            }
        } else {
            post.push(*block);
            stack.pop();
        }
    }
    post.reverse();
    let mut number = vec![usize::MAX; n];
    let mut preds = vec![Vec::new(); n];
    for (i, &b) in post.iter().enumerate() {
        number[b] = i;
        for &s in &edges[b] {
            preds[s].push(b);
        }
    }
    let mut idom = vec![usize::MAX; n];
    idom[0] = 0;
    loop {
        let mut changed = false;
        for &b in &post[1..] {
            let mut new = usize::MAX;
            for &p in &preds[b] {
                if idom[p] == usize::MAX {
                    continue;
                }
                if new == usize::MAX {
                    new = p;
                    continue;
                }
                let (mut x, mut y) = (p, new);
                while x != y {
                    while number[x] > number[y] {
                        x = idom[x];
                    }
                    while number[y] > number[x] {
                        y = idom[y];
                    }
                }
                new = x;
            }
            if idom[b] != new {
                idom[b] = new;
                changed = true;
            }
        }
        if !changed {
            return idom;
        }
    }
}

fn reference_live(
    edges: &[Vec<usize>],
    order: &[usize],
    uses: &[[u64; 9]],
    defs: &[[u64; 9]],
) -> (Vec<[u64; 9]>, Vec<[u64; 9]>) {
    let mut input = vec![[0; 9]; edges.len()];
    let mut output = input.clone();
    loop {
        let mut changed = false;
        for &b in order.iter().rev() {
            let mut out = [0; 9];
            for &s in &edges[b] {
                for w in 0..9 {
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

fn median(mut run: impl FnMut()) -> f64 {
    run();
    let mut samples = Vec::new();
    for _ in 0..7 {
        let start = Instant::now();
        for _ in 0..100 {
            run();
        }
        samples.push(start.elapsed().as_nanos() as f64 / 100.0);
    }
    samples.sort_by(f64::total_cmp);
    samples[3]
}

fn main() {
    println!("analysis,shape,blocks,previous_ns,current_ns");
    for n in [16, 256, 2048] {
        for shape in ["chain", "diamonds", "crossed_loops"] {
            let edges: Vec<Vec<usize>> = (0..n)
                .map(|b| {
                    let mut next = Vec::new();
                    if b + 1 < n {
                        next.push(b + 1);
                    }
                    if shape == "diamonds" && b % 4 == 0 && b + 3 < n {
                        next.push(b + 3);
                    }
                    if shape == "crossed_loops" {
                        if b % 5 == 0 && b + 7 < n {
                            next.push(b + 7);
                        }
                        if b >= 13 && b % 7 == 0 {
                            next.push(b - 13);
                        }
                    }
                    next
                })
                .collect();
            let graph = Graph::new(n, |b| edges[b].iter().copied());
            assert_eq!(previous(&edges), graph.immediate_dominators(0));
            let before = median(|| {
                black_box(previous(black_box(&edges)));
            });
            let after = median(|| {
                let g = Graph::new(n, |b| edges[b].iter().copied());
                black_box(g.immediate_dominators(0));
            });
            println!("dominators,{shape},{n},{before:.1},{after:.1}");
            let order = graph.reverse_postorder(0);
            let uses: Vec<_> = (0..n)
                .map(|b| std::array::from_fn(|w| 1u64 << ((b + w) % 64)))
                .collect();
            let defs = vec![[0; 9]; n];
            assert_eq!(
                reference_live(&edges, &order, &uses, &defs),
                control_flow::liveness(&graph, &order, &uses, &defs)
            );
            let before = median(|| {
                black_box(reference_live(&edges, &order, &uses, &defs));
            });
            let after = median(|| {
                let g = Graph::new(n, |b| edges[b].iter().copied());
                black_box(control_flow::liveness(&g, &order, &uses, &defs));
            });
            println!("liveness,{shape},{n},{before:.1},{after:.1}");
        }
    }
}
