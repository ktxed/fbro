//! Analytical groups have no VFS entry. Their cursor indices follow all
//! real entries, so normal cursor lookup cannot resolve a group to a path.
use crate::state::{PanelStatus, PanelViewMode, SharedState};
use crate::ws::protocol::{now, EntrySchema as Entry, ServerMessage};
use chrono::{Local, TimeZone};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, LazyLock},
};
use tokio::sync::mpsc::Sender;

const LIMIT: usize = 200;
/// Independent of the listing's buffered scroll window.
#[derive(Clone, Debug, Serialize)]
pub struct Page {
    pub index: usize,
    pub size: usize,
    pub bytes: u64,
    pub entries: Vec<Entry>,
}

impl View {
    pub fn page(&self, entries: &[Entry], cursor: usize) -> Option<Page> {
        if self.mode != "flat" || entries.len() <= LIMIT || cursor >= entries.len() {
            return None;
        }
        let index = cursor / LIMIT;
        let start = index * LIMIT;
        let slice = &entries[start..(start + LIMIT).min(entries.len())];
        Some(Page {
            index,
            size: LIMIT,
            bytes: slice
                .iter()
                .filter_map(|e| e.size)
                .fold(0, u64::saturating_add),
            entries: slice.to_vec(),
        })
    }
}

// A connection may see cursor changes from listing commands, viewers or
// selection actions. Send the fixed slice only when crossing a boundary.
#[derive(Default)]
pub struct PageCache(HashMap<String, usize>);
impl PageCache {
    pub fn reset(&mut self, panels: &HashMap<String, crate::ws::protocol::PanelSnapshot>) {
        self.0 = panels
            .iter()
            .filter_map(|(id, p)| Some((id.clone(), p.disk_page.as_ref()?.index)))
            .collect();
    }

    pub async fn attach(&mut self, state: &SharedState, id: &str, patch: &mut serde_json::Value) {
        if let Some(page) = patch.get("diskPage") {
            self.0.remove(id);
            if let Some(index) = page["index"].as_u64() {
                self.0.insert(id.into(), index as usize);
            }
            return;
        }
        let Some(cursor) = patch["cursor"].as_u64().map(|v| v as usize) else {
            return;
        };
        let Some(&last) = self.0.get(id) else { return };
        if last == cursor / LIMIT {
            return;
        }
        let page = {
            let s = state.lock().await;
            let Some(p) = s.panels.get(id) else { return };
            if p.view_mode != PanelViewMode::Disk {
                return;
            }
            p.disk.view.page(&p.entries, cursor)
        };
        if let Some(page) = page {
            self.0.insert(id.into(), page.index);
            patch["diskPage"] = json!(page);
        }
    }
}

type Mix = BTreeMap<&'static str, u64>;
static TYPES: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    let types: BTreeMap<&str, &str> =
        serde_json::from_str(include_str!("../../../src/diskCategories.json")).unwrap();
    types
        .into_iter()
        .flat_map(|(kind, list)| list.split_whitespace().map(move |ext| (ext, kind)))
        .collect()
});
fn category(e: &Entry) -> &'static str {
    if e.kind == "directory" {
        return "Folders";
    }
    e.name
        .rsplit_once('.')
        .and_then(|(_, ext)| TYPES.get(ext.to_ascii_lowercase().as_str()).copied())
        .unwrap_or("Other")
}
fn mix(files: &[Entry], ids: &[usize]) -> Mix {
    let mut totals = Mix::new();
    for &i in ids {
        let n = totals.entry(category(&files[i])).or_default();
        *n = n.saturating_add(files[i].size.unwrap_or_default());
    }
    totals
}
fn bytes(m: &Mix) -> u64 {
    m.values().copied().fold(0, u64::saturating_add)
}

#[derive(Clone, Debug, Serialize)]
pub struct Group {
    name: String,
    count: usize,
    size: u64,
    mix: Mix,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct View {
    mode: String,
    trail: Vec<String>,
    groups: Vec<Group>,
    order: Vec<usize>,
    mix: Mix,
    count: usize,
    total: u64,
    revision: u64,
}
#[derive(Clone, Debug, Default)]
pub struct Disk {
    serial: Arc<tokio::sync::Mutex<()>>,
    // The loading patch clears the live cursor before the replacement scan completes.
    pub refresh_cursor: Option<usize>,
    path: String,
    files: Arc<Vec<Entry>>,
    pub view: View,
}
type Buckets = BTreeMap<String, Vec<usize>>;
fn ranges(ids: &[usize], prefix: &str, budget: usize) -> Buckets {
    // Keep range boundaries on 200-item pages. Each level must shrink,
    // including directory-only views with more than 20,000 children.
    let step = ids.len().div_ceil(budget).div_ceil(LIMIT).max(1) * LIMIT;
    ids.chunks(step)
        .enumerate()
        .map(|(i, chunk)| {
            (
                format!("{prefix} {}–{}", i * step + 1, i * step + chunk.len()),
                chunk.to_vec(),
            )
        })
        .collect()
}
fn split(
    files: &[Entry],
    ids: Vec<usize>,
    mode: &str,
    root: bool,
    total: u64,
) -> (Vec<usize>, Buckets) {
    if mode == "flat" || (ids.len() <= LIMIT && !(root && matches!(mode, "type" | "date"))) {
        return (ids, Buckets::new());
    }
    let (mut real, mut rest): (Vec<_>, Vec<_>) =
        ids.into_iter().partition(|&i| files[i].kind == "directory");
    let mut groups = Buckets::new();
    if real.len() > LIMIT - 40 && (real.len() > LIMIT || !rest.is_empty()) {
        groups = ranges(&real, "Folders", 100);
        real.clear()
    }
    if mode == "auto" && root {
        let n = rest
            .iter()
            .take(30)
            .take_while(|&&i| total > 0 && files[i].size.unwrap_or(0) >= total.div_ceil(100))
            .count();
        real.extend(rest.drain(..n));
    }
    let budget = LIMIT - real.len() - groups.len();
    if rest.is_empty() {
        return (real, groups);
    }
    if mode == "type" && root {
        for i in rest {
            groups
                .entry(category(&files[i]).into())
                .or_default()
                .push(i)
        }
    } else {
        let dates: Vec<_> = rest
            .iter()
            .map(|&i| {
                files[i]
                    .mtime
                    .as_ref()
                    .and_then(|m| m.parse().ok())
                    .and_then(|s| Local.timestamp_opt(s, 0).single())
            })
            .collect::<Vec<_>>();
        for fmt in ["%Y", "%Y · %B", "%Y-%m-%d"] {
            let mut by_date = Buckets::new();
            for (&i, date) in rest.iter().zip(&dates) {
                let name = date
                    .map(|d| d.format(fmt).to_string())
                    .unwrap_or_else(|| "Undated".into());
                by_date.entry(name).or_default().push(i);
            }
            if by_date.len() > budget {
                break;
            }
            if by_date.len() > 1 {
                groups.extend(by_date);
                return (real, groups);
            }
        }
        if rest.len() <= budget {
            real.extend(rest)
        } else {
            groups.extend(ranges(&rest, "Files", budget))
        }
    }
    (real, groups)
}
impl Disk {
    fn project(&mut self, focus: Option<(bool, String)>) -> (Vec<Entry>, usize) {
        let files = &self.files;
        let v = &mut self.view;
        let mut ids = (0..files.len()).collect::<Vec<_>>();
        let mut depth = 0;
        loop {
            v.count = ids.len();
            v.mix = mix(files, &ids);
            v.total = bytes(&v.mix);
            let (real, mut buckets) = split(files, ids, &v.mode, depth == 0, v.total);
            if let Some(next) = v.trail.get(depth).and_then(|key| buckets.remove(key)) {
                ids = next;
                depth += 1;
                continue;
            }
            v.trail.truncate(depth);
            let entries: Vec<_> = real.iter().map(|&i| files[i].clone()).collect();
            v.groups = buckets
                .into_iter()
                .map(|(name, items)| {
                    let mix = mix(files, &items);
                    Group {
                        name,
                        count: items.len(),
                        size: bytes(&mix),
                        mix,
                    }
                })
                .collect();
            v.order.clear();
            if !v.groups.is_empty() {
                v.order = (0..entries.len() + v.groups.len()).collect();
                v.order.sort_by_key(|&i| {
                    std::cmp::Reverse(if i < entries.len() {
                        entries[i].size
                    } else {
                        Some(v.groups[i - entries.len()].size)
                    })
                });
            }
            let cursor = focus
                .and_then(|(group, name)| {
                    if group {
                        v.groups
                            .iter()
                            .position(|g| g.name == name)
                            .map(|i| entries.len() + i)
                    } else {
                        entries.iter().position(|e| e.name == name)
                    }
                })
                .unwrap_or_else(|| v.order.first().copied().unwrap_or(0));
            v.revision += 1;
            return (entries, cursor);
        }
    }
}

pub struct Scan {
    pub path: String,
    pub files: Vec<Entry>,
    pub hint: Option<String>,
    pub selection_names: Option<Vec<String>>,
    pub git: Option<crate::git::GitRepoStatus>,
}

pub async fn update(
    state: &SharedState,
    tx: &Sender<ServerMessage>,
    id: String,
    epoch: u64,
    scan: Option<Scan>,
    args: serde_json::Value,
) {
    // A watcher refresh and a drill-down can arrive together. Serialize
    // projections per panel without holding SharedState during grouping.
    let serial = {
        let s = state.lock().await;
        let Some(p) = s.panels.get(&id) else { return };
        p.disk.serial.clone()
    };
    let _projection = serial.lock().await;
    let (mut disk, mut focus, revision, mut marks, previous_index) = {
        let s = state.lock().await;
        let Some(p) = s.panels.get(&id) else { return };
        if p.view_mode != PanelViewMode::Disk || p.panel_epoch != epoch {
            return;
        }
        let mut d = p.disk.clone();
        let rank = d.refresh_cursor.take().unwrap_or(p.cursor);
        let focus = if let Some(e) = p.entries.get(p.cursor) {
            Some((false, e.name.clone()))
        } else if d.view.mode == "flat" && d.path == p.path {
            d.files.get(rank).map(|e| (false, e.name.clone()))
        } else {
            d.view
                .groups
                .get(p.cursor.saturating_sub(p.entries.len()))
                .map(|g| (true, g.name.clone()))
        };
        let marks = if scan.is_some() {
            p.selection
                .iter()
                .filter_map(|&i| p.entries.get(i).map(|e| e.name.clone()))
                .collect::<std::collections::HashSet<_>>()
        } else {
            Default::default()
        };
        (d, focus, p.disk.view.revision, marks, rank)
    };
    let git_update = scan.as_ref().map(|s| s.git.clone());
    let rescan = scan.is_some();
    if let Some(Scan {
        path,
        files,
        hint,
        selection_names,
        ..
    }) = scan
    {
        if marks.is_empty() {
            marks.extend(selection_names.unwrap_or_default());
        }
        if disk.path != path {
            disk.view.trail.clear();
            focus = None;
        }
        if focus.is_none() {
            focus = hint.map(|n| (false, n));
        }
        disk.path = path;
        disk.files = Arc::new(files);
        if disk.view.mode.is_empty() {
            disk.view.mode = "auto".into()
        }
    } else {
        if args["revision"].as_u64() != Some(revision) {
            return;
        }
        focus = None;
        if let Some(mode @ ("auto" | "type" | "date" | "flat")) = args["mode"].as_str() {
            disk.view.mode = mode.into();
            disk.view.trail.clear()
        } else if args["up"] == true {
            focus = disk.view.trail.pop().map(|n| (true, n))
        } else if let Some(group) = args["group"]
            .as_str()
            .and_then(|n| disk.view.groups.iter().find(|g| g.name == n))
        {
            disk.view.trail.push(group.name.clone())
        } else {
            return;
        }
    }
    let Ok((disk, entries, cursor, selection)) = tokio::task::spawn_blocking(move || {
        if rescan {
            super::scan::rank_usage(Arc::make_mut(&mut disk.files).as_mut_slice());
        }
        let restore = rescan && disk.view.mode == "flat";
        let (entries, mut cursor) = disk.project(focus.clone());
        // If refresh removed the focused file, keep its rank or clamp to the new end.
        if restore
            && focus.is_some_and(|(_, name)| entries.get(cursor).is_none_or(|e| e.name != name))
        {
            cursor = previous_index.min(entries.len().saturating_sub(1));
        }
        let selection: Vec<_> = if marks.is_empty() {
            vec![]
        } else {
            entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| marks.contains(&e.name).then_some(i))
                .collect()
        };
        (disk, entries, cursor, selection)
    })
    .await
    else {
        return;
    };
    let count = entries.len();
    let windowed = count > super::scan::WINDOWED_THRESHOLD;
    let start = cursor.saturating_sub(100).min(count.saturating_sub(LIMIT));
    let mut patch = json!({
        "status": "ready", "panelEpoch": epoch, "diskView": disk.view,
        "totalSize": disk.view.total, "cursor": cursor, "selection": selection,
        "selectedEntries": super::scan::build_selected_entries(&entries, &selection), "totalCount": null, "windowStart": null, "diskPage": disk.view.page(&entries, cursor)
    });
    if let Some(git) = &git_update {
        patch["git"] = json!(git);
    }
    if windowed {
        patch["totalCount"] = json!(count);
        patch["windowStart"] = json!(start);
        patch["windowEntries"] = json!(&entries[start..start + LIMIT]);
    } else {
        patch["entries"] = json!(entries)
    }
    let version = {
        let mut s = state.lock().await;
        let Some(p) = s.panels.get_mut(&id) else {
            return;
        };
        if p.panel_epoch != epoch
            || p.view_mode != PanelViewMode::Disk
            || p.path != disk.path
            || p.disk.view.revision != revision
        {
            return;
        }
        p.disk = disk;
        p.entries = entries;
        p.cursor = cursor;
        p.selection = selection;
        if let Some(git) = git_update {
            p.git = git;
        }
        p.status = PanelStatus::Ready;
        p.windowed = windowed;
        p.window_start = if windowed { start } else { 0 };
        p.window_count = LIMIT.min(count);
        p.window_version += 1;
        if windowed {
            patch["windowVersion"] = json!(p.window_version)
        }
        p.version += 1;
        p.version
    };
    super::scan::send_atomic_panel_patch(
        state,
        tx,
        ServerMessage::StatePatch {
            timestamp: now(),
            domain: "panels".into(),
            entity_id: Some(id),
            version,
            patch,
        },
    )
    .await;
}
impl View {
    pub fn group_count(&self) -> usize {
        self.groups.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Disk {
        let mut files: Vec<_> = (0..12000)
            .map(|i| Entry {
                name: format!("{i}.JPG"),
                kind: "file".into(),
                size: Some(1),
                mtime: Some(
                    if i % 2 == 0 {
                        "1705000000"
                    } else {
                        "1737000000"
                    }
                    .into(),
                ),
                ..Default::default()
            })
            .collect();
        files[0].size = Some(3000);
        files[0].name = "movie.MKV".into();
        Disk {
            files: Arc::new(files),
            view: View {
                mode: "auto".into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }
    #[test]
    fn flat_pages_cover_each_rank_once() {
        let d = View {
            mode: "flat".into(),
            ..Default::default()
        };
        for count in [0, 1, 199, 200, 201, 400, 401, 12294] {
            let files: Vec<_> = (0..count)
                .map(|i| Entry {
                    name: i.to_string(),
                    size: Some(i as u64),
                    ..Default::default()
                })
                .collect();
            if count <= LIMIT {
                assert!(d.page(&files, 0).is_none());
                continue;
            }
            let mut seen = 0;
            for start in (0..count).step_by(LIMIT) {
                let page = d.page(&files, (start + LIMIT - 1).min(count - 1)).unwrap();
                assert_eq!(page.index * page.size, start);
                assert_eq!(
                    page.bytes,
                    (start..(start + LIMIT).min(count))
                        .map(|i| i as u64)
                        .sum::<u64>()
                );
                for e in page.entries {
                    assert_eq!(e.name, seen.to_string());
                    seen += 1
                }
            }
            assert_eq!(seen, count);
            assert!(View::default().page(&files, 0).is_none());
        }
    }

    #[test]
    fn large_folder() {
        let mut d = sample();
        let (real, cursor) = d.project(None);
        assert_eq!(real.len(), 1);
        assert_eq!(d.view.groups.len(), 2);
        assert_eq!(d.view.groups[cursor - real.len()].name, "2025");
        assert_eq!(d.view.mix["Video"], 3000);
        assert_eq!(d.view.total, 14999);
        assert_eq!(d.view.groups.iter().map(|g| g.count).sum::<usize>(), 11999);
        assert_eq!(d.view.groups.iter().map(|g| g.size).sum::<u64>(), 11999);
        d.view.trail.push("2025".into());
        d.project(None);
        assert_eq!(d.view.count, 6000);
        assert_eq!(d.view.groups.len(), 30);
        d.view.trail.push(d.view.groups[0].name.clone());
        assert_eq!(d.project(None).0.len(), 200);
    }
    #[test]
    fn ranges_always_make_progress() {
        let ids: Vec<_> = (0..40_000).collect();
        let buckets = ranges(&ids, "Folders", 100);
        assert_eq!(buckets.len(), 100);
        assert!(buckets.values().all(|chunk| chunk.len() == 400));
    }

    #[test]
    fn undated_and_empty_files() {
        let mut d = sample();
        let files = Arc::make_mut(&mut d.files);
        files[1].mtime = None;
        files[1].size = None;
        files[2].size = Some(0);
        d.project(None);
        let g = d.view.groups.iter().find(|g| g.name == "Undated").unwrap();
        assert_eq!((g.count, g.size), (1, 0));
        d.view.trail.push("Undated".into());
        assert_eq!(d.project(None).0[0].name, "1.JPG");
    }

    #[test]
    fn modes() {
        let mut d = sample();
        d.view.mode = "type".into();
        d.project(None);
        assert_eq!(d.view.groups.len(), 2);
        d.view.mode = "flat".into();
        assert_eq!(d.project(None).0.len(), 12000);
        d.view.mode = "date".into();
        d.project(None);
        assert_eq!(d.view.groups.len(), 2);
        d.view.trail.push("missing".into());
        d.project(None);
        assert!(d.view.trail.is_empty());
    }
}
