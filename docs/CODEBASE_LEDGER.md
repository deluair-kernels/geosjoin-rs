# Codebase ledger

## Module map

| Path under crates | Responsibility and invariants |
|---|---|
| geosjoin-core/src/tree.rs | Hilbert bulk load, 64-byte-aligned arrays of child bounds, implicit offsets. Leaf IDs map back to input order. Distance traversal rechecks its cutoff after each child. |
| geosjoin-core/src/lib.rs | Polygon validation, edge bands, parallel joins, sweep overlay, DE-9IM contacts and CSR assembly. A full candidate buffer triggers independent probes. Weights use source area. |
| geosjoin-core/src/cells.rs | Optional prepared cell map. Edge envelopes and multiple owners force exact probes. |
| geosjoin-core/src/distance.rs | WGS84 search, conservative chord bound, inclusive radius, deterministic ties by target ID. |
| geosjoin-core/src/io.rs | Text and binary readers, nullable point callbacks and projected GeoParquet 1.1 scans. Row numbers include skipped groups. Absent statistics cause a scan. |
| geosjoin-cli/src/main.rs | Command parsing, point batches, CSV and CSR JSON. |
| geosjoin-cli/src/kernel.rs | In-process Rust timing. The reference programs and measured samples live under benchmarks. |

## Verified 2026-12-31

- After the first push, [Dependabot alert 1](https://github.com/deluair/geosjoin-rs/security/dependabot/1) identified Thrift 0.23.0 through Parquet 57.3.3. [GHSA-jx7g-767m-86hp](https://github.com/advisories/GHSA-jx7g-767m-86hp) covers versions before 0.24.0. Parquet 60.3.0 removes the Thrift crate. Both `Cargo.lock` and `cargo tree --locked` confirm its absence. The engine retains the Rust flate2 backend and Snappy.

- Replaced the generated point grid with the complete NOAA station snapshot. The [manifest](../data/MANIFEST.md) records extraction, field order, hashes and the FDIC snapshot mismatch. Missing coordinates account for 95 of 4,267 bank rows. All staged certificate, date and state triples were present in the FDIC financials response. Its 17 additional rows are outside the staged cohort.
- Fixed input and ID handling. The CLI uses `scan_points` for both distance roles and containment. Dense `read` rejects missing geometries. CSV and gzip streams reuse a record buffer. JSON is materialized. Parquet projects only the primary geometry and skips null records in callback scans. WKB rejects invalid top-level byte order and trailing data.
- The first join of at least 16,384 points attempts to prepare a 1,024² map of u32 owners. Edge envelopes are marked inclusively. A single witness classifies each connected untouched row segment. Ambiguous cells, exhausted preparation budget and unsuitable coordinate scales fall back to the packed tree. The map persists with the polygon index.
- Zero-area envelope contacts bypass overlay. Identical geometries avoid sweep quantization. All 177 country self-crosswalk rows preserved unit weights and GEOS-equivalent WKB geometries. GEOS confirmed every CSR neighbor, including 313 undirected Rook and 314 Queen links.
- DWithin collects hits directly and sorts once. Nearest searches reserve bounded heap capacity. Invalid radii fail even with an empty query file. The independent SciPy ECEF tree and PROJ inverse check matched all 4,172 nearest and 2,437 inclusive 1 km pairs. Maximum relative distance error was 4.071e-11. Absolute error reached 2.535e-9 metres, exceeding 1e-10 metres.
- Local `./scripts/verify.sh` exited 0. Five Rust integration tests, GeoParquet pruning with repeated unrelated columns, text and binary parity, overlay, graphs and distances passed. The [benchmark receipt](../benchmarks/results.json) records one warmup and nine samples per variant. All six returned 129,005 strict station pairs and the same full pair digest. Timed operations exclude setup and I/O. The first Rust call includes cell preparation during warmup. Rscript was absent.
- Verification writes `target/results.json`. Keep the checked-in receipt and README table together when refreshing. The earlier grid receipt has been superseded.

## Historical verification 2026-12-30

- Local `scripts/verify.sh` exited 0. Formatting, Clippy with warnings denied, five release integration tests, release binaries and the hosted workflow check passed.
- `tests/engine.rs` covers holes, boundaries, multipart geometry, invalid rings, empty indexes, dense and scattered batches, overlay fractions, graph symmetry by exact CSR comparison, FlatGeobuf and WKB round trips, and kNN and radius results against exhaustive inverse distances near the poles and dateline.
- `benchmarks/check.py` compared WKB and native point scans with and without statistics. Two of three groups were pruned with statistics, zero without. Both scans returned physical row 1. Native polygon and multipolygon files also passed the CLI point join.
- The original grid benchmark recorded all seven samples per implementation and the SHA-256 of sorted pairs encoded as little-endian u64 values with the point ID in the upper 32 bits. All four variants returned identical pairs.
- The bundled [Natural Earth archive](https://naturalearth.s3.amazonaws.com/110m_cultural/ne_110m_admin_0_countries.zip) geometry yielded 313 undirected Rook links and 314 Queen links in a separate CLI check. Both graphs were symmetric and duplicate-free. Rook was a subset of Queen.
- Known limits include planar overlay precision, no CRS conversion, no Zstandard codec and memory-resident polygon indexes. No throughput claim covers file decoding, overlay or distance search.
