use crate::{Bounds, Result};
use flatgeobuf::{FallibleStreamingIterator, FgbReader};
use geo::{BoundingRect, Coord, Geometry, MultiPolygon, Point, Polygon};
use geozero::{
    ToGeo,
    wkb::{FromWkb, WkbDialect},
};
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

pub fn wkb(mut bytes: &[u8]) -> Result<Geometry> {
    if !matches!(bytes.first(), Some(0 | 1)) {
        return Err("invalid WKB byte order".into());
    }
    let g = Geometry::from_wkb(&mut bytes, WkbDialect::Wkb)?;
    if !bytes.is_empty() {
        return Err("trailing bytes after WKB geometry".into());
    }
    Ok(g)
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
fn ordinate(value: &str) -> Result<Option<f64>> {
    let value = value.trim();
    if ["", "na", "nan", "null", "n/a"]
        .iter()
        .any(|s| value.eq_ignore_ascii_case(s))
    {
        return Ok(None);
    }
    let x: f64 = value.parse()?;
    if !x.is_finite() {
        return Err("nonfinite coordinate".into());
    }
    Ok(Some(x))
}

fn columns<'a>(names: impl Iterator<Item = &'a str>) -> Result<[usize; 2]> {
    let mut xy = [None; 2];
    for (i, name) in names.enumerate() {
        let axis = match name.trim().to_ascii_lowercase().as_str() {
            "longitude" | "lon" | "lng" | "x" => 0,
            "latitude" | "lat" | "y" => 1,
            _ => continue,
        };
        if xy[axis].replace(i).is_some() {
            return Err("ambiguous coordinate columns".into());
        }
    }
    Ok([
        xy[0].ok_or("missing longitude or x")?,
        xy[1].ok_or("missing latitude or y")?,
    ])
}

fn json_geometry(row: &Value) -> Result<Option<Geometry>> {
    let row = if row["type"] == "Feature" {
        row.get("geometry").ok_or("missing geometry")?
    } else {
        row
    };
    if row.is_null() {
        return Ok(None);
    }
    if row.get("type").is_some() {
        let g: geojson::Geometry = serde_json::from_value(row.clone())?;
        return Ok(Some(g.try_into()?));
    }
    let obj = row.as_object().ok_or("expected a point record")?;
    let [x, y] = columns(obj.keys().map(String::as_str))?;
    let get = |i| -> Result<Option<f64>> {
        match obj.values().nth(i).unwrap() {
            Value::Null => Ok(None),
            Value::String(s) => ordinate(s),
            v => Ok(Some(v.as_f64().ok_or("expected numeric coordinate")?)),
        }
    };
    Ok(get(x)?.zip(get(y)?).map(|(x, y)| Point::new(x, y).into()))
}

fn scan_rows(
    path: &Path,
    mut emit: impl FnMut(usize, Option<Geometry>) -> Result<()>,
) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let file = File::open(path)?;
    let input: Box<dyn std::io::Read> = if name.ends_with(".gz") {
        Box::new(flate2::read::MultiGzDecoder::new(BufReader::new(file)))
    } else {
        Box::new(file)
    };
    if name.trim_end_matches(".gz").ends_with(".csv") {
        let mut csv = csv::Reader::from_reader(input);
        let [x, y] = columns(csv.headers()?.iter())?;
        let mut record = csv::StringRecord::new();
        let mut id = 0;
        while csv.read_record(&mut record)? {
            let get = |i: usize| ordinate(&record[i]).map_err(|e| format!("record {id}: {e}"));
            emit(
                id,
                get(x)?.zip(get(y)?).map(|(x, y)| Point::new(x, y).into()),
            )?;
            id += 1;
        }
    } else {
        let doc: Value = serde_json::from_reader(BufReader::new(input))?;
        let rows = if doc["type"] == "FeatureCollection" {
            doc["features"]
                .as_array()
                .ok_or("missing features")?
                .as_slice()
        } else {
            doc.as_array()
                .map_or(std::slice::from_ref(&doc), Vec::as_slice)
        };
        for (id, row) in rows.iter().enumerate() {
            emit(
                id,
                json_geometry(row).map_err(|e| format!("record {id}: {e}"))?,
            )?;
        }
    }
    Ok(())
}

fn file_format(path: &Path) -> String {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let base = name.strip_suffix(".gz").unwrap_or(&name);
    let ext = base.rsplit_once('.').map_or("", |(_, s)| s);
    if base != name && !matches!(ext, "csv" | "json" | "geojson") {
        return "gz".to_owned();
    }
    ext.to_owned()
}

/// Visits points, retaining source IDs across missing coordinates and window filtering.
pub fn scan_points(
    path: impl AsRef<Path>,
    window: Option<[f64; 4]>,
    mut emit: impl FnMut(usize, Point) -> Result<()>,
) -> Result<()> {
    let path = path.as_ref();
    let bounds = window_bounds(window)?;
    let mut visit = |id, g| {
        let p = point(g)?;
        let xy = [p.x(), p.y()];
        if bounds.is_none_or(|b| b.overlaps(&Bounds { lo: xy, hi: xy })) {
            emit(id, p)?;
        }
        Ok(())
    };
    match file_format(path).as_str() {
        "csv" | "json" | "geojson" => scan_rows(path, |id, g| {
            if let Some(g) = g {
                visit(id, g)
            } else {
                Ok(())
            }
        }),
        "parquet" | "geoparquet" => scan_parquet(path, window, visit).map(|_| ()),
        _ => {
            for (i, g) in read(path)?.into_iter().enumerate() {
                visit(i, g)?;
            }
            Ok(())
        }
    }
}
pub fn read(path: impl AsRef<Path>) -> Result<Vec<Geometry>> {
    let path = path.as_ref();
    let mut out = vec![];
    match file_format(path).as_str() {
        "csv" | "json" | "geojson" => scan_rows(path, |id, g| {
            out.push(g.ok_or_else(|| {
                format!("missing geometry at record {id}, use scan_points to skip missing points")
            })?);
            Ok(())
        })?,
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
            scan_parquet_impl(path, None, false, |_, g| {
                out.push(g);
                Ok(())
            })?;
        }
        _ => return Err("expected CSV, JSON, Shapefile, FlatGeobuf, WKB or GeoParquet".into()),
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

fn window_bounds(window: Option<[f64; 4]>) -> Result<Option<Bounds<2>>> {
    let bounds = window.map(|[x, y, u, v]| Bounds {
        lo: [x, y],
        hi: [u, v],
    });
    if let Some(b) = bounds
        && (0..2).any(|j| !b.lo[j].is_finite() || !b.hi[j].is_finite() || b.lo[j] > b.hi[j])
    {
        return Err("invalid window".into());
    }
    Ok(bounds)
}

/// Returns the number of row groups skipped. Null geometries are omitted. IDs are physical and zero-based.
pub fn scan_parquet(
    path: impl AsRef<Path>,
    window: Option<[f64; 4]>,
    emit: impl FnMut(usize, Geometry) -> Result<()>,
) -> Result<usize> {
    scan_parquet_impl(path, window, true, emit)
}

fn scan_parquet_impl(
    path: impl AsRef<Path>,
    window: Option<[f64; 4]>,
    skip_null: bool,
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
    let bounds = window_bounds(window)?;
    let schema = reader.metadata().file_metadata().schema();
    let primary = schema
        .get_fields()
        .iter()
        .find(|f| f.name() == name)
        .ok_or("missing geometry")?;
    let projection = parquet::schema::types::Type::group_type_builder(schema.name())
        .with_fields(vec![primary.clone()])
        .build()?;
    let mut skipped = 0;
    let mut base = 0;
    for (i, group) in reader.metadata().row_groups().iter().enumerate() {
        let start = base;
        base += usize::try_from(group.num_rows())?;
        if bounds.is_some_and(|b| disjoint(group, &col["covering"]["bbox"], b)) {
            skipped += 1;
            continue;
        }
        for (j, row) in reader
            .get_row_group(i)?
            .get_row_iter(Some(projection.clone()))?
            .enumerate()
        {
            let row = row?;
            let (_, field) = row
                .get_column_iter()
                .find(|(k, _)| k.as_str() == name)
                .ok_or("missing geometry")?;
            if skip_null && matches!(field, Field::Null) {
                continue;
            }
            let g = decode(encoding, field)?;
            if let Geometry::Point(p) = &g
                && (!p.x().is_finite() || !p.y().is_finite())
            {
                return Err(format!("nonfinite point at row {}", start + j).into());
            }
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
