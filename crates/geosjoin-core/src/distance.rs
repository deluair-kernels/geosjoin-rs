use crate::{Bounds, Point, Result, Tree};
use geo::{Distance, Geodesic};
use rayon::prelude::*;
use std::collections::BinaryHeap;

fn xyz(p: Point) -> Result<[f64; 3]> {
    if !(-180.0..=180.).contains(&p.x()) || !(-90.0..=90.).contains(&p.y()) {
        return Err("expected longitude, latitude in degrees".into());
    }
    let (s, c) = p.y().to_radians().sin_cos();
    let (u, v) = p.x().to_radians().sin_cos();
    Ok([c * v, c * u, s])
}

pub struct GeodesicIndex {
    points: Vec<Point>,
    tree: Tree<3>,
}
#[derive(Clone, Copy)]
pub enum Search {
    Nearest(usize),
    Within(f64),
}
impl GeodesicIndex {
    pub fn new(points: Vec<Point>) -> Result<Self> {
        let boxes = points
            .iter()
            .map(|&p| {
                let lo = xyz(p)?;
                Ok(Bounds { lo, hi: lo })
            })
            .collect::<Result<Vec<_>>>()?;
        let tree = Tree::pack(boxes, |i| [points[i].x(), points[i].y()]);
        Ok(Self { points, tree })
    }
    pub fn query(&self, p: Point, search: Search) -> Result<Vec<(usize, f64)>> {
        self.probe(p, search.limits()?)
    }
    fn probe(&self, p: Point, (k, r): (usize, f64)) -> Result<Vec<(usize, f64)>> {
        let q = xyz(p)?;
        if k == 0 {
            return Ok(vec![]);
        }
        // Nonnegative distance bits sort in the same order as their values.
        let mut heap = BinaryHeap::<(u64, usize)>::with_capacity(if r.is_finite() {
            0
        } else {
            k.min(self.points.len())
        });
        let mut within = Vec::new();
        self.tree.near(
            q,
            &mut heap,
            |h| {
                let limit = if h.len() == k {
                    f64::from_bits(h.peek().unwrap().0)
                } else {
                    r
                };
                // The WGS84 metric dominates a sphere of radius a(1-f)^2.
                // Chord length is no larger than arc length. Round the bound outward.
                let radius = 6378137.0 * (1.0_f64 - 1.0 / 298.257223563).powi(2);
                (limit / radius + 32. * f64::EPSILON).powi(2)
            },
            |h, i| {
                let d = Geodesic.distance(p, self.points[i]).abs();
                if r.is_finite() {
                    if d <= r {
                        within.push((i, d));
                    }
                } else {
                    let pair = (d.to_bits(), i);
                    if h.len() < k {
                        h.push(pair)
                    } else if pair < *h.peek().unwrap() {
                        *h.peek_mut().unwrap() = pair
                    }
                }
            },
        );
        if r.is_finite() {
            within.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            return Ok(within);
        }
        Ok(heap
            .into_sorted_vec()
            .into_iter()
            .map(|(d, i)| (i, f64::from_bits(d)))
            .collect())
    }
    pub fn join(&self, queries: &[Point], search: Search) -> Result<Vec<Vec<(usize, f64)>>> {
        let limits = search.limits()?;
        queries.par_iter().map(|&p| self.probe(p, limits)).collect()
    }
}

impl Search {
    fn limits(self) -> Result<(usize, f64)> {
        match self {
            Self::Nearest(k) => Ok((k, f64::INFINITY)),
            Self::Within(r) if r.is_finite() && r >= 0. => Ok((usize::MAX, r)),
            _ => Err("expected a finite nonnegative radius in metres".into()),
        }
    }
}
