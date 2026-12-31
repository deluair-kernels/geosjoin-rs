# Codebase ledger

## Module map

| Path under crates | Responsibility and invariants |
|---|---|
| geosjoin-core/src/tree.rs | Hilbert bulk load, aligned blocks, implicit child offsets. Leaf IDs map back to input order. Distance traversal rechecks its cutoff after each child. |
| geosjoin-core/src/lib.rs | Polygon validation, edge bands, parallel joins, sweep overlay, DE-9IM contacts and CSR assembly. A full candidate buffer triggers independent probes. Weights use source area. |
| geosjoin-core/src/distance.rs | WGS84 search, conservative chord bound, inclusive radius, deterministic ties by target ID. |
| geosjoin-core/src/io.rs | Geometry conversion and GeoParquet 1.1 scanning. Row numbers include skipped groups. Absent statistics cause a scan. |
| geosjoin-cli/src/main.rs | Command parsing, point batches, CSV and CSR JSON. |
| geosjoin-cli/src/kernel.rs | In-process Rust timing. The reference programs and measured samples live under benchmarks. |

## Verified 2026-12-30

- Local `scripts/verify.sh` exited 0. Formatting, Clippy with warnings denied, five release integration tests, release binaries and the hosted workflow check passed.
- `tests/engine.rs` covers holes, boundaries, multipart geometry, invalid rings, empty indexes, dense and scattered batches, overlay fractions, graph symmetry by exact CSR comparison, FlatGeobuf and WKB round trips, and kNN and radius results against exhaustive inverse distances near the poles and dateline.
- `benchmarks/check.py` compared WKB and native point scans with and without statistics. Two of three groups were pruned with statistics, zero without. Both scans returned physical row 1. Native polygon and multipolygon files also passed the CLI point join.
- The [benchmark receipt](../benchmarks/results.json) records all seven samples per implementation and the SHA-256 of sorted pairs encoded as little-endian u64 values with the point ID in the upper 32 bits. All four variants returned identical pairs.
- The bundled [Natural Earth archive](https://naturalearth.s3.amazonaws.com/110m_cultural/ne_110m_admin_0_countries.zip) geometry yielded 313 undirected Rook links and 314 Queen links in a separate CLI check. Both graphs were symmetric and duplicate-free. Rook was a subset of Queen.
- Known limits include planar overlay precision, no CRS conversion, no Zstandard codec and memory-resident polygon indexes. No throughput claim covers file decoding, overlay or distance search.
