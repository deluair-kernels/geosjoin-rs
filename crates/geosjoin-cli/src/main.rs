use geosjoin_core::{
    Adjacency, Boundary, GeodesicIndex, PolygonIndex, Result, Search,
    geo::{Geometry, Point},
    io,
};
use std::io::{BufWriter, Write};
fn polygons(file: &str) -> Result<PolygonIndex> {
    PolygonIndex::new(
        io::read(file)?
            .into_iter()
            .map(io::polygon)
            .collect::<Result<_>>()?,
    )
}
fn points(file: &str) -> Result<(Vec<usize>, Vec<Point>)> {
    let mut ids = Vec::new();
    let mut points = Vec::new();
    io::scan_points(file, None, |id, p| {
        ids.push(id);
        points.push(p);
        Ok(())
    })?;
    Ok((ids, points))
}
const USAGE: &str = "usage: geosjoin {pip|covers|overlay} LEFT RIGHT | {knn|dwithin} LEFT RIGHT VALUE | {queen|rook} FILE | window FILE XMIN YMIN XMAX YMAX";
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut out = BufWriter::new(std::io::stdout().lock());
    match args.as_slice() {
        [op, left, right] if op == "pip" || op == "covers" => {
            let index = polygons(right)?;
            let boundary = if op == "pip" {
                Boundary::Exclude
            } else {
                Boundary::Include
            };
            writeln!(out, "point,polygon")?;
            let mut ids = Vec::new();
            let mut batch = Vec::new();
            let mut flush = |ids: &mut Vec<usize>, batch: &mut Vec<Point>| -> Result<()> {
                for (i, j) in index.join(batch, boundary) {
                    writeln!(out, "{},{j}", ids[i])?
                }
                ids.clear();
                batch.clear();
                Ok(())
            };
            io::scan_points(left, index.extent(), |id, g| {
                ids.push(id);
                batch.push(g);
                if batch.len() == 65536 {
                    flush(&mut ids, &mut batch)?
                }
                Ok(())
            })?;
            flush(&mut ids, &mut batch)?;
        }
        [op, left, right] if op == "overlay" => {
            let a = polygons(left)?;
            let b = polygons(right)?;
            writeln!(out, "source,target,area,weight,wkb_hex")?;
            for hit in a.overlay(&b) {
                write!(
                    out,
                    "{},{},{},{},",
                    hit.source, hit.target, hit.area, hit.weight
                )?;
                for byte in io::to_wkb(&Geometry::MultiPolygon(hit.geometry))? {
                    write!(out, "{byte:02x}")?
                }
                writeln!(out)?;
            }
        }
        [op, left, right, value] if op == "knn" || op == "dwithin" => {
            let search = if op == "knn" {
                Search::Nearest(value.parse()?)
            } else {
                Search::Within(value.parse()?)
            };
            let (targets, coords) = points(right)?;
            let index = GeodesicIndex::new(coords)?;
            let (ids, queries) = points(left)?;
            writeln!(out, "query,target,metres")?;
            for (i, hits) in index.join(&queries, search)?.into_iter().enumerate() {
                for (j, d) in hits {
                    writeln!(out, "{},{},{d}", ids[i], targets[j])?
                }
            }
        }
        [op, file] if op == "queen" || op == "rook" => {
            let csr = polygons(file)?.contiguity(if op == "queen" {
                Adjacency::Queen
            } else {
                Adjacency::Rook
            });
            writeln!(
                out,
                "{{\"offsets\":{:?},\"neighbors\":{:?}}}",
                csr.offsets, csr.neighbors
            )?;
        }
        [op, file, x, y, u, v] if op == "window" => {
            writeln!(out, "row,wkb_hex")?;
            let skipped = io::scan_parquet(
                file,
                Some([x.parse()?, y.parse()?, u.parse()?, v.parse()?]),
                |id, g| {
                    write!(out, "{id},")?;
                    for byte in io::to_wkb(&g)? {
                        write!(out, "{byte:02x}")?
                    }
                    writeln!(out)?;
                    Ok(())
                },
            )?;
            eprintln!("skipped {skipped} row groups");
        }
        _ => return Err(USAGE.into()),
    }
    out.flush()?;
    Ok(())
}
