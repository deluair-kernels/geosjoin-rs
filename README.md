# geosjoin-rs

A Rust library and CLI for point-in-polygon joins, polygon crosswalks, WGS84 distance joins and contiguity graphs. The engine builds without GEOS, GDAL, PROJ or C compression libraries.

## Run the included data

Build with a Rust toolchain supporting edition 2024. Commands write CSV to stdout, except for the two graph commands, which write JSON.

```sh
cargo build --release --locked --bin geosjoin
bin=target/release/geosjoin
countries=benchmarks/countries.shp
$bin pip data/stations.csv.gz "$countries" > station-countries.csv
$bin covers data/banks.csv "$countries" > bank-countries.csv
$bin knn data/banks.csv data/stations.csv.gz 1 > nearest.csv
$bin dwithin data/banks.csv data/stations.csv.gz 1000 > within-1km.csv
$bin rook "$countries" > rook.json
$bin queen "$countries" > queen.json
$bin overlay "$countries" "$countries" > identity.csv
```

IDs start at zero and follow input record order. A CSV header is excluded. Missing point records leave gaps in the IDs. Both containment modes return every matching polygon. Use `pip` for strict interiors and `covers` to include boundaries.

## Empirical results

The [input manifest](data/MANIFEST.md) documents the source files, transformations, dates and hashes. [Recorded results](benchmarks/results.json) use the 177 Natural Earth Admin 0 features at 1:110 million.

| Input | Records | Located | Strict pairs | Inclusive pairs | Distinct rows covered |
|---|---:|---:|---:|---:|---:|
| NOAA GHCN-Daily stations | 133,041 | 133,041 | 129,005 | 129,012 | 129,009 |
| FDIC certificate cohort | 4,267 | 4,172 | 4,148 | 4,148 | 4,148 |

Including boundaries adds seven station pairs from four records. Three points on the US–Canada border each match both polygons. One South Pole record touches Antarctica. Generalized coastlines can leave points outside every polygon. The joins measure membership in this specific map.

The FDIC cohort uses September 2026 report keys and a December 2026 coordinate lookup. **1,688 of 4,172 located records** have a station within 1,000 metres, producing 2,437 pairs. The median nearest-station distance is 1,270.24 metres. The inventory includes historical stations. Proximity alone does not establish weather coverage on the report date.

## Same-host containment benchmark

Apple M5 Max, 18 logical CPUs, 2026-12-31. Each engine joined the full station file in its original order to the same country boundaries. The table reports the median of 9 in-process runs after one warmup. Each ratio divides the row's median by the indicated Rust median.

| Engine | Workers | Median ms | Time / parallel Rust | Time / serial Rust | Pair mismatches | Absolute checksum error |
|---|---:|---:|---:|---:|---:|---:|
| Rust | 18 | 0.463916 | 1.000× | 0.211× | 0 | 0 |
| Clang C | 18 | 0.552000 | 1.190× | 0.251× | 0 | 0 |
| Rust | 1 | 2.196750 | 4.735× | 1.000× | 0 | 0 |
| Clang C | 1 | 6.273000 | 13.522× | 2.856× | 0 | 0 |
| Python, Shapely / GEOS STRtree | 1 | 11.926791 | 25.709× | 5.429× | 0 | 0 |
| Python, SciPy cKDTree / NumPy | 1 | 56.578625 | 121.959× | 25.756× | 0 | 0 |

The checksum is Σ(point ID + 1)(polygon ID + 1) over all pairs. Each run returned 129,005 pairs and checksum 123,206,592,811. The verifier also compares the final sorted arrays byte for byte. [The receipt](benchmarks/results.json) includes every timing, compiler flags, versions and SHA-256 hashes. Rscript was unavailable on this host.

Timers include candidate search, containment and pair generation. Process startup, input decoding, initial indexing, sorting for verification and hashing are excluded. Rust builds a reusable cell cache during warmup. Clang uses one-degree candidate buckets, edge bands, reusable output buffers and persistent pthreads for parallel runs. Rust uses native CPU code generation and Clang uses `-O3 -mcpu=native`. The Python engines index points and query by polygon. GEOS uses prepared polygons. The results measure repeated queries with different indexes. They do not predict cold CLI times or performance on other operations.

## Input and output contracts

- **CSV and JSON** accept point records with longitude/latitude, lon/lat, lng/lat or x/y fields. Names are case-insensitive. JSON accepts a record, an array of records, or GeoJSON geometries, features and feature collections. Gzip is supported for these text formats. Missing coordinate values include blank fields, NA, N/A, NaN, null strings and JSON null. Use a quoted string for NaN in JSON. Ambiguous headers, malformed numbers and infinities fail.
- **Binary formats** include geometry-only Shapefile, FlatGeobuf, one WKB geometry per file, and GeoParquet 1.1 with WKB or native geometry. GeoParquet accepts uncompressed, Snappy or gzip pages. Zstandard is unsupported. The scanner projects the primary geometry column and uses declared bbox statistics to prune row groups. `geosjoin window input.parquet xmin ymin xmax ymax` returns physical row IDs and hex WKB for envelopes overlapping the closed window. It reports skipped groups on stderr.
- **Overlay** takes two polygon layers. Each positive-area intersection produces source and target IDs, area, source fraction and hex WKB. Multiply an extensive source quantity by area(S ∩ T) / area(S) under a uniform density assumption. Gaps and overlaps change the sum of fractions. Use a common equal-area projection for apportionment. Area uses squared input units. The identity example above checks geometry and weights only.
- **Distances** expect WGS84 longitude and latitude in degrees. `knn` accepts a count and `dwithin` an inclusive radius in metres. Results sort by distance, then target ID. Independent PROJ calculations matched all pair IDs. Maximum relative error was 4.071e-11. Maximum absolute error was 2.535e-09 metres, above 1e-10 metres.
- **Contiguity** requires touching polygons with disjoint interiors. Rook also requires a shared edge. Each CSR row is `neighbors[offsets[i]..offsets[i+1]]`. The country layer produced 313 undirected Rook links and 314 Queen links. Every row matched GEOS.

## Library and execution model

Depend on `geosjoin-core` by path at `crates/geosjoin-core`. The crate re-exports `geo`.

```rust
use geosjoin_core::{Boundary, PolygonIndex, Result, io};

fn main() -> Result<()> {
    let polygons = io::read("benchmarks/countries.shp")?
        .into_iter().map(io::polygon).collect::<Result<Vec<_>>>()?;
    let index = PolygonIndex::new(polygons)?;
    io::scan_points("data/banks.csv", index.extent(), |id, point| {
        index.matches(point, Boundary::Exclude, |polygon| println!("{id},{polygon}"));
        Ok(())
    })
}
```

Use `io::scan_points` for nullable observations and `PolygonIndex::join` for parallel batches. `io::read` materializes a dense geometry vector and rejects missing records. The CLI batches CSV and GeoParquet containment queries in groups of up to 65,536 retained points. JSON documents, polygon indexes, distance inputs and overlay results reside in memory.

The Hilbert-packed tree uses 64-byte-aligned blocks of eight children with separate lower and upper coordinate arrays. Large point batches can reuse a 1,024 × 1,024 cell map. Cells touched by an edge envelope or multiple interiors fall back to tree traversal. Horizontal bands and robust orientation handle holes, multipart polygons and boundaries. Distance searches prune 3D unit-vector boxes by a conservative chord bound, then compute ellipsoidal inverse distances.

Polygon intersection uses the `geo` / `i_overlay` planar sweep. Finite precision can collapse narrow slivers. Supply valid, nonempty XY geometries in compatible coordinates. There is no reprojection, CRS reconciliation, topology repair or attribute join.

## Local verification

Run `./scripts/verify.sh` with Git, Cargo, rustfmt, Clippy, Clang and uv. It checks repository hygiene, builds and tests in release mode, exercises GeoParquet pruning, and verifies empirical results against GEOS and PROJ. Python dependencies are isolated from the Rust engine. Each run writes a fresh `target/results.json` and leaves the published receipt intact.

[MIT license](LICENSE)
