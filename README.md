# geosjoin-rs

Spatial joins, polygon crosswalks and contiguity graphs in Rust. The library and CLI build without GEOS, GDAL, PROJ or a C codec. Clang is used only for the benchmark reference.

## CLI

Build with a Rust toolchain supporting edition 2024. Commands write CSV to stdout except for the two graph commands, which write JSON. IDs start at zero and follow each file’s physical feature order.

```sh
cargo build --release --locked --bin geosjoin
bin=target/release/geosjoin
$bin rook benchmarks/countries.shp
$bin queen districts.fgb
$bin pip pings.parquet districts.fgb
$bin covers point.wkb districts.shp
$bin overlay old.shp new.shp
$bin knn pings.parquet stations.fgb 5
$bin dwithin pings.parquet stations.fgb 1000
$bin window pings.parquet 90 23 91 24
```

- `pip` excludes polygon boundaries. `covers` includes them. Both emit every matching point and polygon ID, including multiple matches on shared boundaries under `covers`.
- `overlay` emits source and target IDs, intersection area, source fraction and hex WKB. Multiply an extensive source quantity by the fraction to apportion it under a uniform density assumption.
- `knn` takes a neighbor count. `dwithin` takes an inclusive radius in metres. Both expect WGS84 longitude and latitude in degrees and return distances in metres, ordered by distance and then target ID.
- `window` takes xmin, ymin, xmax, ymax and emits rows whose **envelopes** intersect that closed box. It reports skipped row groups on stderr.

## Library

From a checkout, depend on `geosjoin-core` by path at `crates/geosjoin-core`. The crate re-exports `geo` for geometry construction.

```rust
use geosjoin_core::{Boundary, PolygonIndex, Result, geo::Point, io};

fn main() -> Result<()> {
    let countries = io::read("benchmarks/countries.shp")?
        .into_iter().map(io::polygon).collect::<Result<Vec<_>>>()?;
    let index = PolygonIndex::new(countries)?;
    let points = [Point::new(90.4, 23.8)];
    for (row, country) in index.join(&points, Boundary::Exclude) {
        println!("{row},{country}");
    }
    Ok(())
}
```

Use `PolygonIndex::matches` with a callback to avoid allocating a result vector. Use `io::scan_parquet` with an optional window to process rows as they are decoded.

## Algorithms and limits

- A 16-bit coordinate per axis gives a 32-bit Hilbert key for bulk loading. Eight-child blocks start on 64-byte boundaries. Parallel batches reuse envelope candidates for nearby points. Half-open ray crossings over horizontal edge bands use robust orientation near edges. Holes and disjoint components use even-odd parity.
- For source S and target T, the weight is **area(S ∩ T) / area(S)**. The tree filters candidate pairs before the `geo` / `i_overlay` sweep constructs intersections. Only positive areas survive. Weights can sum below or above one for gaps or overlapping targets. Use a common equal-area projection for area crosswalks. Coordinates are planar, area is in squared input units, and finite overlay precision can collapse thin slivers. No reprojection, topology repair or CRS compatibility check is performed.
- Geodesic search orders 3D unit-vector boxes by chord distance. Scaling a lower bound on the chord by the minimum WGS84 curvature radius a(1−f)² gives a conservative distance bound. Surviving points use the ellipsoidal inverse geodesic. A max-heap tightens the kNN cutoff.
- Queen requires touching with disjoint interiors. Rook further requires a one-dimensional boundary intersection. CSR row i contains `neighbors[offsets[i]..offsets[i+1]]`. Rows are sorted and symmetric, with no self-loops.
- Inputs are geometry-only Shapefile, FlatGeobuf, one binary WKB geometry per file, or GeoParquet 1.1 with WKB or native geometry encoding. Use uncompressed, Snappy or gzip Parquet. Zstandard is unsupported. The point join streams GeoParquet in batches of up to 65,536 retained points. Declared bbox covering statistics can exclude whole groups. Other joins materialize inputs and outputs in memory. Use valid, nonempty, non-null XY geometries. Attributes and extra ordinates are outside the join contract.

## Local verification

Run `scripts/verify.sh` with Cargo, rustfmt, Clippy, Clang, Git and uv. It checks for hosted workflows and tracked runner files, runs release tests, verifies GeoParquet pruning with and without statistics, and regenerates [results.json](benchmarks/results.json).

### Point-in-polygon benchmark

The workload joins 1,036,800 quarter-degree cell centres in row order to 177 [Natural Earth Admin 0 country features](https://naturalearth.s3.amazonaws.com/110m_cultural/ne_110m_admin_0_countries.zip) at 1:110m, version 5.1.1. The included Shapefile geometry is [public domain](https://www.naturalearthdata.com/about/terms-of-use/).

[Measured medians](benchmarks/results.json) on an Apple M5 Max, seven in-process runs after one warmup per implementation.

| Implementation | Median ms | Time / parallel Rust |
|---|---:|---:|
| Rust, 18 Rayon workers | 2.039583 | 1.000× |
| Rust, 1 worker | 21.444500 | 10.514× |
| Clang -O3 C, 1 thread | 22.183000 | 10.876× |
| Python, NumPy and SciPy, 1 worker | 155.808875 | 76.393× |

Timers cover candidate queries, containment and pair generation. Setup, index construction, process launch, checksums and disk I/O are excluded. C uses latitude buckets and per-polygon edge bands. Python uses a SciPy point tree and NumPy ray crossings. The ordered grid favours spatial reuse. Different indexes and thread counts contribute to the ratios. These results apply only to this join workload.

All implementations returned 343,929 pairs with Σ(point ID + 1)(polygon ID + 1) = 9,434,761,125,577. The verifier compares these values on every run and the complete sorted pair arrays on the last run.

[MIT license](LICENSE)
