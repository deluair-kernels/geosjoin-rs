use crate::{Bounds, Result};
use flatgeobuf::{FallibleStreamingIterator, FgbReader};
use geo::{BoundingRect, Coord, Geometry, MultiPolygon, Point, Polygon};
use geozero::{ToGeo, wkb::Wkb};
use parquet::{
    file::{
        metadata::RowGroupMetaData,
        reader::{FileReader, SerializedFileReader},
        statistics::Statistics,
    },
    record::Field,
};
use serde_json::Value;
use std::{fs::File, io::BufReader, path::Path};

pub fn wkb(bytes: &[u8]) -> Result<Geometry> {
    Ok(Wkb(bytes).to_geo()?)
}
pub fn polygon(g: Geometry) -> Result<MultiPolygon> {
    match g {
        Geometry::Polygon(p) => Ok(p.into()),
        Geometry::MultiPolygon(p) => Ok(p),
        _ => Err("expected polygon or multipolygon".into()),
    }
}
pub fn point(g: Geometry) -> Result<Point> {
    match g {
        Geometry::Point(p) if p.x().is_finite() && p.y().is_finite() => Ok(p),
        _ => Err("expected finite point".into()),
    }
}
pub fn read(path: impl AsRef<Path>) -> Result<Vec<Geometry>> {
    let path = path.as_ref();
    let mut out = vec![];
    match path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "shp" => {
            for shape in shapefile::ShapeReader::from_path(path)?.iter_shapes() {
                out.push(shape?.try_into()?)
            }
        }
        "fgb" => {
            let mut iter = FgbReader::open(BufReader::new(File::open(path)?))?.select_all()?;
            while let Some(feature) = iter.next()? {
                out.push(feature.to_geo()?)
            }
        }
        "wkb" => out.push(wkb(&std::fs::read(path)?)?),
        "parquet" | "geoparquet" => {
            scan_parquet(path, None, |_, g| {
                out.push(g);
                Ok(())
            })?;
        }
        _ => return Err("expected .shp, .fgb, .wkb or .parquet".into()),
    }
    Ok(out)
}

fn list<T>(f: &Field, decode: impl Fn(&Field) -> Result<T>) -> Result<Vec<T>> {
    if let Field::ListInternal(values) = f {
        values.elements().iter().map(decode).collect()
    } else {
        Err("expected coordinate list".into())
    }
}
fn coord(f: &Field) -> Result<Coord> {
    if let Field::Group(row) = f {
        let value = |name: &str| {
            row.get_column_iter()
                .find_map(|(k, f)| match f {
                    Field::Double(x) if k == name => Some(*x),
                    _ => None,
                })
                .ok_or("missing double ordinate")
        };
        return Ok(Coord {
            x: value("x")?,
            y: value("y")?,
        });
    }
    Err("expected coordinate struct".into())
}
fn poly(f: &Field) -> Result<Polygon> {
    let mut rings = list(f, |r| Ok(geo::LineString(list(r, coord)?)))?.into_iter();
    Ok(Polygon::new(
        rings.next().ok_or("empty polygon")?,
        rings.collect(),
    ))
}
fn decode(enc: &str, f: &Field) -> Result<Geometry> {
    Ok(match (enc, f) {
        ("WKB", Field::Bytes(b)) => wkb(b.data())?,
        ("point", _) => Point(coord(f)?).into(),
        ("polygon", _) => poly(f)?.into(),
        ("multipolygon", _) => MultiPolygon(list(f, poly)?).into(),
        ("multipoint", _) => geo::MultiPoint(list(f, |p| Ok(Point(coord(p)?)))?).into(),
        ("linestring", _) => geo::LineString(list(f, coord)?).into(),
        ("multilinestring", _) => {
            geo::MultiLineString(list(f, |r| Ok(geo::LineString(list(r, coord)?)))?).into()
        }
        _ => return Err(format!("unsupported or null {enc} geometry").into()),
    })
}
fn disjoint(group: &RowGroupMetaData, paths: &Value, b: Bounds<2>) -> bool {
    ["xmin", "ymin", "xmax", "ymax"]
        .iter()
        .enumerate()
        .any(|(i, &name)| {
            let Some(path) = paths[name].as_array() else {
                return false;
            };
            let Some(stats) = group
                .columns()
                .iter()
                .find(|c| {
                    let parts = c.column_path().parts();
                    parts.len() == path.len()
                        && parts.iter().zip(path).all(|(s, v)| v.as_str() == Some(s))
                })
                .and_then(|c| c.statistics())
            else {
                return false;
            };
            if stats.null_count_opt() != Some(0) {
                return false;
            }
            macro_rules! outside {
                ($s:expr) => {
                    if i < 2 {
                        $s.min_is_exact() && $s.min_opt().is_some_and(|&x| f64::from(x) > b.hi[i])
                    } else {
                        $s.max_is_exact()
                            && $s.max_opt().is_some_and(|&x| f64::from(x) < b.lo[i - 2])
                    }
                };
            }
            match stats {
                Statistics::Double(s) => outside!(s),
                Statistics::Float(s) => outside!(s),
                _ => false,
            }
        })
}

/// Returns the number of row groups skipped. Row ids are physical, zero-based.
pub fn scan_parquet(
    path: impl AsRef<Path>,
    window: Option<[f64; 4]>,
    mut emit: impl FnMut(usize, Geometry) -> Result<()>,
) -> Result<usize> {
    let reader = SerializedFileReader::new(File::open(path)?)?;
    let meta: Value = serde_json::from_str(
        reader
            .metadata()
            .file_metadata()
            .key_value_metadata()
            .into_iter()
            .flatten()
            .find(|kv| kv.key == "geo")
            .and_then(|kv| kv.value.as_deref())
            .ok_or("missing geo metadata")?,
    )?;
    if !meta["version"]
        .as_str()
        .is_some_and(|v| v.starts_with("1.1."))
    {
        return Err("expected GeoParquet 1.1".into());
    }
    let name = meta["primary_column"]
        .as_str()
        .ok_or("missing primary_column")?;
    let col = &meta["columns"][name];
    let encoding = col["encoding"].as_str().ok_or("missing encoding")?;
    if col["edges"].as_str().is_some_and(|e| e != "planar") {
        return Err("non-planar edges".into());
    }
    let bounds = window.map(|[x, y, u, v]| Bounds {
        lo: [x, y],
        hi: [u, v],
    });
    if let Some(b) = bounds
        && (0..2).any(|j| !b.lo[j].is_finite() || !b.hi[j].is_finite() || b.lo[j] > b.hi[j])
    {
        return Err("invalid window".into());
    }
    let mut skipped = 0;
    let mut base = 0;
    for (i, group) in reader.metadata().row_groups().iter().enumerate() {
        let start = base;
        base += usize::try_from(group.num_rows())?;
        if bounds.is_some_and(|b| disjoint(group, &col["covering"]["bbox"], b)) {
            skipped += 1;
            continue;
        }
        for (j, row) in reader.get_row_group(i)?.get_row_iter(None)?.enumerate() {
            let row = row?;
            let (_, field) = row
                .get_column_iter()
                .find(|(k, _)| k.as_str() == name)
                .ok_or("missing geometry")?;
            let g = decode(encoding, field)?;
            if let Some(b) = bounds {
                let Some(r) = g.bounding_rect() else { continue };
                if !b.overlaps(&Bounds {
                    lo: [r.min().x, r.min().y],
                    hi: [r.max().x, r.max().y],
                }) {
                    continue;
                }
            }
            emit(start + j, g)?;
        }
    }
    Ok(skipped)
}

pub fn to_wkb(g: &Geometry) -> Result<Vec<u8>> {
    use geozero::{CoordDimensions, ToWkb};
    Ok(g.to_wkb(CoordDimensions::xy())?)
}
