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
        let q = xyz(p)?;
        let (k, r) = match search {
            Search::Nearest(0) => return Ok(vec![]),
            Search::Nearest(k) => (k, f64::INFINITY),
            Search::Within(r) if r.is_finite() && r >= 0. => (usize::MAX, r),
            _ => return Err("expected a finite nonnegative radius in metres".into()),
        };
        // For nonnegative distances, IEEE bits order the same way as distances.
        let mut heap = BinaryHeap::<(u64, usize)>::new();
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
                if d <= r {
                    let pair = (d.to_bits(), i);
                    if h.len() < k {
                        h.push(pair)
                    } else if pair < *h.peek().unwrap() {
                        *h.peek_mut().unwrap() = pair
                    }
                }
            },
        );
        Ok(heap
            .into_sorted_vec()
            .into_iter()
            .map(|(d, i)| (i, f64::from_bits(d)))
            .collect())
    }
    pub fn join(&self, queries: &[Point], search: Search) -> Result<Vec<Vec<(usize, f64)>>> {
        queries.par_iter().map(|&p| self.query(p, search)).collect()
    }
}
