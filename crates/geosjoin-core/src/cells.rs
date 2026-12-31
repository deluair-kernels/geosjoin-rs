use super::{Bands, Boundary, Bounds};
use geo::{BooleanOps, Coord, MultiPolygon};

const SIDE: usize = 1024;
const EMPTY: u32 = u32::MAX;
const PROBE: u32 = EMPTY - 1;

/// A cell may bypass the tree only if it has no edge and at most one owner.
pub(super) struct Cells {
    extent: Bounds<2>,
    scale: [f64; 2],
    owners: Vec<u32>,
}

impl Cells {
    fn bin(&self, axis: usize, v: f64) -> usize {
        (((v - self.extent.lo[axis]) * self.scale[axis]) as usize).min(SIDE - 1)
    }

    pub fn build(polygons: &[MultiPolygon], boxes: &[Bounds<2>], bands: &[Bands]) -> Option<Self> {
        let extent = boxes.iter().copied().reduce(|a, b| a.union(&b))?;
        let scale = std::array::from_fn(|i| SIDE as f64 / (extent.hi[i] - extent.lo[i]));
        if polygons.len() >= PROBE as usize || scale.iter().any(|s| !s.is_finite() || *s <= 0.) {
            return None;
        }
        let mut cells = Self {
            extent,
            scale,
            owners: vec![EMPTY; SIDE * SIDE],
        };
        // Cap work on heavily overlapping layers or long diagonal edges.
        let mut budget = 16 * SIDE * SIDE;
        let mut touched = vec![false; SIDE * SIDE];
        for (id, poly) in polygons.iter().enumerate() {
            let b = boxes[id];
            let left = cells.bin(0, b.lo[0]);
            let right = cells.bin(0, b.hi[0]);
            let first = cells.bin(1, b.lo[1]);
            let last = cells.bin(1, b.hi[1]);
            budget = budget.checked_sub((right - left + 1) * (last - first + 1))?;
            for line in poly.iter().flat_map(|p| p.rings()).flat_map(|r| r.lines()) {
                let x0 = cells.bin(0, line.start.x.min(line.end.x));
                let x1 = cells.bin(0, line.start.x.max(line.end.x));
                let y0 = cells.bin(1, line.start.y.min(line.end.y));
                let y1 = cells.bin(1, line.start.y.max(line.end.y));
                budget = budget.checked_sub((x1 - x0 + 1) * (y1 - y0 + 1))?;
                for y in y0..=y1 {
                    touched[y * SIDE + x0..=y * SIDE + x1].fill(true);
                }
            }
            for y in first..=last {
                let mut run = None;
                for x in left..=right {
                    let i = y * SIDE + x;
                    let owner = if std::mem::take(&mut touched[i]) {
                        run = None;
                        PROBE
                    } else {
                        // One witness suffices for a connected, edge-free run.
                        *run.get_or_insert_with(|| {
                            let p = Coord {
                                x: extent.lo[0] + (x as f64 + 0.5) / scale[0],
                                y: extent.lo[1] + (y as f64 + 0.5) / scale[1],
                            };
                            if cells.bin(0, p.x) != x || cells.bin(1, p.y) != y {
                                PROBE
                            } else if bands[id].contains(p, Boundary::Exclude) {
                                id as u32
                            } else {
                                EMPTY
                            }
                        })
                    };
                    if owner != EMPTY {
                        cells.owners[i] = if cells.owners[i] == EMPTY {
                            owner
                        } else {
                            PROBE
                        };
                    }
                }
            }
        }
        Some(cells)
    }

    #[inline]
    pub fn lookup(&self, p: Coord, mut emit: impl FnMut(usize)) -> bool {
        let xy = [p.x, p.y];
        if !self.extent.overlaps(&Bounds { lo: xy, hi: xy }) {
            return true;
        }
        match self.owners[self.bin(1, p.y) * SIDE + self.bin(0, p.x)] {
            PROBE => return false,
            EMPTY => (),
            id => emit(id as usize),
        }
        true
    }
}
