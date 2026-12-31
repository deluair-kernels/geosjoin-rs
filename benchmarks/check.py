"""Run from the repository root with scripts/verify.sh."""

import hashlib
import json
import os
import platform
import statistics
import struct
import subprocess
import sys
import time
from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
import scipy
import shapefile
from scipy.spatial import cKDTree


def command(*args, **kwargs):
    return subprocess.check_output(args, text=True, **kwargs).strip()


def check_parquet():
    # Reuse actual grid coordinates, with one physical row per group.
    rows = [(-179.875, -89.875), (0.125, 0.125), (179.875, 89.875)]
    boxes = [dict(xmin=x, ymin=y, xmax=x, ymax=y) for x, y in rows]
    paths = {k: ["box", k] for k in boxes[0]}
    wkb = [struct.pack("<BIdd", 1, 1, *p) for p in rows]
    for enc in ("point", "WKB"):
        col = dict(encoding=enc, geometry_types=["Point"], covering={"bbox": paths})
        meta = dict(version="1.1.0", primary_column="geom", columns={"geom": col})
        values = wkb if enc == "WKB" else [dict(x=x, y=y) for x, y in rows]
        table = pa.table({"geom": values, "box": boxes})
        table = table.replace_schema_metadata({"geo": json.dumps(meta)})
        path = "target/window.parquet"
        for stats in (True, False):
            pq.write_table(table, path, row_group_size=1, write_statistics=stats,
                           compression="snappy")
            result = subprocess.run(
                ["target/release/geosjoin", "window", path, "0", "0", "1", "1"],
                check=True, capture_output=True, text=True,
            )
            assert result.stdout.splitlines() == ["row,wkb_hex", "1," + wkb[1].hex()]
            assert result.stderr.strip() == f"skipped {2 if stats else 0} row groups"


    ring = [dict(x=x, y=y) for x, y in [(0., 0.), (1., 0.), (1., 1.), (0., 1.), (0., 0.)]]
    for encoding, geom in [("polygon", [ring]), ("multipolygon", [[ring]])]:
        col = dict(encoding=encoding, geometry_types=["Polygon" if encoding == "polygon" else "MultiPolygon"])
        meta = dict(version="1.1.0", primary_column="geom", columns={"geom": col})
        table = pa.table({"geom": [geom]}).replace_schema_metadata({"geo": json.dumps(meta)})
        pq.write_table(table, "target/cell.parquet", compression="gzip")
        assert command("target/release/geosjoin", "pip", path, "target/cell.parquet").splitlines() == [
            "point,polygon", "1,0"
        ]


def polygons():
    path = Path("benchmarks/countries.shp")
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    assert digest == "08e341606e8391e458c3f08deb312de664b56bfae376064c5aa0aee6681a5f55"
    with shapefile.Reader(shp=str(path)) as src:
        for shape in src.iterShapes():
            coords = np.asarray(shape.points)
            rings = np.split(coords, shape.parts[1:])
            edges = np.vstack([np.column_stack((r[:-1], r[1:])) for r in rings])
            yield np.asarray(shape.bbox), edges


def scipy_join(tree, points, features):
    pairs = []
    for j, (box, edges) in enumerate(features):
        center = (box[2:] + box[:2]) / 2
        radius = np.linalg.norm(box[2:] - box[:2]) / 2
        ids = np.asarray(tree.query_ball_point(center, radius), dtype=np.int64)
        pts = points[ids]
        ids = ids[((pts >= box[:2]) & (pts <= box[2:])).all(axis=1)]
        # Sort by latitude so each edge updates only its half-open y interval.
        ids = ids[np.argsort(points[ids, 1])]
        x, y = points[ids].T
        inside = np.zeros(len(ids), dtype=bool)
        ranges = np.searchsorted(y, edges[:, [1, 3]])
        for (ax, ay, bx, by), (a, b) in zip(edges, ranges):
            if a == b:
                continue
            s = slice(min(a, b), max(a, b))
            inside[s] ^= x[s] < ax + (y[s] - ay) * ((bx - ax) / (by - ay))
        pairs.append((ids[inside] << 32) | j)
    return np.concatenate(pairs)


def host():
    cpu = platform.processor()
    if sys.platform == "darwin":
        cpu = command("sysctl", "-n", "machdep.cpu.brand_string")
    elif Path("/proc/cpuinfo").exists():
        cpu = next((s.split(":", 1)[1].strip() for s in Path("/proc/cpuinfo")
                    .read_text().splitlines() if s.startswith("model name")), cpu)
    return dict(cpu=cpu, platform=platform.platform(), logical_cpus=os.cpu_count(),
                rayon_threads=int(os.environ["RAYON_NUM_THREADS"]),
                rust=command("rustc", "-V"), clang=command("clang", "--version").splitlines()[0],
                python=platform.python_version(), numpy=np.__version__, scipy=scipy.__version__)


def main():
    check_parquet()
    features = list(polygons())
    with open("target/reference.bin", "wb") as f:
        f.write(struct.pack("<I", len(features)))
        for box, edges in features:
            f.write(struct.pack("<4dI", *box, len(edges)))
            f.write(edges.astype("<f8").tobytes())
    samples = {}
    checks = {}
    for name, binary in [("rust_serial", "target/release/kernel"), ("rust", "target/release/kernel"), ("c", "target/reference")]:
        env = os.environ.copy()
        if name == "rust_serial":
            env["RAYON_NUM_THREADS"] = "1"
        with open("target/reference.bin", "rb") as data:
            lines = command(binary, stdin=data, env=env).splitlines()
        if name == "rust_serial":
            Path("target/rust.pairs").replace("target/rust_serial.pairs")
        runs = [tuple(map(int, line.split())) for line in lines]
        assert len(runs) == 8
        samples[name] = [r[0] for r in runs[1:]]
        checks[name] = [r[1:] for r in runs]
    i = np.arange(1440 * 720)
    points = np.column_stack((i % 1440 * 0.25 - 179.875, i // 1440 * 0.25 - 89.875))
    tree = cKDTree(points)
    samples["scipy"] = []
    for run in range(8):
        t = time.perf_counter_ns()
        pairs = scipy_join(tree, points, features)
        elapsed = time.perf_counter_ns() - t
        if run:
            samples["scipy"].append(elapsed)
        checksum = int((((pairs >> 32) + 1) * ((pairs & 0xffffffff) + 1)).sum())
        for checksums in checks.values():
            assert checksums[run] == (len(pairs), checksum), (checksums[run], len(pairs), checksum)
    pairs.sort()
    for name in checks:
        actual = np.fromfile(f"target/{name}.pairs", dtype="<u8")
        actual.sort()
        np.testing.assert_array_equal(actual, pairs)
    medians = {k: statistics.median(v) for k, v in samples.items()}
    results = dict(host=host(), grid_points=len(points), countries=len(features),
                   warmups=1, samples_ns=samples, median_ns=medians,
                   speedup={k: round(v / medians["rust"], 3) for k, v in medians.items() if k != "rust"},
                   checksums={name: dict(matches=len(pairs), weighted_sum=checksum) for name in samples},
                   pairs_sha256=hashlib.sha256(pairs.astype("<u8").tobytes()).hexdigest())
    Path("benchmarks/results.json").write_text(json.dumps(results, indent=2) + "\n")
    print(medians, results["speedup"])


if __name__ == "__main__":
    main()
