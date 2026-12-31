use geosjoin_core::{
    geo::{Distance, Geodesic, Geometry, MultiPolygon, Point, wkt},
    *,
};
fn square(x: f64, y: f64) -> MultiPolygon {
    geo::Rect::new((x, y), (x + 1., y + 1.)).to_polygon().into()
}
#[test]
fn parity_holes_parts_and_boundaries() -> Result<()> {
    let p = wkt!(MULTIPOLYGON(((0.0 0.0,4.0 0.0,4.0 4.0,0.0 4.0,0.0 0.0),(1.0 1.0,1.0 3.0,3.0 3.0,3.0 1.0,1.0 1.0)),((5.0 0.0,6.0 0.0,6.0 1.0,5.0 1.0,5.0 0.0))));
    let index = PolygonIndex::new(vec![p])?;
    let points = [
        (0., 0.),
        (2., 2.),
        (1., 2.),
        (5.5, 0.5),
        (2., 0.5),
        (4.5, 0.5),
        (2., 4.),
    ]
    .map(Point::from);
    assert_eq!(index.join(&points, Boundary::Exclude), [(3, 0), (4, 0)]);
    assert_eq!(
        index.join(&points, Boundary::Include),
        [(0, 0), (2, 0), (3, 0), (4, 0), (6, 0)]
    );
    assert!(
        PolygonIndex::new(vec![
            wkt!(POLYGON((0.0 0.0,2.0 2.0,2.0 0.0,0.0 2.0,0.0 0.0))).into()
        ])
        .is_err()
    );
    assert!(
        PolygonIndex::new(vec![])?
            .join(&points, Boundary::Include)
            .is_empty()
    );
    Ok(())
}
#[test]
fn crosswalk_and_contacts() -> Result<()> {
    let a = PolygonIndex::new(vec![square(0., 0.)])?;
    let b = PolygonIndex::new(vec![square(-0.5, 0.), square(0.5, 0.), square(1., 1.)])?;
    let hits = a.overlay(&b);
    assert_eq!(hits.len(), 2);
    for hit in hits {
        assert_eq!(hit.area, 0.5);
        assert_eq!(hit.weight, 0.5)
    }
    let grid = PolygonIndex::new(vec![
        square(0., 0.),
        square(1., 0.),
        square(1., 1.),
        square(5., 5.),
    ])?;
    let q = grid.contiguity(Adjacency::Queen);
    let r = grid.contiguity(Adjacency::Rook);
    assert_eq!(q.offsets, [0, 2, 4, 6, 6]);
    assert_eq!(q.neighbors, [1, 2, 0, 2, 0, 1]);
    assert_eq!(r.offsets, [0, 1, 3, 4, 4]);
    assert_eq!(r.neighbors, [1, 0, 2, 1]);
    let overlap = PolygonIndex::new(vec![square(0., 0.), square(0.5, 0.)])?;
    assert!(overlap.contiguity(Adjacency::Queen).neighbors.is_empty());
    Ok(())
}
#[test]
fn geodesic_matches_exhaustive() -> Result<()> {
    let mut points: Vec<_> = (-180..180)
        .step_by(5)
        .flat_map(|x| {
            (-90..=90)
                .step_by(30)
                .map(move |y| Point::new(x as f64, y as f64))
        })
        .collect();
    points.push(Point::new(-179.99, 0.));
    let tree = GeodesicIndex::new(points.clone())?;
    for p in [(179.99, 0.), (0., 90.), (32., -89.), (0., 0.)].map(Point::from) {
        let mut expected: Vec<_> = points
            .iter()
            .enumerate()
            .map(|(i, &t)| (i, Geodesic.distance(p, t)))
            .collect();
        expected.sort_by(|a, b| a.1.total_cmp(&b.1));
        assert_eq!(tree.query(p, Search::Nearest(7))?, expected[..7]);
        let r = expected[12].1;
        expected.retain(|&(_, d)| d <= r);
        assert_eq!(tree.query(p, Search::Within(r))?, expected);
    }
    assert!(tree.query(Point::new(0., 91.), Search::Nearest(1)).is_err());
    assert!(tree.query(Point::new(0., 0.), Search::Within(-1.)).is_err());
    Ok(())
}
#[test]
fn flatgeobuf_and_wkb() -> Result<()> {
    use flatgeobuf::{FgbWriter, GeometryType};
    let geom = Geometry::MultiPolygon(square(0., 0.));
    assert_eq!(io::wkb(&io::to_wkb(&geom)?)?, geom);
    let mut writer = FgbWriter::create("grid", GeometryType::MultiPolygon)?;
    writer.add_feature_geom(geom.clone(), |_| {})?;
    let path = std::env::temp_dir().join(format!("geosjoin-{}.fgb", std::process::id()));
    writer.write(std::fs::File::create_new(&path)?)?;
    let decoded = io::read(&path);
    std::fs::remove_file(path)?;
    assert_eq!(decoded?, [geom]);
    Ok(())
}

#[test]
fn dense_and_scattered_batches_match_individual_probes() -> Result<()> {
    let index = PolygonIndex::new(vec![square(0., 0.); 17])?;
    let mut points = vec![Point::new(0.5, 0.5); 4100];
    points[1] = Point::new(-5., 0.);
    points[4096] = Point::new(1., 1.);
    let mut expected = vec![];
    for (i, &p) in points.iter().enumerate() {
        index.matches(p, Boundary::Exclude, |j| expected.push((i, j)))
    }
    assert_eq!(index.join(&points, Boundary::Exclude), expected);
    Ok(())
}
