"""Run from the repository root with scripts/verify.sh."""

import csv
import datetime
import gzip
import hashlib
import itertools
import json
import os
import platform
import shutil
import statistics
import struct
import subprocess
import sys
import time
from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
import pyproj
import scipy
import shapefile
import shapely
from scipy.spatial import cKDTree


def command(*args, **kwargs):
    return subprocess.check_output(args, text=True, **kwargs).strip()


def check_parquet():
    # One physical row per group.
    rows = [(-179.875, -89.875), (0.125, 0.125), (179.875, 89.875)]
    boxes = [{"xmin": x, "ymin": y, "xmax": x, "ymax": y} for x, y in rows]
    paths = {k: ["box", k] for k in boxes[0]}
    wkb = [struct.pack("<BIdd", 1, 1, *p) for p in rows]
    for enc in ("point", "WKB"):
        col = {
            "encoding": enc,
            "geometry_types": ["Point"],
            "covering": {"bbox": paths},
        }
        meta = {"version": "1.1.0", "primary_column": "geom", "columns": {"geom": col}}
        values = wkb if enc == "WKB" else [{"x": x, "y": y} for x, y in rows]
        table = pa.table({"box": boxes, "tags": [[1, 2], [], [3]], "geom": values})
        table = table.replace_schema_metadata({"geo": json.dumps(meta)})
        path = "target/window.parquet"
        for stats in (True, False):
            pq.write_table(
                table,
                path,
                row_group_size=1,
                write_statistics=stats,
                compression="snappy",
            )
            result = subprocess.run(
                ["target/release/geosjoin", "window", path, "0", "0", "1", "1"],
                check=True,
                capture_output=True,
                text=True,
            )
            assert result.stdout.splitlines() == ["row,wkb_hex", "1," + wkb[1].hex()]
            assert result.stderr.strip() == f"skipped {2 if stats else 0} row groups"

    ring = [
        {"x": x, "y": y}
        for x, y in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)]
    ]
    for encoding, geom in [("polygon", [ring]), ("multipolygon", [[ring]])]:
        col = {
            "encoding": encoding,
            "geometry_types": ["Polygon" if encoding == "polygon" else "MultiPolygon"],
        }
        meta = {"version": "1.1.0", "primary_column": "geom", "columns": {"geom": col}}
        table = pa.table({"geom": [geom]}).replace_schema_metadata(
            {"geo": json.dumps(meta)}
        )
        pq.write_table(table, "target/cell.parquet", compression="gzip")
        assert command(
            "target/release/geosjoin", "pip", path, "target/cell.parquet"
        ).splitlines() == ["point,polygon", "1,0"]


def polygons():
    path = Path(COUNTRIES)
    with shapefile.Reader(shp=str(path)) as src:
        for shape in src.iterShapes():
            coords = np.asarray(shape.points)
            rings = np.split(coords, shape.parts[1:])
            edges = np.vstack([np.column_stack((r[:-1], r[1:])) for r in rings])
            yield np.asarray(shape.bbox), edges, shapely.geometry.shape(shape)


def scipy_join(tree, points, features):
    pairs = []
    for j, (box, edges, _) in enumerate(features):
        center = (box[2:] + box[:2]) / 2
        radius = np.linalg.norm(box[2:] - box[:2]) / 2
        ids = np.asarray(tree.query_ball_point(center, radius), dtype=np.int64)
        pts = points[ids]
        ids = ids[((pts >= box[:2]) & (pts <= box[2:])).all(axis=1)]
        # Sort by latitude so each edge updates only its half-open y interval.
        ids = ids[np.argsort(points[ids, 1])]
        x, y = points[ids].T
        inside = np.zeros(len(ids), dtype=bool)
        boundary = np.zeros(len(ids), dtype=bool)
        ranges = np.searchsorted(y, edges[:, [1, 3]])
        upper = np.searchsorted(y, np.maximum(edges[:, 1], edges[:, 3]), side="right")
        for (ax, ay, bx, by), (a, b), stop in zip(edges, ranges, upper):
            start = min(a, b)
            if start == stop:
                continue
            s = slice(start, stop)
            if ay == by:
                boundary[s] |= (x[s] >= min(ax, bx)) & (x[s] <= max(ax, bx))
                continue
            det = (bx - ax) * (y[s] - ay) - (by - ay) * (x[s] - ax)
            boundary[s] |= det == 0
            end = max(a, b)
            inside[start:end] ^= (det[: end - start] > 0) == (by > ay)
        pairs.append((ids[inside & ~boundary] << 32) | j)
    return np.concatenate(pairs)


def host():
    cpu = platform.processor()
    if sys.platform == "darwin":
        cpu = command("sysctl", "-n", "machdep.cpu.brand_string")
    elif Path("/proc/cpuinfo").exists():
        cpu = next(
            (
                s.split(":", 1)[1].strip()
                for s in Path("/proc/cpuinfo").read_text().splitlines()
                if s.startswith("model name")
            ),
            cpu,
        )
    return {
        "cpu": cpu,
        "platform": platform.platform(),
        "logical_cpus": os.cpu_count(),
        "rayon_threads": int(os.environ["RAYON_NUM_THREADS"]),
        "rust": command("rustc", "-V"),
        "clang": command("clang", "--version").splitlines()[0],
        "python": platform.python_version(),
        "numpy": np.__version__,
        "scipy": scipy.__version__,
        "shapely": shapely.__version__,
        "geos": shapely.geos_version_string,
        "pyarrow": pa.__version__,
        "pyshp": shapefile.__version__,
        "pyproj": pyproj.__version__,
        "proj": pyproj.proj_version_str,
        "rscript": shutil.which("Rscript"),
        "clang_flags": os.environ["CLANG_FLAGS"],
        "rustflags": os.environ.get("RUSTFLAGS", "").strip(),
    }


FILES = {
    "data/stations.csv.gz": "0bae9f0da994ffe2ce90993b58e5ae82615b0af5d4f8c831154a4e2f9e508bb7",
    "data/banks.csv": "966c2a4df554842cf72f8798588be6687810cd2f4887a8c43148df7acc987f14",
    "benchmarks/countries.shp": "08e341606e8391e458c3f08deb312de664b56bfae376064c5aa0aee6681a5f55",
}
BIN = "target/release/geosjoin"
COUNTRIES = "benchmarks/countries.shp"


def coordinates(path):
    with (gzip.open if path.endswith(".gz") else open)(path, "rt") as f:
        rows = list(csv.DictReader(f))
    xy = np.array(
        [[float(row[k] or "nan") for k in ("longitude", "latitude")] for row in rows]
    )
    ids = np.flatnonzero(np.isfinite(xy).all(axis=1))
    points = xy[ids]
    assert (np.abs(points) <= [180, 90]).all()
    return len(rows), ids, points


def cli_pairs(op, path):
    out = command(BIN, op, path, COUNTRIES).splitlines()
    assert out[0] == "point,polygon"
    return np.sort(
        np.array(
            [(int(i) << 32) | int(j) for i, j in csv.reader(out[1:])], dtype=np.int64
        )
    )


def empirical(path, polygons):
    n, ids, points = coordinates(path)
    pt = shapely.points(points)
    tree = shapely.STRtree(polygons)
    counts = {}
    for op, predicate in [("pip", "within"), ("covers", "covered_by")]:
        i, j = tree.query(pt, predicate=predicate)
        expected = np.sort((ids[i] << 32) | j)
        np.testing.assert_array_equal(cli_pairs(op, path), expected)
        counts[op] = {
            "pairs": len(i),
            "distinct_rows": len(np.unique(i)),
            "polygon_features": len(np.unique(j)),
        }
    return dict(records=n, located=len(ids), missing=n - len(ids), **counts)


def verify_distances():
    banks, stations = "data/banks.csv", "data/stations.csv.gz"
    _, ids, queries = coordinates(banks)
    _, _, points = coordinates(stations)
    geod = pyproj.Geod(ellps="WGS84")

    # The exact distance to any station bounds the nearest distance above.
    # Use the closest ECEF station, then query the entire Euclidean ball.
    # Every surface path is at least as long as its straight ECEF chord.
    transform = pyproj.Transformer.from_crs(4979, 4978, always_xy=True)

    def ecef(xy):
        return np.column_stack(transform.transform(*xy.T, np.zeros(len(xy))))

    tree = cKDTree(ecef(points))
    centers = ecef(queries)
    nearest = tree.query(centers)[1]
    upper = geod.inv(*queries.T, *points[nearest].T)[2]
    radius = 1000
    groups = tree.query_ball_point(centers, np.maximum(upper, radius) + 1e-5)
    i = np.repeat(np.arange(len(ids)), [len(group) for group in groups])
    j = np.concatenate(groups)
    distances = geod.inv(*queries[i].T, *points[j].T)[2]
    order = np.lexsort((j, distances, i))
    first = np.r_[True, np.diff(i[order]) != 0]
    results = {}
    for op, value, selection in [
        ("knn", 1, order[first]),
        ("dwithin", radius, order[distances[order] <= radius]),
    ]:
        rows = command(BIN, op, banks, stations, str(value)).splitlines()
        assert rows[0] == "query,target,metres"
        actual = np.loadtxt(rows[1:], delimiter=",")
        np.testing.assert_array_equal(actual[:, 0], ids[i[selection]])
        np.testing.assert_array_equal(actual[:, 1], j[selection])
        ref = distances[selection]
        error = np.abs(actual[:, 2] - ref)
        np.testing.assert_allclose(actual[:, 2], ref, atol=0, rtol=1e-10)
        results[op] = {
            "argument": value,
            "pairs": len(actual),
            "distinct_queries": len(np.unique(actual[:, 0])),
            "median_metres": float(np.median(actual[:, 2])),
            "pair_mismatches": 0,
            "max_absolute_error_metres": float(error.max()),
            "max_relative_error": float((error / ref).max()),
        }
    return results


def verify_overlay(shapes):
    rows = command(BIN, "overlay", COUNTRIES, COUNTRIES).splitlines()
    assert rows[0] == "source,target,area,weight,wkb_hex"
    seen = set()
    for i, j, area, weight, wkb in csv.reader(rows[1:]):
        assert i == j and i not in seen and float(weight) == 1
        seen.add(i)
        p = shapes[int(i)]
        assert shapely.equals(p, shapely.from_wkb(wkb))
        np.testing.assert_allclose(float(area), p.area, rtol=1e-10, atol=0)
    assert len(seen) == len(shapes)
    return len(seen)


def verify_contacts(polygons):
    i, j = shapely.STRtree(polygons).query(polygons, predicate="touches")
    rook = shapely.relate_pattern(polygons[i], polygons[j], "F***1****")
    results = {}
    for op, mask in [("rook", rook), ("queen", np.ones(len(i), dtype=bool))]:
        csr = json.loads(command(BIN, op, COUNTRIES))
        offsets = csr["offsets"]
        assert len(offsets) == len(polygons) + 1 and offsets[0] == 0
        assert offsets[-1] == len(csr["neighbors"])
        for row, (start, stop) in enumerate(itertools.pairwise(offsets)):
            assert csr["neighbors"][start:stop] == sorted(j[mask & (i == row)])
        results[op] = int(mask.sum()) // 2
    return results


def checksum(pairs):
    return len(pairs), int((((pairs >> 32) + 1) * ((pairs & 0xFFFFFFFF) + 1)).sum())


def benchmark(features, polygons):
    n, ids, points = coordinates("data/stations.csv.gz")
    np.testing.assert_array_equal(ids, np.arange(n))
    with open("target/reference.bin", "wb") as f:
        f.write(struct.pack("<I", len(features)))
        for box, edges, _ in features:
            f.write(struct.pack("<4dI", *box, len(edges)))
            f.write(edges.astype("<f8").tobytes())
        f.write(struct.pack("<I", n))
        f.write(points.astype("<f8").tobytes())
    expected = cli_pairs("pip", "data/stations.csv.gz")
    expected_sum = checksum(expected)
    workers = int(os.environ["RAYON_NUM_THREADS"])
    results = {}

    def record(name, threads, runs, pairs):
        assert len(runs) == 10
        for run in runs:
            assert run[1:] == expected_sum, (name, run, expected_sum)
        pairs.sort()
        np.testing.assert_array_equal(pairs, expected)
        ns = [r[0] for r in runs[1:]]
        results[name] = {
            "threads": threads,
            "warmup_ns": runs[0][0],
            "samples_ns": ns,
            "median_ms": statistics.median(ns) / 1e6,
            "pairs": runs[-1][1],
            "weighted_sum": runs[-1][2],
            "abs_checksum_error": abs(runs[-1][2] - expected_sum[1]),
            "pair_mismatches": int(np.count_nonzero(pairs != expected)),
            "sha256": hashlib.sha256(pairs.astype("<u8").tobytes()).hexdigest(),
        }

    for name, engine, threads in [
        ("rust", "rust", workers),
        ("clang", "c", workers),
        ("rust_serial", "rust", 1),
        ("clang_serial", "c", 1),
    ]:
        args = (
            ["target/release/kernel"]
            if engine == "rust"
            else ["target/reference", str(threads)]
        )
        with open("target/reference.bin", "rb") as data:
            lines = command(
                *args, stdin=data, env=dict(os.environ, RAYON_NUM_THREADS=str(threads))
            )
        runs = [tuple(map(int, line.split())) for line in lines.splitlines()]
        record(name, threads, runs, np.fromfile(f"target/{engine}.pairs", dtype="<u8"))

    tree = cKDTree(points)
    spatial = shapely.STRtree(shapely.points(points))
    shapely.prepare(polygons)

    def geos_join():
        j, i = spatial.query(polygons, predicate="contains")
        return (i << 32) | j

    for name, join in [
        ("geos", geos_join),
        ("scipy", lambda: scipy_join(tree, points, features)),
    ]:
        runs = []
        for _ in range(10):
            start = time.perf_counter_ns()
            pairs = join()
            elapsed = time.perf_counter_ns() - start
            runs.append((elapsed, *checksum(pairs)))
        record(name, 1, runs, pairs)

    for item in results.values():
        for base in ("rust", "rust_serial"):
            item[f"time_over_{base}"] = item["median_ms"] / results[base]["median_ms"]
    return results


def main():
    if not __debug__:
        raise RuntimeError("verification requires Python assertions")
    manifest = Path("data/MANIFEST.md").read_text()
    for path, sha in FILES.items():
        assert Path(path).stat().st_size <= 3_000_000
        assert hashlib.sha256(Path(path).read_bytes()).hexdigest() == sha, path
        assert sha in manifest, path
    check_parquet()
    with open("data/banks.csv") as source:
        banks = list(csv.DictReader(source))
    for row in banks:
        if not row["longitude"]:
            row["longitude"], row["latitude"] = None, "NaN"
    Path("target/banks.json").write_text(json.dumps(banks))
    np.testing.assert_array_equal(
        cli_pairs("pip", "target/banks.json"), cli_pairs("pip", "data/banks.csv")
    )
    features = list(polygons())
    shapes = np.array([f[2] for f in features])
    assert shapely.is_valid(shapes).all()
    geojson = {
        "type": "FeatureCollection",
        "features": [
            {"type": "Feature", "properties": {}, "geometry": g.__geo_interface__}
            for g in shapes
        ],
    }
    Path("target/countries.geojson").write_text(json.dumps(geojson))
    assert command(BIN, "pip", "data/banks.csv", "target/countries.geojson") == command(
        BIN, "pip", "data/banks.csv", COUNTRIES
    )
    findings = {
        path: empirical(path, shapes) for path in FILES if path.startswith("data/")
    }
    results = {
        "measured_utc": datetime.datetime.now(datetime.UTC).isoformat(
            timespec="seconds"
        ),
        "host": host(),
        "input_sha256": FILES,
        "countries": len(shapes),
        "empirical": findings,
        "geodesic": verify_distances(),
        "identity_overlay_rows": verify_overlay(shapes),
        "undirected_links": verify_contacts(shapes),
        "workload": "data/stations.csv.gz",
        "operation": "strict point in polygon",
        "warmups": 1,
        "runs": 9,
        "engines": benchmark(features, shapes),
    }
    Path("target/results.json").write_text(json.dumps(results, indent=2) + "\n")
    print(findings)
    for name, row in results["engines"].items():
        print(name, row["median_ms"], "ms", row["time_over_rust"], "x")


if __name__ == "__main__":
    main()
