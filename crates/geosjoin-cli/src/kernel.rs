use geosjoin_core::{Boundary, PolygonIndex, Result, io};
use std::io::Write;
use std::time::Instant;

fn main() -> Result<()> {
    let polygons = io::read("benchmarks/countries.shp")?
        .into_iter()
        .map(io::polygon)
        .collect::<Result<_>>()?;
    let mut points = Vec::new();
    io::scan_points("data/stations.csv.gz", None, |id, p| {
        assert_eq!(id, points.len());
        points.push(p);
        Ok(())
    })?;
    let index = PolygonIndex::new(polygons)?;
    for run in 0..10 {
        let t = Instant::now();
        let pairs = index.join(std::hint::black_box(&points), Boundary::Exclude);
        let ns = t.elapsed().as_nanos();
        let checksum: u64 = pairs
            .iter()
            .map(|&(i, j)| (i as u64 + 1) * (j as u64 + 1))
            .sum();
        println!("{ns} {} {checksum}", pairs.len());
        if run == 9 {
            let mut w = std::io::BufWriter::new(std::fs::File::create("target/rust.pairs")?);
            for (i, j) in pairs {
                w.write_all(&((i as u64) << 32 | j as u64).to_le_bytes())?
            }
            w.flush()?;
        }
    }
    Ok(())
}
