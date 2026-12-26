// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Places a schema's tables so that it reads from left to right: what is
//! referred to stands left of what refers to it, with few lines crossing.
//! The same schema is always laid out the same way.

const GAP_X: f64 = 90.0;
const GAP_Y: f64 = 28.0;
/// Between groups that have nothing to do with each other.
const GROUPS: f64 = 70.0;

struct Graph<'a> {
    sizes: &'a [(f64, f64)],
    /// Those a table refers to, and those that refer to it.
    to: Vec<Vec<usize>>,
    from: Vec<Vec<usize>>,
}

/// Around the tables of one schema, and above them for its name.
const FRAME: f64 = 24.0;
const FRAME_HEAD: f64 = 28.0;

/// As `layout`, each of `groups` (one number a table) by itself, so that a
/// frame around one has no table of another in it.
pub fn grouped(sizes: &[(f64, f64)], links: &[(usize, usize)], groups: &[usize]) -> Vec<(f64, f64)> {
    let mut all: Vec<usize> = groups.to_vec();
    all.sort_unstable();
    all.dedup();
    if all.len() < 2 || groups.len() != sizes.len() {
        return layout(sizes, links);
    }
    let mut place = vec![(0.0, 0.0); sizes.len()];
    let mut boxes = Vec::new();
    for g in all {
        let own: Vec<usize> = (0..sizes.len()).filter(|&i| groups[i] == g).collect();
        let at = |i: usize| own.iter().position(|&o| o == i);
        let inner: Vec<_> = links.iter().filter_map(|&(a, b)| Some((at(a)?, at(b)?))).collect();
        let sizes: Vec<_> = own.iter().map(|&i| sizes[i]).collect();
        let (mut w, mut h) = (0f64, 0f64);
        for ((&i, (x, y)), size) in own.iter().zip(layout(&sizes, &inner)).zip(&sizes) {
            place[i] = (x + FRAME, y + FRAME + FRAME_HEAD);
            (w, h) = (w.max(x + size.0), h.max(y + size.1));
        }
        boxes.push((own, w + 2.0 * FRAME, h + 2.0 * FRAME + FRAME_HEAD));
    }
    // In rows, about as wide as they are high.
    let area: f64 = boxes.iter().map(|b| (b.1 + GROUPS) * (b.2 + GROUPS)).sum();
    let wide = boxes.iter().map(|b| b.1).fold((area * 1.6).sqrt(), f64::max);
    let (mut x, mut y, mut high) = (0.0, 0.0, 0f64);
    for (own, w, h) in boxes {
        if x > 0.0 && x + w > wide {
            (x, y, high) = (0.0, y + high + GROUPS, 0.0);
        }
        for i in own {
            place[i] = (place[i].0 + x, place[i].1 + y);
        }
        x += w + GROUPS;
        high = high.max(h);
    }
    place
}

/// The top left corner of each table; `links` go from the one that refers.
pub fn layout(sizes: &[(f64, f64)], links: &[(usize, usize)]) -> Vec<(f64, f64)> {
    let n = sizes.len();
    let mut g = Graph { sizes, to: vec![Vec::new(); n], from: vec![Vec::new(); n] };
    for &(a, b) in links {
        if a < n && b < n && a != b && !g.to[a].contains(&b) {
            g.to[a].push(b);
            g.from[b].push(a);
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut seen = vec![false; n];
    let mut alone = Vec::new();
    for i in 0..n {
        if seen[i] {
            continue;
        }
        seen[i] = true;
        let mut group = vec![i];
        let mut at = 0;
        while at < group.len() {
            let v = group[at];
            for &w in g.to[v].iter().chain(&g.from[v]) {
                if !seen[w] {
                    seen[w] = true;
                    group.push(w);
                }
            }
            at += 1;
        }
        if group.len() == 1 { alone.push(i) } else { groups.push(group) }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
    let mut place = vec![(0.0, 0.0); n];
    let mut boxes: Vec<(Vec<usize>, f64, f64)> = groups
        .into_iter()
        .map(|group| {
            let (w, h) = arrange(&g, &group, &mut place);
            (group, w, h)
        })
        .collect();
    boxes.extend(alone.into_iter().map(|i| (vec![i], sizes[i].0, sizes[i].1)));

    // The groups in rows, about as wide as a screen is to its height.
    let area: f64 = boxes.iter().map(|b| (b.1 + GROUPS) * (b.2 + GROUPS)).sum();
    let width = (area * 1.6).sqrt().max(boxes.iter().map(|b| b.1).fold(0.0, f64::max));
    let (mut x, mut y, mut tall) = (0.0, 0.0, 0.0_f64);
    for (group, w, h) in boxes {
        if x > 0.0 && x + w > width {
            (x, y, tall) = (0.0, y + tall + GROUPS, 0.0);
        }
        for i in group {
            place[i].0 += x;
            place[i].1 += y;
        }
        x += w + GROUPS;
        tall = tall.max(h);
    }
    place
}

/// Places one connected group from (0, 0) on; its width and height.
fn arrange(g: &Graph, group: &[usize], place: &mut [(f64, f64)]) -> (f64, f64) {
    let n = g.sizes.len();
    // Without the links that close a circle.
    let mut mark = vec![0u8; n];
    let mut order = Vec::new();
    let mut back = std::collections::HashSet::new();
    for &start in group {
        if mark[start] != 0 {
            continue;
        }
        mark[start] = 1;
        let mut stack = vec![(start, 0)];
        while let Some((v, next)) = stack.last_mut() {
            match g.to[*v].get(*next) {
                Some(&w) => {
                    *next += 1;
                    match mark[w] {
                        0 => {
                            mark[w] = 1;
                            stack.push((w, 0));
                        }
                        1 => _ = back.insert((*v, w)),
                        _ => {}
                    }
                }
                None => {
                    mark[*v] = 2;
                    order.push(*v);
                    stack.pop();
                }
            }
        }
    }
    // Each right of all it refers to; `order` has those first.
    let mut rank = vec![0usize; n];
    for &v in &order {
        rank[v] =
            g.to[v].iter().filter(|w| !back.contains(&(v, **w))).map(|&w| rank[w] + 1).max().unwrap_or(0);
    }
    // What nothing holds on the left comes next to those that refer to it.
    for &v in order.iter().rev() {
        let near = g.from[v].iter().filter(|w| !back.contains(&(**w, v))).map(|&w| rank[w]).min();
        if let Some(r) = near
            && r > rank[v] + 1
        {
            rank[v] = r - 1;
        }
    }

    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); group.iter().map(|&v| rank[v]).max().unwrap_or(0) + 1];
    for &v in group {
        layers[rank[v]].push(v);
    }
    layers.retain(|l| !l.is_empty());

    // Few crossings: each by the middle of its neighbours, back and forth.
    let mut spot = vec![0.0; n];
    let number = |l: &[usize], spot: &mut [f64]| {
        let all = l.len() as f64;
        for (i, &v) in l.iter().enumerate() {
            spot[v] = (i as f64 + 0.5) / all;
        }
    };
    for l in &layers {
        number(l, &mut spot);
    }
    for sweep in 0..12 {
        let mut one = |l: &mut Vec<usize>| {
            let mut keyed: Vec<(f64, usize)> = l
                .iter()
                .map(|&v| {
                    let near = if sweep % 2 == 0 { &g.to[v] } else { &g.from[v] };
                    let sum: f64 = near.iter().map(|&w| spot[w]).sum();
                    (if near.is_empty() { spot[v] } else { sum / near.len() as f64 }, v)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            *l = keyed.into_iter().map(|k| k.1).collect();
            number(l, &mut spot);
        };
        if sweep % 2 == 0 {
            layers.iter_mut().for_each(&mut one);
        } else {
            layers.iter_mut().rev().for_each(&mut one);
        }
    }

    // A layer much taller than the whole should be stands in several columns.
    let area: f64 = group.iter().map(|&v| (g.sizes[v].0 + GAP_X) * (g.sizes[v].1 + GAP_Y)).sum();
    let tallest = group.iter().map(|&v| g.sizes[v].1).fold(0.0, f64::max);
    let most = (area / 1.2).sqrt().max(tallest).max(500.0);
    let mut columns: Vec<Vec<usize>> = Vec::new();
    for l in layers {
        let tall: f64 = l.iter().map(|&v| g.sizes[v].1 + GAP_Y).sum();
        let parts = (tall / most).ceil().max(1.0);
        let (mut one, mut h) = (Vec::new(), 0.0);
        for v in l {
            if h > 0.0 && h + g.sizes[v].1 / 2.0 > tall / parts {
                columns.push(std::mem::take(&mut one));
                h = 0.0;
            }
            h += g.sizes[v].1 + GAP_Y;
            one.push(v);
        }
        columns.push(one);
    }

    // Down the columns: near the middle of the neighbours, none on another.
    let mut x = 0.0;
    for c in &columns {
        let mut y = 0.0;
        for &v in c {
            place[v] = (x, y);
            y += g.sizes[v].1 + GAP_Y;
        }
        x += c.iter().map(|&v| g.sizes[v].0).fold(0.0, f64::max) + GAP_X;
    }
    for round in 0..16 {
        let forth = round % 2 == 0;
        for i in 0..columns.len() {
            let c = &columns[if forth { i } else { columns.len() - 1 - i }];
            let wish: Vec<f64> = c
                .iter()
                .map(|&v| {
                    let near = if forth { &g.to[v] } else { &g.from[v] };
                    let mut m: Vec<f64> = near.iter().map(|&w| place[w].1 + g.sizes[w].1 / 2.0).collect();
                    m.sort_by(f64::total_cmp);
                    let half = g.sizes[v].1 / 2.0;
                    if m.is_empty() {
                        place[v].1
                    } else {
                        (m[(m.len() - 1) / 2] + m[m.len() / 2]) / 2.0 - half
                    }
                })
                .collect();
            settle(c, &wish, g.sizes, place);
        }
    }
    let top = group.iter().map(|&v| place[v].1).fold(f64::INFINITY, f64::min);
    let mut bottom = 0.0_f64;
    for &v in group {
        place[v].1 -= top;
        bottom = bottom.max(place[v].1 + g.sizes[v].1);
    }
    (x - GAP_X, bottom)
}

/// The places nearest to the wished ones in this order: those that would
/// touch move as one, by the middle of what they wish.
fn settle(c: &[usize], wish: &[f64], sizes: &[(f64, f64)], place: &mut [(f64, f64)]) {
    // First of the block, its height, where it starts, the wishes' sum.
    let mut blocks: Vec<(usize, f64, f64, f64)> = Vec::new();
    for (i, &v) in c.iter().enumerate() {
        blocks.push((i, sizes[v].1 + GAP_Y, wish[i], wish[i]));
        while let [.., a, b] = &blocks[..] {
            if a.2 + a.1 <= b.2 {
                break;
            }
            let (na, nb) = ((b.0 - a.0) as f64, (i + 1 - b.0) as f64);
            let sum = a.3 + b.3 - nb * a.1;
            let joined = (a.0, a.1 + b.1, sum / (na + nb), sum);
            blocks.truncate(blocks.len() - 2);
            blocks.push(joined);
        }
    }
    for (k, b) in blocks.iter().enumerate() {
        let mut y = b.2;
        for &v in &c[b.0..blocks.get(k + 1).map_or(c.len(), |n| n.0)] {
            place[v].1 = y;
            y += sizes[v].1 + GAP_Y;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apart(sizes: &[(f64, f64)], p: &[(f64, f64)]) {
        for i in 0..p.len() {
            for j in 0..i {
                let clear = p[i].0 + sizes[i].0 <= p[j].0
                    || p[j].0 + sizes[j].0 <= p[i].0
                    || p[i].1 + sizes[i].1 <= p[j].1 + 0.01
                    || p[j].1 + sizes[j].1 <= p[i].1 + 0.01;
                assert!(clear, "{i} {:?} is on {j} {:?}", p[i], p[j]);
            }
        }
    }

    #[test]
    fn what_is_referred_to_is_on_the_left() {
        // customers, orders, lines, products, and one alone.
        let sizes = vec![(200.0, 100.0); 5];
        let links = [(1, 0), (2, 1), (2, 3), (2, 2)];
        let p = layout(&sizes, &links);
        assert!(p[0].0 < p[1].0 && p[1].0 < p[2].0 && p[3].0 < p[2].0, "{p:?}");
        apart(&sizes, &p);
        assert_eq!(p, layout(&sizes, &links));
        assert!(layout(&[], &[]).is_empty());
        // A circle is no trap.
        apart(&sizes, &layout(&sizes, &[(0, 1), (1, 2), (2, 0), (9, 1)]));
    }

    #[test]
    fn a_thousand_tables() {
        let mut r = 7u64;
        let mut next = |n: u64| {
            r = r.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (r >> 33) % n
        };
        let sizes: Vec<_> = (0..1000).map(|_| (150.0 + next(150) as f64, 60.0 + next(400) as f64)).collect();
        // A few that much refers to, as in life.
        let links: Vec<_> = (0..1800)
            .map(|_| (next(1000) as usize, if next(3) == 0 { next(8) } else { next(1000) } as usize))
            .collect();
        let from = std::time::Instant::now();
        let p = layout(&sizes, &links);
        assert!(from.elapsed().as_secs() < 5, "{:?}", from.elapsed());
        apart(&sizes, &p);
        let (w, h) =
            p.iter().zip(&sizes).fold((0.0f64, 0.0f64), |m, (p, s)| (m.0.max(p.0 + s.0), m.1.max(p.1 + s.1)));
        assert!(w / h < 8.0 && h / w < 8.0, "{w} x {h}");
    }
}
