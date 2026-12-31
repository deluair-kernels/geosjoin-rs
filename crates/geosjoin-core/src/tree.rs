const FAN: usize = 8;
#[derive(Clone, Copy)]
pub(crate) struct Bounds<const D: usize> {
    pub lo: [f64; D],
    pub hi: [f64; D],
}
impl<const D: usize> Bounds<D> {
    pub(crate) fn union(mut self, b: &Self) -> Self {
        for i in 0..D {
            self.lo[i] = self.lo[i].min(b.lo[i]);
            self.hi[i] = self.hi[i].max(b.hi[i]);
        }
        self
    }
    pub fn overlaps(&self, b: &Self) -> bool {
        (0..D).all(|i| self.lo[i] <= b.hi[i] && self.hi[i] >= b.lo[i])
    }
}
fn hilbert(mut x: u32, mut y: u32) -> u32 {
    let mut key = 0;
    for bit in (0..16).rev() {
        let a = (x >> bit) & 1;
        let b = (y >> bit) & 1;
        key = (key << 2) | ((3 * a) ^ b);
        if b == 0 {
            if a == 1 {
                x = !x;
                y = !y;
            }
            std::mem::swap(&mut x, &mut y);
        }
    }
    key
}
#[repr(align(64))]
struct Block<const D: usize> {
    lo: [[f64; FAN]; D],
    hi: [[f64; FAN]; D],
}
struct Level<const D: usize> {
    blocks: Vec<Block<D>>,
    len: usize,
}
pub(crate) struct Tree<const D: usize> {
    levels: Vec<Level<D>>,
    ids: Vec<usize>,
}
impl<const D: usize> Tree<D> {
    pub fn pack(bounds: Vec<Bounds<D>>, center: impl Fn(usize) -> [f64; 2]) -> Self {
        let mut ids: Vec<_> = (0..bounds.len()).collect();
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for &i in &ids {
            let p = center(i);
            for j in 0..2 {
                lo[j] = lo[j].min(p[j]);
                hi[j] = hi[j].max(p[j]);
            }
        }
        ids.sort_by_cached_key(|&i| {
            let p = center(i);
            let q = |j: usize| {
                if hi[j] == lo[j] {
                    0
                } else {
                    ((p[j] - lo[j]) / (hi[j] - lo[j]) * 65535.) as u32
                }
            };
            hilbert(q(0), q(1))
        });
        let mut current: Vec<_> = ids.iter().map(|&i| bounds[i]).collect();
        let mut levels = Vec::new();
        while !current.is_empty() {
            let mut blocks = Vec::with_capacity(current.len().div_ceil(FAN));
            let mut parents = Vec::with_capacity(blocks.capacity());
            for chunk in current.chunks(FAN) {
                let mut block = Block {
                    lo: [[0.; FAN]; D],
                    hi: [[0.; FAN]; D],
                };
                for (k, b) in chunk.iter().enumerate() {
                    for axis in 0..D {
                        block.lo[axis][k] = b.lo[axis];
                        block.hi[axis][k] = b.hi[axis];
                    }
                }
                blocks.push(block);
                parents.push(chunk.iter().fold(chunk[0], Bounds::union));
            }
            levels.push(Level {
                blocks,
                len: current.len(),
            });
            if parents.len() == 1 {
                break;
            }
            current = parents;
        }
        Self { levels, ids }
    }
    pub fn query(&self, b: Bounds<D>, mut emit: impl FnMut(usize)) {
        if !self.levels.is_empty() {
            self.descend(self.levels.len() - 1, 0, &b, &mut emit)
        }
    }
    fn descend(&self, l: usize, node: usize, window: &Bounds<D>, emit: &mut impl FnMut(usize)) {
        let level = &self.levels[l];
        let start = node * FAN;
        let block = &level.blocks[node];
        for offset in 0..FAN.min(level.len - start) {
            if (0..D).all(|axis| {
                block.lo[axis][offset] <= window.hi[axis]
                    && block.hi[axis][offset] >= window.lo[axis]
            }) {
                let child = start + offset;
                if l == 0 {
                    emit(self.ids[child])
                } else {
                    self.descend(l - 1, child, window, emit)
                }
            }
        }
    }
    pub fn near<S>(
        &self,
        point: [f64; D],
        state: &mut S,
        limit: impl Fn(&S) -> f64,
        mut emit: impl FnMut(&mut S, usize),
    ) {
        if !self.levels.is_empty() {
            self.ordered(self.levels.len() - 1, 0, &point, state, &limit, &mut emit)
        }
    }
    fn ordered<S>(
        &self,
        l: usize,
        node: usize,
        point: &[f64; D],
        state: &mut S,
        limit: &impl Fn(&S) -> f64,
        emit: &mut impl FnMut(&mut S, usize),
    ) {
        let level = &self.levels[l];
        let start = node * FAN;
        let count = FAN.min(level.len - start);
        let mut order = [(0., 0); FAN];
        let block = &level.blocks[node];
        for (offset, slot) in order[..count].iter_mut().enumerate() {
            let chord2 = (0..D)
                .map(|i| {
                    (point[i] - point[i].clamp(block.lo[i][offset], block.hi[i][offset])).powi(2)
                })
                .sum::<f64>();
            *slot = (chord2, start + offset);
        }
        order[..count].sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for &(d, child) in &order[..count] {
            if d > limit(state) {
                break;
            }
            if l == 0 {
                emit(state, self.ids[child])
            } else {
                self.ordered(l - 1, child, point, state, limit, emit)
            }
        }
    }
}
