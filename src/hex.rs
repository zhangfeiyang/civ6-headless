//! Civilization VI hex-grid mathematics (odd-r offset coordinates with cylindrical X-wrap).
//!
//! Matches Civilization VI's map coordinate convention where row `y = 0` is the south pole,
//! odd rows are shifted +0.5 hex east, and X wraps horizontally modulo `width`.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HexCoord {
    pub x: i32,
    pub y: i32,
}

impl HexCoord {
    #[inline]
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    /// Convert odd-r offset coordinates to cube coordinates `(q, r, s)`.
    #[inline]
    pub fn to_cube(self) -> (i32, i32, i32) {
        let q = self.x - ((self.y - (self.y & 1)) >> 1);
        let r = self.y;
        let s = -q - r;
        (q, r, s)
    }

    #[inline]
    pub fn from_cube(q: i32, r: i32) -> Self {
        let x = q + ((r - (r & 1)) >> 1);
        Self { x, y: r }
    }
}

/// Normalize X for cylindrical horizontal wrapping.
#[inline]
pub fn wrap_x(x: i32, width: i32) -> i32 {
    ((x % width) + width) % width
}

/// Shortest hex distance on a horizontally wrapping cylindrical map (Civ 6 standard).
pub fn hex_distance(a: HexCoord, b: HexCoord, map_w: i32, wrap_horizontal: bool) -> i32 {
    let direct = raw_hex_distance(a, b);
    if !wrap_horizontal {
        return direct;
    }
    let left = raw_hex_distance(a, HexCoord::new(b.x - map_w, b.y));
    let right = raw_hex_distance(a, HexCoord::new(b.x + map_w, b.y));
    direct.min(left).min(right)
}

#[inline]
fn raw_hex_distance(a: HexCoord, b: HexCoord) -> i32 {
    let (aq, ar, as_) = a.to_cube();
    let (bq, br, bs) = b.to_cube();
    ((aq - bq).abs() + (ar - br).abs() + (as_ - bs).abs()) / 2
}

/// Return the up-to-6 valid neighboring hex coordinates (Civ 6 odd-r offset).
pub fn neighbors(c: HexCoord, map_w: i32, map_h: i32, wrap_horizontal: bool) -> Vec<HexCoord> {
    // Odd-r neighbor deltas (E, NE, NW, W, SW, SE)
    const EVEN_ROW: [(i32, i32); 6] = [(1, 0), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1)];
    const ODD_ROW: [(i32, i32); 6] = [(1, 0), (1, 1), (0, 1), (-1, 0), (0, -1), (1, -1)];

    let deltas = if (c.y & 1) == 0 { &EVEN_ROW } else { &ODD_ROW };
    let mut out = Vec::with_capacity(6);
    for &(dx, dy) in deltas {
        let ny = c.y + dy;
        if ny < 0 || ny >= map_h {
            continue;
        }
        let nx = if wrap_horizontal {
            wrap_x(c.x + dx, map_w)
        } else {
            let raw = c.x + dx;
            if raw < 0 || raw >= map_w {
                continue;
            }
            raw
        };
        out.push(HexCoord::new(nx, ny));
    }
    out
}

/// Return all valid coordinates within `radius` (inclusive) of `center`.
pub fn hex_spiral(
    center: HexCoord,
    radius: i32,
    map_w: i32,
    map_h: i32,
    wrap_horizontal: bool,
) -> Vec<HexCoord> {
    let mut visited = HashSet::new();
    let mut out = Vec::new();
    let mut frontier = vec![center];
    visited.insert(center);
    out.push(center);

    for _ in 0..radius {
        let mut next = Vec::new();
        for cur in frontier {
            for nb in neighbors(cur, map_w, map_h, wrap_horizontal) {
                if visited.insert(nb) {
                    out.push(nb);
                    next.push(nb);
                }
            }
        }
        frontier = next;
    }
    out
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct PathNode {
    f_cost: i32,
    g_cost: i32,
    coord: HexCoord,
}

impl Ord for PathNode {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f_cost
            .cmp(&self.f_cost)
            .then_with(|| other.g_cost.cmp(&self.g_cost))
    }
}

impl PartialOrd for PathNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Generic A* pathfinder returning the full path from `start` (exclusive) to `goal` (inclusive).
/// `step_cost(from, to)` returns `Some(cost_hundredths)` if passable or `None` if impassable.
pub fn find_path<F>(
    start: HexCoord,
    goal: HexCoord,
    map_w: i32,
    map_h: i32,
    wrap_horizontal: bool,
    max_steps: usize,
    mut step_cost: F,
) -> Option<Vec<HexCoord>>
where
    F: FnMut(HexCoord, HexCoord) -> Option<i32>,
{
    if start == goal {
        return Some(Vec::new());
    }
    let mut open = BinaryHeap::new();
    let mut came_from: HashMap<HexCoord, HexCoord> = HashMap::new();
    let mut g_score: HashMap<HexCoord, i32> = HashMap::new();

    g_score.insert(start, 0);
    open.push(PathNode {
        f_cost: hex_distance(start, goal, map_w, wrap_horizontal) * 100,
        g_cost: 0,
        coord: start,
    });

    let mut expanded = 0usize;
    while let Some(cur) = open.pop() {
        if cur.coord == goal {
            let mut path = Vec::new();
            let mut node = goal;
            while node != start {
                path.push(node);
                node = came_from[&node];
            }
            path.reverse();
            return Some(path);
        }
        expanded += 1;
        if expanded > max_steps {
            break;
        }
        if cur.g_cost > *g_score.get(&cur.coord).unwrap_or(&i32::MAX) {
            continue;
        }
        for nb in neighbors(cur.coord, map_w, map_h, wrap_horizontal) {
            if let Some(cost) = step_cost(cur.coord, nb) {
                let tentative_g = cur.g_cost + cost.max(1);
                if tentative_g < *g_score.get(&nb).unwrap_or(&i32::MAX) {
                    came_from.insert(nb, cur.coord);
                    g_score.insert(nb, tentative_g);
                    let h = hex_distance(nb, goal, map_w, wrap_horizontal) * 100;
                    open.push(PathNode {
                        f_cost: tentative_g + h,
                        g_cost: tentative_g,
                        coord: nb,
                    });
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wrap_distance_and_neighbors() {
        let a = HexCoord::new(0, 10);
        let b = HexCoord::new(43, 10);
        assert_eq!(hex_distance(a, b, 44, true), 1);
        assert_eq!(hex_distance(a, b, 44, false), 43);

        let nbs = neighbors(HexCoord::new(0, 10), 44, 26, true);
        assert_eq!(nbs.len(), 6);
        assert!(nbs.contains(&HexCoord::new(43, 10)));
        assert!(nbs.contains(&HexCoord::new(1, 10)));
    }
}
