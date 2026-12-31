pub use geo;
use geo::{
    Area, BooleanOps, BoundingRect, Coord, CoordsIter, MultiPolygon, Point, Relate, Validation,
};
use rayon::prelude::*;
use tree::{Bounds, Tree};
mod cells;
mod distance;
mod tree;
pub use distance::*;
pub mod io;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Clone, Copy, PartialEq)]
pub enum Boundary {
    Include,
    Exclude,
}
#[derive(Clone, Copy)]
pub enum Adjacency {
    Queen,
    Rook,
}
pub struct Csr {
    pub offsets: Vec<usize>,
    pub neighbors: Vec<usize>,
}
pub struct Intersection {
    pub source: usize,
    pub target: usize,
    pub geometry: MultiPolygon,
    pub area: f64,
    pub weight: f64,
}
fn envelope(p: &MultiPolygon) -> Bounds<2> {
    let r = p.bounding_rect().unwrap();
    Bounds {
        lo: [r.min().x, r.min().y],
        hi: [r.max().x, r.max().y],
    }
}
struct Bands {
    min: f64,
    scale: f64,
    edges: Vec<Vec<(Coord, Coord)>>,
}
impl Bands {
    fn new(p: &MultiPolygon, b: Bounds<2>) -> Self {
        let n = ((p.coords_count() as f64).sqrt().ceil() as usize).min(256);
        let mut bins = Self {
            min: b.lo[1],
            scale: n as f64 / (b.hi[1] - b.lo[1]),
            edges: vec![vec![]; n],
        };
        for ring in p.iter().flat_map(|poly| poly.rings()) {
            for line in ring.lines() {
                let (a, b) = (line.start, line.end);
                let lo = bins.index(a.y.min(b.y));
                let hi = bins.index(a.y.max(b.y));
                for bin in &mut bins.edges[lo..=hi] {
                    bin.push((a, b));
                }
            }
        }
        bins
    }
    fn index(&self, y: f64) -> usize {
        (((y - self.min) * self.scale) as usize).min(self.edges.len() - 1)
    }
    #[inline]
    fn contains(&self, p: Coord, boundary: Boundary) -> bool {
        use geo::kernels::{Kernel, Orientation, RobustKernel};
        let mut inside = false;
        for &(a, b) in &self.edges[self.index(p.y)] {
            if p.y < a.y.min(b.y) || p.y > a.y.max(b.y) || p.x > a.x.max(b.x) {
                continue;
            }
            let crosses = (a.y > p.y) != (b.y > p.y);
            if p.x < a.x.min(b.x) {
                inside ^= crosses;
                continue;
            }
            let side = RobustKernel::orient2d(a, b, p);
            if side == Orientation::Collinear {
                return boundary == Boundary::Include;
            }
            if crosses && (side == Orientation::CounterClockwise) == (b.y > a.y) {
                inside = !inside
            }
        }
        inside
    }
}

pub struct PolygonIndex {
    polygons: Vec<MultiPolygon>,
    boxes: Vec<Bounds<2>>,
    tree: Tree<2>,
    bands: Vec<Bands>,
    cells: std::sync::OnceLock<Option<cells::Cells>>,
}
impl PolygonIndex {
    pub fn new(polygons: Vec<MultiPolygon>) -> Result<Self> {
        for (id, p) in polygons.iter().enumerate() {
            if p.0.is_empty()
                || p.iter().any(|q| q.exterior().0.is_empty())
                || p.coords_iter()
                    .any(|c| !c.x.is_finite() || !c.y.is_finite())
            {
                return Err(format!("empty or nonfinite polygon {id}").into());
            }
            p.check_validation()
                .map_err(|e| format!("polygon {id}: {e}"))?;
            let a = p.unsigned_area();
            if !(a.is_finite() && a > 0.) {
                return Err(format!("invalid area for polygon {id}").into());
            }
        }
        let boxes: Vec<_> = polygons.iter().map(envelope).collect();
        let tree = Tree::pack(boxes.clone(), |i| {
            std::array::from_fn(|j| boxes[i].lo[j].midpoint(boxes[i].hi[j]))
        });
        let bands = polygons
            .par_iter()
            .zip(&boxes)
            .map(|(p, &b)| Bands::new(p, b))
            .collect();
        Ok(Self {
            polygons,
            boxes,
            tree,
            bands,
            cells: Default::default(),
        })
    }
    pub fn extent(&self) -> Option<[f64; 4]> {
        self.boxes
            .iter()
            .copied()
            .reduce(|a, b| a.union(&b))
            .map(|b| [b.lo[0], b.lo[1], b.hi[0], b.hi[1]])
    }
    pub fn matches(&self, p: Point, boundary: Boundary, mut emit: impl FnMut(usize)) {
        let xy = [p.x(), p.y()];
        self.tree.query(Bounds { lo: xy, hi: xy }, |i| {
            if self.bands[i].contains(p.0, boundary) {
                emit(i)
            }
        })
    }
    pub fn join(&self, points: &[Point], boundary: Boundary) -> Vec<(usize, usize)> {
        let Some([xmin, ymin, xmax, ymax]) = self.extent() else {
            return Vec::new();
        };
        let cells = if points.len() >= 16384 {
            self.cells
                .get_or_init(|| cells::Cells::build(&self.polygons, &self.boxes, &self.bands))
                .as_ref()
        } else {
            self.cells.get().and_then(Option::as_ref)
        };
        let span = [(xmax - xmin) / 8., (ymax - ymin) / 8.];
        const CHUNK: usize = 2048;
        points
            .par_chunks(CHUNK)
            .enumerate()
            .flat_map_iter(|(chunk, ps)| {
                let mut out = Vec::with_capacity(ps.len());
                if let Some(cells) = cells {
                    for (i, &p) in ps.iter().enumerate() {
                        let mut emit = |j| out.push((chunk * CHUNK + i, j));
                        if !cells.lookup(p.0, &mut emit) {
                            self.matches(p, boundary, emit);
                        }
                    }
                    return out;
                }
                // Nearby observations can reuse a single tree traversal. Bound the
                // candidate buffer and fall back to independent probes for dense tiles.
                for (block, group) in ps.chunks(32).enumerate() {
                    let base = chunk * CHUNK + block * 32;
                    let xy = [group[0].x(), group[0].y()];
                    let mut tile = Bounds { lo: xy, hi: xy };
                    let mut local = true;
                    for p in &group[1..] {
                        let xy = [p.x(), p.y()];
                        tile = tile.union(&Bounds { lo: xy, hi: xy });
                        if tile.hi[0] - tile.lo[0] > span[0] || tile.hi[1] - tile.lo[1] > span[1] {
                            local = false;
                            break;
                        }
                    }
                    let mut candidates = [0; 16];
                    let mut n = 0;
                    if local {
                        self.tree.query(tile, |j| {
                            if n < candidates.len() {
                                candidates[n] = j;
                                n += 1
                            } else {
                                local = false
                            }
                        });
                    }
                    if !local {
                        for (i, &p) in group.iter().enumerate() {
                            self.matches(p, boundary, |j| out.push((base + i, j)));
                        }
                        continue;
                    }
                    if n == 0 {
                        continue;
                    }
                    for (i, &p) in group.iter().enumerate() {
                        let xy = [p.x(), p.y()];
                        for &j in &candidates[..n] {
                            if self.boxes[j].overlaps(&Bounds { lo: xy, hi: xy })
                                && self.bands[j].contains(p.0, boundary)
                            {
                                out.push((base + i, j))
                            }
                        }
                    }
                }
                out
            })
            .collect()
    }
    pub fn overlay(&self, targets: &Self) -> Vec<Intersection> {
        self.polygons
            .par_iter()
            .enumerate()
            .flat_map_iter(|(source, p)| {
                let mut out = Vec::new();
                let total = p.unsigned_area();
                targets.tree.query(self.boxes[source], |target| {
                    let a = self.boxes[source];
                    let b = targets.boxes[target];
                    if (0..2).any(|i| a.hi[i] <= b.lo[i] || b.hi[i] <= a.lo[i]) {
                        return;
                    }
                    let other = &targets.polygons[target];
                    let geometry = if p == other {
                        p.clone()
                    } else {
                        p.intersection(other)
                    };
                    let area = geometry.unsigned_area();
                    if area > 0. {
                        out.push(Intersection {
                            source,
                            target,
                            geometry,
                            area,
                            weight: area / total,
                        });
                    }
                });
                out
            })
            .collect()
    }
    pub fn contiguity(&self, mode: Adjacency) -> Csr {
        let edges: Vec<_> = self
            .polygons
            .par_iter()
            .enumerate()
            .flat_map_iter(|(i, p)| {
                let mut out = vec![];
                self.tree.query(self.boxes[i], |j| {
                    if j > i {
                        let rel = p.relate(&self.polygons[j]);
                        if rel.is_touches()
                            && (matches!(mode, Adjacency::Queen)
                                || rel.matches("F***1****").unwrap())
                        {
                            out.push((i, j));
                            out.push((j, i))
                        }
                    }
                });
                out
            })
            .collect();
        let mut offsets = vec![0; self.polygons.len() + 1];
        for &(i, _) in &edges {
            offsets[i + 1] += 1
        }
        for i in 1..offsets.len() {
            offsets[i] += offsets[i - 1]
        }
        let mut cursor = offsets.clone();
        let mut neighbors = vec![0; edges.len()];
        for (i, j) in edges {
            neighbors[cursor[i]] = j;
            cursor[i] += 1
        }
        for pair in offsets.windows(2) {
            neighbors[pair[0]..pair[1]].sort_unstable()
        }
        Csr { offsets, neighbors }
    }
}
