//! Local metadata index and the viewport projection of a Geo Grid listing.
use crate::{
    state::{PanelStatus, PanelViewMode, SharedState},
    ws::protocol::{now, EntrySchema, ServerMessage},
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::mpsc::Sender;

type Point = [f64; 2];
type Media = (EntrySchema, Point);
type Group = Vec<(usize, String, Point)>;
#[derive(Default, Clone, Debug)]
pub struct Geo {
    rows: bool,
    epoch: u64,
    items: Arc<Vec<Media>>,
    pub bounds: Option<[f64; 4]>,
}
impl Geo {
    pub fn layout(&self) -> &'static str {
        if self.rows {
            "list"
        } else {
            "grid"
        }
    }
}

fn cache() -> Option<Connection> {
    let c = Connection::open(crate::config::config_dir().join("geo-cache.sqlite3")).ok()?;
    init(c)
}

fn init(c: Connection) -> Option<Connection> {
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
        CREATE TABLE IF NOT EXISTS gps(path TEXT PRIMARY KEY, modified INTEGER, size INTEGER, lon REAL, lat REAL)").ok()?;
    Some(c)
}

pub fn clear_cache() {
    if let Some(c) = cache() {
        let _ = c.execute("DELETE FROM gps", []);
    }
}

fn usable_location(&[lon, lat]: &Point) -> bool {
    // Some cameras use Null Island as a placeholder when GPS is unavailable.
    (lon != 0.0 || lat != 0.0) && lon.abs() <= 180.0 && lat.abs() <= 90.0
}

fn read(path: &Path) -> Option<Option<Point>> {
    use nom_exif::{MediaKind, MediaParser, MediaSource};
    let source = MediaSource::open(path).ok()?;
    let mut parser = MediaParser::new();
    let gps = match source.kind() {
        MediaKind::Image => match parser.parse_exif(source) {
            Ok(exif) => exif.parse_gps().ok()?,
            Err(nom_exif::Error::ExifNotFound) => None,
            Err(_) => return None,
        },
        MediaKind::Track => parser.parse_track(source).ok()?.gps_info().cloned(),
    };
    Some(
        gps.and_then(|g| Some([g.longitude_decimal()?, g.latitude_decimal()?]))
            .filter(usable_location),
    )
}

fn supports_metadata(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg"
            | "jpeg"
            | "heic"
            | "heif"
            | "tiff"
            | "tif"
            | "png"
            | "webp"
            | "avif"
            | "mov"
            | "mp4"
            | "m4v"
            | "mkv"
            | "webm"
            | "cr3"
            | "raf"
            | "iiq"
            | "dng"
    )
}

fn lookup(db: Option<&Connection>, path: &Path) -> Option<Point> {
    if !supports_metadata(path) {
        return None;
    }
    lookup_media(db, path)
}

fn lookup_media(db: Option<&Connection>, path: &Path) -> Option<Point> {
    let meta = path.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let key = path.to_str()?;
    let stamp = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos() as i64;
    const SELECT: &str = "SELECT lon,lat FROM gps WHERE path=? AND modified=? AND size=?";
    if let Some(mut query) = db.and_then(|c| c.prepare_cached(SELECT).ok()) {
        if let Ok(hit) = query.query_row(params![key, stamp, meta.len() as i64], |r| {
            Ok(r.get::<_, Option<f64>>(0)?
                .zip(r.get::<_, Option<f64>>(1)?)
                .map(|(x, y)| [x, y]))
        }) {
            return hit.filter(usable_location);
        }
    }
    let point = read(path)?;
    const INSERT: &str = "INSERT OR REPLACE INTO gps VALUES(?,?,?,?,?)";
    if let Some(mut insert) = db.and_then(|c| c.prepare_cached(INSERT).ok()) {
        let _ = insert.execute(params![
            key,
            stamp,
            meta.len() as i64,
            point.map(|p| p[0]),
            point.map(|p| p[1])
        ]);
    }
    point
}

pub fn has_location(path: &Path) -> bool {
    supports_metadata(path) && lookup_media(cache().as_ref(), path).is_some()
}

pub fn warm(path: &str) {
    thread_local! {static DB:Option<Connection>=cache();}
    DB.with(|db| {
        lookup(db.as_ref(), Path::new(path));
    });
}

// Web Mercator, matching OpenLayers' default projection.
fn project([lon, lat]: Point) -> Point {
    let r = 6378137.;
    [
        lon.to_radians() * r,
        lat.clamp(-85.05112878, 85.05112878)
            .to_radians()
            .tan()
            .asinh()
            * r,
    ]
}

pub async fn scan(
    state: &SharedState,
    tx: &Sender<ServerMessage>,
    id: String,
    epoch: u64,
    root: PathBuf,
    entries: Vec<EntrySchema>,
    cursor_hint: Option<String>,
) {
    // Dropping the scan future disconnects the worker at the next file boundary.
    let (done, rx) = tokio::sync::oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let db = cache();
        let mut focus = None;
        let mut items = vec![];
        let mut bounds: Option<[f64; 4]> = None;
        for entry in entries {
            if done.is_closed() {
                return;
            }
            if entry.kind != "file" {
                continue;
            }
            if let Some([x, y]) = lookup(db.as_ref(), &root.join(&entry.name)).map(project) {
                let b = bounds.get_or_insert([x, y, x, y]);
                *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
                if cursor_hint.as_ref() == Some(&entry.name) {
                    focus = Some((entry.name.clone(), [x, y]));
                }
                items.push((entry, [x, y]));
            }
        }
        let _ = done.send((Arc::new(items), bounds, focus));
    });
    let Ok((items, bounds, focus)) = rx.await else {
        return;
    };
    let (version, layout) = {
        let mut s = state.lock().await;
        let Some(p) = s.panels.get_mut(&id) else {
            return;
        };
        if p.panel_epoch != epoch || p.view_mode != PanelViewMode::Geo {
            return;
        }
        p.geo.items = items;
        p.geo.epoch = epoch;
        p.geo.bounds = bounds;
        p.version += 1;
        (p.version, p.geo.layout())
    };
    send(
        state,
        tx,
        id.clone(),
        version,
        json!({"geoBounds":bounds,"geoLayout":layout,"panelEpoch":epoch,"geoScan":version,"geoFocus":focus}),
    )
    .await;
    if bounds.is_none() {
        update(
            state,
            tx,
            id,
            "SetGeoViewport",
            &json!({"panelEpoch":epoch,"extent":[0,0,0,0],"resolution":1}),
        )
        .await;
    }
}

async fn send(
    state: &SharedState,
    tx: &Sender<ServerMessage>,
    id: String,
    version: u64,
    patch: Value,
) {
    super::scan::send_atomic_panel_patch(
        state,
        tx,
        ServerMessage::StatePatch {
            domain: "panels".into(),
            entity_id: Some(id),
            version,
            timestamp: now(),
            patch,
        },
    )
    .await;
}

#[derive(serde::Deserialize)]
struct View {
    extent: [f64; 4],
    resolution: f64,
    only: Option<String>,
    focus: Option<String>,
}

fn cluster(items: &[Media], view: &View) -> (Vec<EntrySchema>, Vec<Group>) {
    let [left, bottom, right, top] = view.extent;
    let mut entries = vec![];
    let mut groups: Vec<Group> = vec![];
    let mut cells = HashMap::<(i32, i32), usize>::new();
    for (e, [x, y]) in items {
        if *x < left || *x > right || *y < bottom || *y > top {
            continue;
        }
        let cell = (
            ((x - left) / (view.resolution * 90.)).floor() as i32,
            ((top - y) / (view.resolution * 80.)).floor() as i32,
        );
        // Adjacent cells can still contain overlapping pins. Check their
        // anchors before creating another one, retaining listing order.
        let mut nearby = None;
        'neighbors: for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(&i) = cells.get(&(cell.0.saturating_add(dx), cell.1.saturating_add(dy)))
                {
                    let [cx, cy] = groups[i][0].2;
                    if (x - cx).abs() < 90. * view.resolution
                        && (y - cy).abs() < 80. * view.resolution
                    {
                        nearby = Some(i);
                        break 'neighbors;
                    }
                }
            }
        }
        let group = nearby.unwrap_or_else(|| {
            let index = groups.len();
            cells.insert(cell, index);
            groups.push(vec![]);
            index
        });
        groups[group].push((entries.len(), e.name.clone(), [*x, *y]));
        entries.push(e.clone());
    }
    if let Some(name) = &view.only {
        groups.retain(|g| g.iter().any(|(_, n, _)| n == name));
        if let Some(g) = groups.first_mut() {
            entries = g
                .iter_mut()
                .enumerate()
                .map(|(i, m)| {
                    let e = entries[m.0].clone();
                    m.0 = i;
                    e
                })
                .collect();
        } else {
            entries.clear()
        }
    }
    (entries, groups)
}

pub async fn update(
    state: &SharedState,
    tx: &Sender<ServerMessage>,
    id: String,
    name: &str,
    args: &Value,
) {
    let epoch = args["panelEpoch"].as_u64();
    let items = {
        let mut s = state.lock().await;
        let Some(p) = s.panels.get_mut(&id) else {
            return;
        };
        if p.view_mode != PanelViewMode::Geo || Some(p.panel_epoch) != epoch {
            return;
        }
        if name == "SetGeoLayout" {
            p.geo.rows = match args["layout"].as_str() {
                Some("list") => true,
                Some("grid") => false,
                _ => return,
            };
            p.version += 1;
            let version = p.version;
            let patch = json!({"geoLayout":p.geo.layout()});
            p.thumbnail_viewport = None;
            crate::ws::runtime::refresh_thumb_visibility(&s);
            drop(s);
            send(state, tx, id, version, patch).await;
            return;
        }
        if p.geo.epoch != p.panel_epoch {
            return;
        }
        p.geo.items.clone()
    };
    let Ok(view) = serde_json::from_value::<View>(args.clone()) else {
        return;
    };
    if view.resolution <= 0. {
        return;
    }
    let data = items.clone();
    let focus = view.focus.clone();
    let Ok((entries, groups)) = tokio::task::spawn_blocking(move || {
        let (entries, groups) = cluster(&data, &view);
        (entries, json!(groups))
    })
    .await
    else {
        return;
    };
    let total = entries.len();
    let bytes: u64 = entries.iter().filter_map(|e| e.size).sum();
    let (version, mut patch) = {
        let mut s = state.lock().await;
        let Some(p) = s.panels.get_mut(&id) else {
            return;
        };
        if p.view_mode != PanelViewMode::Geo
            || Some(p.panel_epoch) != epoch
            || !Arc::ptr_eq(&p.geo.items, &items)
        {
            return;
        }
        let cursor = focus
            .as_deref()
            .or_else(|| p.entries.get(p.cursor).map(|e| e.name.as_str()));
        let selected: HashSet<_> = p
            .selection
            .iter()
            .filter_map(|&i| p.entries.get(i).map(|e| &e.name))
            .collect();
        p.cursor = entries
            .iter()
            .position(|e| Some(e.name.as_str()) == cursor)
            .unwrap_or(0);
        p.selection = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| selected.contains(&e.name).then_some(i))
            .collect();
        p.entries = entries;
        p.status = PanelStatus::Ready;
        p.version += 1;
        p.windowed = total > super::scan::WINDOWED_THRESHOLD;
        let count = if p.windowed {
            super::scan::INITIAL_WINDOW_SIZE
        } else {
            total
        };
        let start = p.cursor.saturating_sub(count / 2).min(total - count);
        p.window_start = start;
        p.window_count = count;
        p.window_version += 1;
        let mut patch = json!({"panelEpoch":epoch,"status":"ready","cursor":p.cursor,"selection":p.selection,
          "selectedEntries":crate::ws::runtime::selected_entries_for_panel(p),"totalSize":bytes,
          "totalCount":p.windowed.then_some(total),"windowStart":p.windowed.then_some(start),
          "windowVersion":p.window_version,"geoCount":items.len()});
        patch[if p.windowed {
            "windowEntries"
        } else {
            "entries"
        }] = json!(&p.entries[start..start + count]);
        (p.version, patch)
    };
    patch["geoGroups"] = groups;
    send(state, tx, id, version, patch).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn null_island_is_the_only_excluded_point_on_the_axes() {
        assert!(!usable_location(&[0., 0.]));
        assert!(!usable_location(&[-0., 0.]));
        assert!(usable_location(&[0., 51.48]));
        assert!(usable_location(&[-78.45, 0.]));
        assert!(usable_location(&[0.0001, -0.0001]));
    }

    #[test]
    fn metadata_cache() {
        let db = init(Connection::open_in_memory().unwrap()).unwrap();
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/e2e/smoke/fixtures");
        for ext in ["jpg", "mov"] {
            let path = root.join(format!("geo.{ext}"));
            let [lon, lat] =
                lookup(Some(&db), &path).unwrap_or_else(|| panic!("missing GPS for {ext}"));
            assert!((lon - 9.25).abs() < 0.001 && (lat - 45.9833).abs() < 0.001);
            db.execute("UPDATE gps SET lon=0,lat=0", []).unwrap();
            assert_eq!(lookup(Some(&db), &path), None);
            db.execute("UPDATE gps SET lon=NULL,lat=NULL", []).unwrap();
            assert_eq!(lookup(Some(&db), &path), None);
            db.execute("UPDATE gps SET modified=0", []).unwrap();
            assert!(lookup(Some(&db), &path).is_some());
            db.execute("UPDATE gps SET size=0, lon=NULL, lat=NULL", [])
                .unwrap();
            assert!(lookup(Some(&db), &path).is_some());
        }
    }

    #[test]
    fn projection() {
        assert_eq!(project([0., 0.]), [0., 0.]);
        assert!((project([180., 90.])[1] - 20037508.).abs() < 1.);
    }
    #[test]
    fn large_cluster_preserves_every_index_across_listing_windows() {
        let items: Vec<_> = (0..10_000)
            .map(|i| {
                (
                    EntrySchema {
                        name: format!("{i}.jpg"),
                        kind: "file".into(),
                        ..Default::default()
                    },
                    [if i % 2 == 0 { 89. } else { 91. }, 0.],
                )
            })
            .collect();
        let v = View {
            extent: [0., 0., 500., 100.],
            resolution: 1.,
            only: None,
            focus: None,
        };
        let (entries, groups) = cluster(&items, &v);
        assert_eq!(entries.len(), items.len());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].len(), items.len());
        for (index, name, _) in &groups[0] {
            assert_eq!(entries[*index].name, *name);
        }
    }

    #[test]
    fn drill() {
        let items: Vec<_> = [1., 1., 55., 150.]
            .into_iter()
            .enumerate()
            .map(|(i, x)| {
                (
                    EntrySchema {
                        name: i.to_string(),
                        kind: "file".into(),
                        ..Default::default()
                    },
                    [x, 0.],
                )
            })
            .collect();
        let mut v = View {
            extent: [0., 0., 100., 50.],
            resolution: 1.,
            only: None,
            focus: None,
        };
        assert_eq!(cluster(&items, &v).1.len(), 1);
        v.resolution = 0.2;
        assert_eq!(cluster(&items, &v).1.len(), 2);
        v.only = Some("1".into());
        assert_eq!(cluster(&items, &v).0.len(), 2);
    }
}
