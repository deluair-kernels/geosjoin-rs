use geosjoin_core::{Boundary, PolygonIndex, Result, geo::Point, io};
use std::time::Instant;
fn main() -> Result<()> {
    let index = PolygonIndex::new(
        io::read("benchmarks/countries.shp")?
            .into_iter()
            .map(io::polygon)
            .collect::<Result<_>>()?,
    )?;
    let points: Vec<_> = (0..1440 * 720)
        .map(|i| {
            Point::new(
                (i % 1440) as f64 * 0.25 - 179.875,
                (i / 1440) as f64 * 0.25 - 89.875,
            )
        })
        .collect();
    for run in 0..8 {
        let t = Instant::now();
        let pairs = index.join(std::hint::black_box(&points), Boundary::Exclude);
        let ns = t.elapsed().as_nanos();
        let checksum: u64 = pairs
            .iter()
            .map(|&(i, j)| (i as u64 + 1) * (j as u64 + 1))
            .sum();
        println!("{ns} {} {checksum}", pairs.len());
        if run == 7 {
            use std::io::Write;
            let mut w = std::io::BufWriter::new(std::fs::File::create("target/rust.pairs")?);
            for (i, j) in pairs {
                w.write_all(&((i as u64) << 32 | j as u64).to_le_bytes())?
            }
            w.flush()?;
        }
    }
    Ok(())
}
