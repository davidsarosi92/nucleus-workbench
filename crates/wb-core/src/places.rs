// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Places on the earth in a result: two columns of degrees, or one that holds
//! points, lines and areas, however it writes them (WKB as PostGIS and MySQL
//! give it, WKT, GeoJSON, `(x,y)`, `latitude, longitude`).

use std::sync::atomic::Ordering::Relaxed;

use arrow_array::Array;
use serde::{Deserialize, Serialize};

use crate::format;
use crate::sort::Progress;
use crate::store::{ColumnInfo, ResultSet};

/// More corners than this are not drawn: the page would be slow with them.
const CORNERS: usize = 400_000;
/// Values looked at to tell what a column holds.
const LOOKED: usize = 50;

/// Where a result says where something is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Of {
    /// Latitude and longitude.
    Two(usize, usize),
    One(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Point,
    Line,
    /// Rings: those within others are holes.
    Area,
}

/// Longitude and latitude, in degrees.
pub type At = [f64; 2];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shape {
    pub row: u64,
    pub kind: Kind,
    pub parts: Vec<Vec<At>>,
}

#[derive(Debug, Default, Serialize)]
pub struct Places {
    pub shapes: Vec<Shape>,
    /// Rows that were read.
    pub read: u64,
    /// Those without a place, and those whose value is none.
    pub none: u64,
    pub wrong: u64,
    /// What is measured otherwise than in degrees, by its SRID (0: it says
    /// none): not drawn.
    pub elsewhere: Option<u32>,
    /// There are more than were drawn.
    pub more: bool,
}

// ------------------------------------------------------------- the values

type Shapes = Vec<(Kind, Vec<Vec<At>>)>;
/// What one value tells, in the reference system of this number.
type Told = (u32, Shapes);

struct Wkb<'a> {
    b: &'a [u8],
    srid: u32,
    out: Shapes,
}

impl Wkb<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (a, rest) = self.b.split_first_chunk::<N>()?;
        self.b = rest;
        Some(*a)
    }

    fn number(&mut self, little: bool) -> Option<u32> {
        let b = self.take()?;
        Some(if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    }

    fn at(&mut self, little: bool, more: usize) -> Option<At> {
        let mut out = [0.0; 2];
        for i in 0..2 + more {
            let b = self.take()?;
            let v = if little { f64::from_le_bytes(b) } else { f64::from_be_bytes(b) };
            // Heights and measures are read over.
            if let Some(at) = out.get_mut(i) {
                *at = v;
            }
        }
        Some(out)
    }

    fn run(&mut self, little: bool, more: usize) -> Option<Vec<At>> {
        let n = self.number(little)? as usize;
        // No more than there is room for: the number is not to be trusted.
        if n > self.b.len() / (16 + 8 * more) {
            return None;
        }
        (0..n).map(|_| self.at(little, more)).collect()
    }

    fn shape(&mut self, deep: usize) -> Option<()> {
        let little = match self.take::<1>()? {
            [0] => false,
            [1] => true,
            _ => return None,
        };
        let code = self.number(little)?;
        if code & 0x2000_0000 != 0 {
            self.srid = self.number(little)?;
        }
        let (code, flags) = (code & 0x0fff_ffff, code >> 28);
        let more = match code / 1000 {
            0 => (flags >> 3 & 1) as usize + (flags >> 2 & 1) as usize,
            1 | 2 => 1,
            3 => 2,
            _ => return None,
        };
        match code % 1000 {
            1 => {
                let p = self.at(little, more)?;
                // An empty one is written as no numbers.
                if !p[0].is_nan() {
                    self.out.push((Kind::Point, vec![vec![p]]));
                }
            }
            2 => {
                let line = self.run(little, more)?;
                self.out.push((Kind::Line, vec![line]));
            }
            3 => {
                let n = self.number(little)? as usize;
                if n > self.b.len() / 4 {
                    return None;
                }
                let rings = (0..n).map(|_| self.run(little, more)).collect::<Option<_>>()?;
                self.out.push((Kind::Area, rings));
            }
            4..=7 if deep < 16 => {
                for _ in 0..self.number(little)? {
                    self.shape(deep + 1)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
}

fn wkb(b: &[u8]) -> Option<Told> {
    let whole = |b, srid| {
        let mut w = Wkb { b, srid, out: Vec::new() };
        w.shape(0)?;
        w.b.is_empty().then_some((w.srid, w.out))
    };
    // MySQL's own has the SRID before it.
    whole(b, 0).or_else(|| {
        let (srid, rest) = b.split_first_chunk::<4>()?;
        whole(rest, u32::from_le_bytes(*srid))
    })
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    if b.len() < 10 || !b.len().is_multiple_of(2) {
        return None;
    }
    b.as_chunks::<2>().0.iter().map(|p| Some(digit(p[0])? << 4 | digit(p[1])?)).collect()
}

/// `POINT(19 47)`, `SRID=4326;MULTIPOLYGON Z (((…`.
struct Wkt<'a> {
    rest: &'a str,
    out: Shapes,
}

impl<'a> Wkt<'a> {
    fn word(&mut self) -> String {
        self.rest = self.rest.trim_start();
        let n = self.rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(self.rest.len());
        let (w, rest) = self.rest.split_at(n);
        self.rest = rest.trim_start();
        w.to_ascii_uppercase()
    }

    fn eat(&mut self, c: char) -> bool {
        self.rest = self.rest.trim_start();
        let rest = self.rest.strip_prefix(c);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    /// `(…, …)`, each read by `one`.
    fn list<T>(&mut self, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        if !self.eat('(') {
            // One of none.
            return (self.word() == "EMPTY").then(Vec::new);
        }
        let mut out = vec![one(self)?];
        while self.eat(',') {
            out.push(one(self)?);
        }
        self.eat(')').then_some(out)
    }

    fn at(&mut self) -> Option<At> {
        self.rest = self.rest.trim_start();
        let n = self.rest.find([',', ')', '(']).unwrap_or(self.rest.len());
        let (p, rest) = self.rest.split_at(n);
        self.rest = rest;
        let mut all = p.split_whitespace().map(|n| n.parse::<f64>());
        Some([all.next()?.ok()?, all.next()?.ok()?])
    }

    fn line(&mut self) -> Option<Vec<At>> {
        self.list(Self::at)
    }

    fn shape(&mut self, deep: usize) -> Option<()> {
        let word = self.word();
        // Points of three or four numbers.
        for more in ["ZM", "Z", "M"] {
            let after = self.rest.get(..more.len()).is_some_and(|w| w.eq_ignore_ascii_case(more));
            if after && self.rest[more.len()..].trim_start().starts_with('(') {
                self.rest = &self.rest[more.len()..];
                break;
            }
        }
        match &*word {
            "POINT" => {
                let p = self.line()?;
                self.out.extend((!p.is_empty()).then(|| (Kind::Point, vec![p])));
            }
            "LINESTRING" => {
                let l = self.line()?;
                self.out.push((Kind::Line, vec![l]));
            }
            "POLYGON" => {
                let rings = self.list(Self::line)?;
                self.out.push((Kind::Area, rings));
            }
            "MULTIPOINT" => {
                // Each in parentheses of its own, or not.
                let own = |s: &mut Self| {
                    let own = s.eat('(');
                    let p = s.at()?;
                    (!own || s.eat(')')).then_some(p)
                };
                let all = self.list(own)?;
                self.out.extend(all.into_iter().map(|p| (Kind::Point, vec![vec![p]])));
            }
            "MULTILINESTRING" => {
                let all = self.list(Self::line)?;
                self.out.push((Kind::Line, all));
            }
            "MULTIPOLYGON" => {
                let all = self.list(|s| s.list(Self::line))?;
                self.out.extend(all.into_iter().map(|rings| (Kind::Area, rings)));
            }
            "GEOMETRYCOLLECTION" if deep < 16 => {
                self.list(|s| s.shape(deep + 1))?;
            }
            _ => return None,
        }
        Some(())
    }
}

fn wkt(s: &str) -> Option<Told> {
    let (srid, rest) = match s.get(..5).filter(|p| p.eq_ignore_ascii_case("SRID=")) {
        Some(_) => {
            let (n, rest) = s[5..].split_once(';')?;
            (n.trim().parse().ok()?, rest)
        }
        None => (0, s),
    };
    let mut w = Wkt { rest, out: Vec::new() };
    w.shape(0)?;
    w.rest.trim().is_empty().then_some((srid, w.out))
}

fn geojson(v: &serde_json::Value, deep: usize, out: &mut Shapes) -> Option<()> {
    type J = serde_json::Value;
    fn all<T>(v: &J, one: impl Fn(&J) -> Option<T>) -> Option<Vec<T>> {
        v.as_array()?.iter().map(one).collect()
    }
    let at = |v: &J| Some([v.get(0)?.as_f64()?, v.get(1)?.as_f64()?]);
    let line = |v: &J| all(v, at);
    let rings = |v: &J| all(v, line);
    let c = &v["coordinates"];
    match v["type"].as_str()? {
        "Point" => out.push((Kind::Point, vec![vec![at(c)?]])),
        "MultiPoint" => out.extend(line(c)?.into_iter().map(|p| (Kind::Point, vec![vec![p]]))),
        "LineString" => out.push((Kind::Line, vec![line(c)?])),
        "MultiLineString" => out.push((Kind::Line, rings(c)?)),
        "Polygon" => out.push((Kind::Area, rings(c)?)),
        "MultiPolygon" => out.extend(all(c, rings)?.into_iter().map(|r| (Kind::Area, r))),
        "Feature" if deep < 16 => geojson(&v["geometry"], deep + 1, out)?,
        kind @ ("GeometryCollection" | "FeatureCollection") if deep < 16 => {
            let inner = if kind.starts_with('G') { "geometries" } else { "features" };
            for one in v[inner].as_array()? {
                geojson(one, deep + 1, out)?;
            }
        }
        _ => return None,
    }
    Some(())
}

/// Two numbers with a comma between them.
fn two(s: &str) -> Option<[f64; 2]> {
    let (a, b) = s.split_once([',', ';'])?;
    Some([a.trim().parse().ok()?, b.trim().parse().ok()?])
}

fn told(s: &str) -> Option<Told> {
    let s = s.trim();
    let point = |at| Some((4326, vec![(Kind::Point, vec![vec![at]])]));
    match s.as_bytes().first()? {
        b'{' => {
            let mut out = Vec::new();
            geojson(&serde_json::from_str(s).ok()?, 0, &mut out)?;
            Some((4326, out))
        }
        // PostgreSQL's point: x first.
        b'(' => point(two(s.strip_prefix('(')?.strip_suffix(')')?)?),
        b'\\' => wkb(&unhex(s.strip_prefix("\\x")?)?),
        // As people and maps' addresses write it: the latitude first.
        b'-' | b'+' | b'0'..=b'9' if s.contains([',', ';']) => two(s).and_then(|[a, b]| point([b, a])),
        b'0' => wkb(&unhex(s.strip_prefix("0x").unwrap_or(s))?),
        _ => wkt(s),
    }
}

fn degrees([x, y]: &At) -> bool {
    (-180.0..=180.0).contains(x) && (-90.0..=90.0).contains(y)
}

/// In degrees; the SRID of what cannot be told in them.
fn on_earth((srid, mut all): Told) -> Result<Shapes, u32> {
    let points = |all: &mut Shapes, f: &mut dyn FnMut(&mut At)| {
        all.iter_mut().flat_map(|s| &mut s.1).flatten().for_each(f);
    };
    if matches!(srid, 3857 | 900_913 | 102_100) {
        let r = 6_378_137.0_f64;
        points(&mut all, &mut |p| {
            let y = (p[1] / r).sinh().atan().to_degrees();
            *p = [(p[0] / r).to_degrees(), y];
        });
    }
    let mut right = true;
    points(&mut all, &mut |p| right &= degrees(p));
    if right { Ok(all) } else { Err(srid) }
}

// ------------------------------------------------------------- the result

/// The names of a column that is one of two: its latitude or longitude, and
/// what is around that word.
fn half(name: &str) -> Option<(bool, String)> {
    let name = name.to_lowercase();
    for (word, latitude) in [
        ("latitude", true),
        ("longitude", false),
        ("szelesseg", true),
        ("szélesség", true),
        ("hosszusag", false),
        ("hosszúság", false),
        ("lat", true),
        ("lng", false),
        ("long", false),
        ("lon", false),
    ] {
        let Some(at) = name.find(word) else { continue };
        let (before, after) = (&name[..at], &name[at + word.len()..]);
        // `lat` of `plate` and `relation` is none.
        let ends = |c: Option<char>| c.is_none_or(|c| !c.is_alphabetic());
        if word.len() > 4 || ends(before.chars().last()) && ends(after.chars().next()) {
            return Some((latitude, format!("{before}*{after}")));
        }
    }
    None
}

/// The texts of a column among the first rows.
fn first(set: &ResultSet, column: usize) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(b) = set.batch(at).map_err(|e| e.to_string())? {
        at += 1;
        let a = b.column(column);
        for r in 0..b.num_rows() {
            if out.len() >= LOOKED {
                return Ok(out);
            }
            if !a.is_null(r) {
                let mut s = String::new();
                format::cell(&mut s, a, r, usize::MAX);
                out.push(s);
            }
        }
        // All of it NULL so far: it is not read to its end for that.
        if at > 20 {
            break;
        }
    }
    Ok(out)
}

/// Where the result tells of places, the likeliest first.
pub fn offered(set: &ResultSet) -> Result<Vec<Of>, String> {
    let mut out = Vec::new();
    let columns: &[ColumnInfo] = &set.columns;
    let halves: Vec<_> = columns.iter().map(|c| half(&c.name)).collect();
    for (i, h) in halves.iter().enumerate() {
        let Some((true, around)) = h else { continue };
        let other = halves.iter().position(|o| o.as_ref().is_some_and(|(l, a)| !l && a == around));
        let Some(j) = other else { continue };
        let fits = |c: usize, most: f64| -> Result<bool, String> {
            Ok(first(set, c)?.iter().all(|v| v.trim().parse::<f64>().is_ok_and(|v| v.abs() <= most)))
        };
        if fits(i, 90.0)? && fits(j, 180.0)? {
            out.push(Of::Two(i, j));
        }
    }
    for (i, c) in columns.iter().enumerate() {
        if c.numeric {
            continue;
        }
        let all = first(set, i)?;
        // `1,5; 2,5` may be anything: two numbers alone are taken by a name.
        let plain = |v: &String| v.trim_start().starts_with(|c: char| c.is_ascii_digit() || "+-".contains(c));
        let name = c.name.to_lowercase();
        let named =
            ["pos", "loc", "coord", "geo", "gps", "place", "hely", "koord"].iter().any(|w| name.contains(w));
        let reads = |v: &String| {
            told(v).is_some_and(|t| named || !(plain(v) && v.contains([',', ';'])) || t.0 != 4326)
        };
        if !all.is_empty() && all.iter().all(reads) {
            out.push(Of::One(i));
        }
    }
    Ok(out)
}

/// The places of the result's rows.
pub fn read(set: &ResultSet, of: Of, p: &Progress) -> Result<Places, String> {
    let mut out = Places::default();
    let (mut corners, mut at) = (0, 0);
    p.of.store(set.usage().rows, Relaxed);
    let wanted = match of {
        Of::Two(a, b) => vec![a, b],
        Of::One(a) => vec![a],
    };
    if wanted.iter().any(|&c| c >= set.columns.len()) {
        return Err("no such column".into());
    }
    while let Some(b) = set.batch(at).map_err(|e| e.to_string())? {
        at += 1;
        p.step(b.num_rows()).map_err(|e| e.to_string())?;
        for r in 0..b.num_rows() {
            let row = out.read;
            out.read += 1;
            let mut texts = Vec::with_capacity(2);
            for &c in &wanted {
                let a = b.column(c);
                if !a.is_null(r) {
                    let mut s = String::new();
                    format::cell(&mut s, a, r, usize::MAX);
                    texts.push(s);
                }
            }
            if texts.len() < wanted.len() {
                out.none += 1;
                continue;
            }
            let value = if let [lat, lon] = &texts[..] {
                let n = |s: &String| s.trim().parse::<f64>().ok();
                n(lat).zip(n(lon)).map(|(y, x)| (4326, vec![(Kind::Point, vec![vec![[x, y]]])]))
            } else {
                told(&texts[0])
            };
            let Some(value) = value else {
                out.wrong += 1;
                continue;
            };
            let shapes = match on_earth(value) {
                Ok(s) => s,
                Err(srid) => {
                    out.elsewhere.get_or_insert(srid);
                    out.wrong += 1;
                    continue;
                }
            };
            if shapes.is_empty() {
                out.none += 1;
            }
            corners += shapes.iter().flat_map(|s| &s.1).map(Vec::len).sum::<usize>();
            if corners > CORNERS {
                out.more = true;
                out.read -= 1;
                return Ok(out);
            }
            out.shapes.extend(shapes.into_iter().map(|(kind, parts)| Shape { row, kind, parts }));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use arrow_array::{ArrayRef, Float64Array, RecordBatch, StringArray};

    use super::*;

    fn one(s: &str) -> Shapes {
        on_earth(told(s).unwrap_or_else(|| panic!("{s}"))).unwrap()
    }

    const PEST: [f64; 2] = [19.0, 47.5];

    #[test]
    fn a_point_however_it_is_written() {
        let xy = "00000000000033400000000000C04740";
        for s in [
            "POINT(19 47.5)",
            "point z (19 47.5 120)",
            "SRID=4326;POINT (19 47.5)",
            "(19,47.5)",
            "47.5, 19",
            r#"{"type":"Point","coordinates":[19,47.5]}"#,
            r#"{"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[19,47.5,3]}}"#,
            // PostGIS, as it prints a value; with its height.
            &format!("0101000020E6100000{xy}"),
            &format!("01010000A0E6100000{xy}0000000000000000"),
            // MySQL: the SRID, then WKB; without one.
            &format!("\\xE61000000101000000{xy}"),
            &format!("\\x000000000101000000{xy}"),
        ] {
            assert_eq!(one(s), [(Kind::Point, vec![vec![PEST]])], "{s}");
        }
    }

    #[test]
    fn lines_areas_and_several() {
        assert_eq!(one("LINESTRING(1 2, 3 4)"), [(Kind::Line, vec![vec![[1.0, 2.0], [3.0, 4.0]]])]);
        let area = one("POLYGON((0 0, 9 0, 9 9, 0 0), (1 1, 2 1, 2 2, 1 1))");
        assert_eq!((area[0].0, area[0].1.len()), (Kind::Area, 2));
        assert_eq!(one("MULTIPOLYGON(((0 0, 9 0, 9 9, 0 0)), ((1 1, 2 1, 2 2, 1 1)))").len(), 2);
        assert_eq!(one("MULTIPOINT(1 2, 3 4)"), one("MULTIPOINT((1 2), (3 4))"));
        assert_eq!(one("GEOMETRYCOLLECTION(POINT(1 2), LINESTRING(1 2, 3 4))").len(), 2);
        assert!(one("POINT EMPTY").is_empty() && one("GEOMETRYCOLLECTION EMPTY").is_empty());
        let json = r#"{"type":"MultiLineString","coordinates":[[[1,2],[3,4]],[[5,6],[7,8]]]}"#;
        assert_eq!(one(json)[0].1.len(), 2);
    }

    #[test]
    fn what_is_no_place() {
        for s in [
            "",
            "x",
            "POINT",
            "POINT(1)",
            "POINT(1 2",
            "POINT(1 2) x",
            "{}",
            "{\"type\":\"Point\"}",
            "0x01",
            "1",
            "0101000020E6100000",
            "(1)",
            "(a,b)",
            "Zs,1",
            "2026-01-01",
            // A line of four thousand million corners.
            "0102000000FFFFFFFF00000000000033400000000000C04740",
        ] {
            assert!(told(s).is_none(), "{s}");
        }
        // Deeper than anybody means it.
        let deep = "GEOMETRYCOLLECTION(".repeat(5000);
        assert!(told(&deep).is_none());
        // Metres of another system, and those of the web's maps.
        assert_eq!(on_earth(told("SRID=23700;POINT(650000 240000)").unwrap()), Err(23700));
        let web = on_earth(told("SRID=3857;POINT(2115070.32 6024072.12)").unwrap()).unwrap();
        let [x, y] = web[0].1[0][0];
        assert!((x - 19.0).abs() < 0.01 && (y - 47.5).abs() < 0.05, "{x} {y}");
    }

    fn set(columns: &[(&str, ArrayRef)]) -> Arc<ResultSet> {
        let b = RecordBatch::try_from_iter(columns.iter().map(|(n, a)| (*n, Arc::clone(a)))).unwrap();
        let info = columns
            .iter()
            .map(|(n, a)| ColumnInfo {
                name: (*n).into(),
                type_name: String::new(),
                numeric: a.data_type().is_numeric(),
            })
            .collect();
        let path = std::env::temp_dir().join(format!("wb-places-{}", std::process::id()));
        let s = ResultSet::new(b.schema(), info, 1 << 20, path);
        s.push(b).unwrap();
        s
    }

    #[test]
    fn of_a_result() {
        let texts = |v: &[Option<&str>]| Arc::new(StringArray::from(v.to_vec())) as ArrayRef;
        let numbers = |v: &[Option<f64>]| Arc::new(Float64Array::from(v.to_vec())) as ArrayRef;
        let s = set(&[
            ("plate", texts(&[Some("1"), Some("2"), None])),
            ("shop_lat", numbers(&[Some(47.5), None, Some(46.0)])),
            ("shop_lon", numbers(&[Some(19.0), Some(18.0), Some(200.0)])),
            ("home_lon", numbers(&[Some(1.0), Some(1.0), Some(1.0)])),
            ("area", texts(&[Some("POINT(1 2)"), None, Some("LINESTRING(1 2, 3 4)")])),
            ("sizes", texts(&[Some("1,2"), Some("3,4"), None])),
            ("location", texts(&[Some("47.5, 19"), None, None])),
        ]);
        // The one longitude is off the earth: these are no degrees.
        assert_eq!(offered(&s).unwrap(), [Of::One(4), Of::One(6)]);
        let r = read(&s, Of::Two(1, 2), &Progress::default()).unwrap();
        assert_eq!((r.read, r.none, r.wrong, r.shapes.len()), (3, 1, 1, 1));
        assert_eq!(r.shapes[0], Shape { row: 0, kind: Kind::Point, parts: vec![vec![PEST]] });
        let r = read(&s, Of::One(4), &Progress::default()).unwrap();
        assert_eq!((r.shapes.len(), r.shapes[1].row, r.none), (2, 2, 1));
        assert!(read(&s, Of::One(9), &Progress::default()).is_err());
    }
}
