use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use super::{
    color_class_for_entry, format_mtime, icon_name_for_entry, DirChild, LinkInfo, VfsDriver,
    VfsEntry, VfsError, VfsKind,
};
use crate::ws::protocol::{FilterSpec, SortSpec};

#[cfg(unix)]
#[path = "local/unix.rs"]
mod links;
#[cfg(windows)]
#[path = "local/windows.rs"]
mod links;

pub struct LocalFsDriver;

fn compare_entries(a: &VfsEntry, b: &VfsEntry, sort: &SortSpec) -> std::cmp::Ordering {
    let a_dir = a.kind == VfsKind::Directory
        || (a.kind == VfsKind::Symlink && a.target_kind == Some(VfsKind::Directory));
    let b_dir = b.kind == VfsKind::Directory
        || (b.kind == VfsKind::Symlink && b.target_kind == Some(VfsKind::Directory));
    if a_dir != b_dir {
        return b_dir.cmp(&a_dir);
    }
    let ord = match sort.by.as_str() {
        "size" => a.size.unwrap_or(0).cmp(&b.size.unwrap_or(0)),
        "date" => a.mtime.cmp(&b.mtime),
        "kind" => {
            let ext = |entry: &VfsEntry| -> String {
                entry
                    .name
                    .rfind('.')
                    .map(|index| entry.name[index + 1..].to_lowercase())
                    .unwrap_or_default()
            };
            ext(a).cmp(&ext(b))
        }
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    }
    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    .then_with(|| a.name.cmp(&b.name));
    if sort.order == "desc" {
        ord.reverse()
    } else {
        ord
    }
}

pub(crate) fn normalize_path(path: std::path::PathBuf) -> String {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        let ordinary = if let Some(share) = raw.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{share}")
        } else if let Some(drive) = raw.strip_prefix(r"\\?\").filter(|rest| {
            rest.as_bytes().get(1) == Some(&b':')
        }) {
            drive.to_string()
        } else {
            raw.into_owned()
        };
        return ordinary.replace('\\', "/");
    }
    #[cfg(not(windows))]
    path.to_string_lossy().to_string()
}

#[cfg(unix)]
fn format_permissions(meta: &fs::Metadata) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = meta.permissions().mode();
    let bits = |shift: u32| -> [char; 3] {
        let b = (mode >> shift) & 7;
        [
            if b & 4 != 0 { 'r' } else { '-' },
            if b & 2 != 0 { 'w' } else { '-' },
            if b & 1 != 0 { 'x' } else { '-' },
        ]
    };
    let [ur, uw, ux] = bits(6);
    let [gr, gw, gx] = bits(3);
    let [or, ow, ox] = bits(0);
    Some(format!("{ur}{uw}{ux}{gr}{gw}{gx}{or}{ow}{ox}"))
}

#[cfg(not(unix))]
fn format_permissions(meta: &fs::Metadata) -> Option<String> {
    Some(
        if meta.permissions().readonly() {
            "r-"
        } else {
            "rw"
        }
        .to_string(),
    )
}

fn map_io_err(path: &str, e: std::io::Error) -> VfsError {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => VfsError::PermissionDenied(e.to_string()),
        std::io::ErrorKind::NotFound => VfsError::NotFound(path.to_string()),
        std::io::ErrorKind::AlreadyExists => VfsError::AlreadyExists(path.to_string()),
        _ => VfsError::IOError(e.to_string()),
    }
}

impl VfsDriver for LocalFsDriver {
    fn is_local(&self) -> bool {
        true
    }

    fn supports_thumbnails(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn local_path(&self, path: &str) -> Option<std::path::PathBuf> {
        Some(std::path::PathBuf::from(path))
    }

    // ── Listing & navigation ────────────────────────────────────────────────

    fn list(
        &self,
        path: &str,
        sort: &SortSpec,
        filter: Option<&FilterSpec>,
        show_hidden: bool,
    ) -> Result<Vec<VfsEntry>, VfsError> {
        let dir = fs::read_dir(path).map_err(|e| map_io_err(path, e))?;

        // Filter out hidden files unless show_hidden is true
        let hide_hidden = !show_hidden;

        // Build the filter regex once before iterating entries.
        // Pattern syntax: glob-like with * as wildcard, | as OR separator.
        // Parts with * are anchored full-match; parts without * are substring searches.
        // Matching is case-insensitive.
        let filter_re: Option<regex::Regex> = filter.and_then(|f| {
            if f.mode != "glob" || f.value.trim().is_empty() {
                return None;
            }
            let regex_str = f
                .value
                .split('|')
                .map(|part| {
                    let part = part.trim();
                    if part.contains('*') {
                        // Glob: anchor and convert * to .*
                        let escaped: String = part
                            .chars()
                            .map(|ch| match ch {
                                '*' => ".*".to_string(),
                                '.' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$'
                                | '\\' => format!("\\{ch}"),
                                _ => ch.to_string(),
                            })
                            .collect();
                        format!("^{escaped}$")
                    } else {
                        // Substring: escape only, match anywhere
                        part.chars()
                            .map(|ch| match ch {
                                '.' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$'
                                | '|' | '\\' | '*' => format!("\\{ch}"),
                                _ => ch.to_string(),
                            })
                            .collect()
                    }
                })
                .collect::<Vec<_>>()
                .join("|");
            regex::RegexBuilder::new(&regex_str)
                .case_insensitive(true)
                .build()
                .ok()
        });

        let mut entries: Vec<VfsEntry> = Vec::new();

        for entry_result in dir {
            let entry = match entry_result {
                Ok(e) => e,
                Err(_) => continue,
            };

            let name = entry.file_name().to_string_lossy().to_string();

            // Skip hidden files unless show_hidden is enabled
            if hide_hidden && name.starts_with('.') && name != ".." {
                continue;
            }

            if let Some(re) = &filter_re {
                if !re.is_match(&name) {
                    continue;
                }
            }

            // Windows already supplies non-following metadata during enumeration.
            let meta = entry.metadata().ok();
            let (kind, size, mtime, btime, permissions) = if let Some(m) = meta {
                let kind = if m.is_symlink() {
                    VfsKind::Symlink
                } else if m.is_dir() {
                    VfsKind::Directory
                } else if m.is_file() {
                    VfsKind::File
                } else {
                    VfsKind::Other
                };
                let size = if m.is_file() { Some(m.len()) } else { None };
                let mtime = m.modified().ok().and_then(format_mtime);
                let btime = m.created().ok().and_then(format_mtime);
                let permissions = format_permissions(&m);
                (kind, size, mtime, btime, permissions)
            } else {
                (VfsKind::Other, None, None, None, None)
            };

            let icon_name = icon_name_for_entry(&name, &kind);
            let cc = color_class_for_entry(&name, &kind);
            let (target_kind, path_hint) = if kind == VfsKind::Symlink {
                let link_path = entry.path();
                let target_kind = fs::metadata(&link_path).ok().map(|target| {
                    if target.is_dir() { VfsKind::Directory }
                    else if target.is_file() { VfsKind::File }
                    else { VfsKind::Other }
                });
                let path_hint = fs::canonicalize(&link_path)
                    .or_else(|_| fs::read_link(&link_path))
                    .ok()
                    .map(normalize_path);
                (target_kind, path_hint)
            } else {
                (None, None)
            };
            entries.push(VfsEntry {
                name,
                kind,
                target_kind,
                path_hint,
                size,
                mtime,
                btime,
                permissions,
                icon_name,
                cc,
                source_path: None,
            });
        }

        entries.sort_by(|a, b| compare_entries(a, b, sort));

        Ok(entries)
    }

    fn resolve_child(&self, base: &str, name: &str) -> String {
        normalize_path(Path::new(base).join(name))
    }

    fn parent_path(&self, path: &str) -> Option<String> {
        Path::new(path)
            .parent()
            .map(|p| normalize_path(p.to_path_buf()))
    }

    // ── File I/O ────────────────────────────────────────────────────────────

    fn open_read(&self, path: &str) -> Result<Box<dyn Read + Send>, VfsError> {
        let f = fs::File::open(path).map_err(|e| map_io_err(path, e))?;
        Ok(Box::new(f))
    }

    fn supports_read_at(&self) -> bool {
        true
    }

    fn open_read_at(&self, path: &str, offset: u64) -> Result<Box<dyn Read + Send>, VfsError> {
        let mut f = fs::File::open(path).map_err(|e| map_io_err(path, e))?;
        f.seek(SeekFrom::Start(offset))
            .map_err(|e| map_io_err(path, e))?;
        Ok(Box::new(f))
    }

    fn open_write(&self, path: &str) -> Result<Box<dyn Write + Send>, VfsError> {
        let f = fs::File::create(path).map_err(|e| map_io_err(path, e))?;
        Ok(Box::new(f))
    }

    fn open_write_new(&self, path: &str) -> Result<Box<dyn Write + Send>, VfsError> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| map_io_err(path, e))?;
        Ok(Box::new(file))
    }

    fn supports_write_at(&self) -> bool {
        true
    }

    fn open_write_at(&self, path: &str, offset: u64) -> Result<Box<dyn Write + Send>, VfsError> {
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .open(path)
            .map_err(|e| map_io_err(path, e))?;
        f.set_len(offset).map_err(|e| map_io_err(path, e))?;
        f.seek(SeekFrom::Start(offset))
            .map_err(|e| map_io_err(path, e))?;
        Ok(Box::new(f))
    }

    fn truncate_file(&self, path: &str, len: u64) -> Result<(), VfsError> {
        let f = OpenOptions::new()
            .write(true)
            .open(path)
            .map_err(|e| map_io_err(path, e))?;
        f.set_len(len).map_err(|e| map_io_err(path, e))
    }

    fn create_dir_all(&self, path: &str) -> Result<(), VfsError> {
        fs::create_dir_all(path).map_err(|e| map_io_err(path, e))
    }

    fn remove_file(&self, path: &str) -> Result<(), VfsError> {
        links::remove(Path::new(path)).map_err(|e| map_io_err(path, e))
    }

    fn remove_dir_all(&self, path: &str) -> Result<(), VfsError> {
        fs::remove_dir_all(path).map_err(|e| map_io_err(path, e))
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn exists_no_follow(&self, path: &str) -> bool {
        fs::symlink_metadata(path).is_ok()
    }

    fn read_link(&self, path: &str) -> Result<LinkInfo, VfsError> {
        let meta = fs::symlink_metadata(path).map_err(|e| map_io_err(path, e))?;
        if !meta.is_symlink() {
            return Err(VfsError::NotSupported(format!("Not a symbolic link: {path}")));
        }
        let target = fs::read_link(path).map_err(|e| map_io_err(path, e))?;
        Ok(LinkInfo { target, is_dir: links::is_dir_link(path, &meta) })
    }

    fn create_symlink(&self, target: &Path, link: &str, is_dir: bool) -> Result<(), VfsError> {
        links::create(target, Path::new(link), is_dir).map_err(|e| map_io_err(link, e))
    }

    fn file_size(&self, path: &str) -> Option<u64> {
        fs::metadata(path).ok().map(|m| m.len())
    }

    fn read_chunk(&self, path: &str, offset: u64, size: usize) -> Result<Vec<u8>, VfsError> {
        let mut file = fs::File::open(path).map_err(|e| map_io_err(path, e))?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| map_io_err(path, e))?;
        // Allocate for the bytes that exist, not the viewer's potentially huge cap.
        let remaining = file
            .metadata()
            .map_err(|e| map_io_err(path, e))?
            .len()
            .saturating_sub(offset);
        let limit = remaining.min(size as u64);
        let mut buf = Vec::with_capacity(limit as usize);
        file.take(limit)
            .read_to_end(&mut buf)
            .map_err(|e| map_io_err(path, e))?;
        Ok(buf)
    }

    fn read_dir_entries(&self, path: &str) -> Result<Vec<DirChild>, VfsError> {
        let dir = fs::read_dir(path).map_err(|e| map_io_err(path, e))?;
        let mut children = Vec::new();
        for entry_result in dir {
            let entry = match entry_result {
                Ok(e) => e,
                Err(_) => continue,
            };
            let name = entry.file_name().to_string_lossy().to_string();
            let meta = entry.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            let is_symlink = meta.as_ref().map(|m| m.is_symlink()).unwrap_or(false);
            let size = if is_symlink { 0 } else { meta.as_ref().map(|m| m.len()).unwrap_or(0) };
            let mtime = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs());
            let permissions = meta.as_ref().and_then(format_permissions);
            children.push(DirChild {
                name,
                is_dir,
                is_symlink,
                size,
                mtime,
                permissions,
            });
        }
        Ok(children)
    }

    // ── Same-driver fast path ───────────────────────────────────────────────

    fn try_rename(&self, src: &str, dst: &str) -> Result<bool, VfsError> {
        // std::fs::rename succeeds instantly on same filesystem,
        // returns EXDEV (CrossesDevices / not supported) across filesystems.
        match fs::rename(src, dst) {
            Ok(()) => Ok(true),
            Err(e) => {
                // Cross-device move — not an error, caller falls back to copy + delete
                let is_cross_device = {
                    #[cfg(windows)]
                    {
                        e.raw_os_error() == Some(17)
                    } // ERROR_NOT_SAME_DEVICE
                    #[cfg(not(windows))]
                    {
                        e.raw_os_error() == Some(18)
                    } // EXDEV
                };
                if is_cross_device {
                    Ok(false)
                } else {
                    Err(map_io_err(src, e))
                }
            }
        }
    }

    // ── Permissions ─────────────────────────────────────────────────────────

    fn set_permissions(&self, path: &str, mode: u32) -> Result<(), VfsError> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
                .map_err(|e| map_io_err(path, e))
        }
        #[cfg(not(unix))]
        {
            let _ = mode;
            Err(VfsError::NotSupported(
                "set_permissions is only supported on Unix".to_string(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn canonical_paths_match_normal_source_roots() {
        assert_eq!(normalize_path(std::path::PathBuf::from(r"\\?\C:\folder\note.txt")), "C:/folder/note.txt");
        assert_eq!(normalize_path(std::path::PathBuf::from(r"\\?\UNC\server\share\note.txt")), "//server/share/note.txt");
    }

    #[test]
    fn local_listing_describes_link_targets_without_losing_link_identity() {
        struct TempDir(std::path::PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }
        let root = TempDir(std::env::temp_dir().join(format!("fbro-local-links-{}", uuid::Uuid::new_v4())));
        fs::create_dir_all(root.0.join("folder")).unwrap();
        fs::write(root.0.join("note.txt"), "hello").unwrap();
        let sort = SortSpec { by: "name".into(), order: "asc".into() };
        let path = root.0.to_string_lossy();
        let listing = LocalFsDriver.list(&path, &sort, None, true).unwrap();
        let meta = fs::metadata(root.0.join("note.txt")).unwrap();
        assert_eq!(listing[0].kind, VfsKind::Directory);
        assert_eq!(listing[1].kind, VfsKind::File);
        assert_eq!(listing[1].size, Some(5));
        assert_eq!(listing[1].mtime, meta.modified().ok().and_then(format_mtime));
        assert_eq!(listing[1].btime, meta.created().ok().and_then(format_mtime));
        assert_eq!(listing[1].permissions, format_permissions(&meta));
        let children = LocalFsDriver.read_dir_entries(&path).unwrap();
        assert!(children.iter().any(|c| c.name == "folder" && c.is_dir));
        assert!(children.iter().any(|c| c.name == "note.txt" && !c.is_dir && c.size == 5));

        if let Err(err) = links::create(Path::new("folder"), &root.0.join("folder-link"), true) {
            if cfg!(windows) && err.raw_os_error() == Some(1314) {
                eprintln!("Skipping link assertions without Windows symlink privilege");
                return;
            }
            panic!("create folder link: {err}");
        }
        links::create(Path::new("note.txt"), &root.0.join("file-link"), false).unwrap();
        links::create(Path::new("missing"), &root.0.join("broken-link"), false).unwrap();
        let entries = LocalFsDriver.list(&root.0.to_string_lossy(), &sort, None, true).unwrap();
        let find = |name| entries.iter().find(|entry| entry.name == name).unwrap();
        assert_eq!(find("folder-link").kind, VfsKind::Symlink);
        assert_eq!(find("folder-link").target_kind, Some(VfsKind::Directory));
        assert_eq!(find("folder-link").path_hint.as_deref(), Some(normalize_path(fs::canonicalize(root.0.join("folder")).unwrap()).as_str()));
        assert_eq!(find("file-link").target_kind, Some(VfsKind::File));
        assert_eq!(find("broken-link").target_kind, None);
        assert_eq!(find("broken-link").path_hint.as_deref(), Some("missing"));
        assert!(!LocalFsDriver.exists(&root.0.join("broken-link").to_string_lossy()));
        assert!(LocalFsDriver.exists_no_follow(&root.0.join("broken-link").to_string_lossy()));
        let children = LocalFsDriver.read_dir_entries(&root.0.to_string_lossy()).unwrap();
        assert!(children.iter().find(|child| child.name == "folder-link").unwrap().is_symlink);
        assert!(!children.iter().find(|child| child.name == "folder-link").unwrap().is_dir);
    }

    fn dated_entry(name: &str) -> VfsEntry {
        VfsEntry {
            name: name.to_string(),
            kind: VfsKind::File,
            target_kind: None,
            path_hint: None,
            size: Some(0),
            mtime: Some("100".to_string()),
            btime: None,
            permissions: None,
            icon_name: None,
            cc: None,
            source_path: None,
        }
    }

    #[test]
    fn equal_dates_have_deterministic_name_order() {
        let sort = SortSpec {
            by: "date".to_string(),
            order: "desc".to_string(),
        };
        let mut first = vec![dated_entry("b"), dated_entry("a"), dated_entry("c")];
        let mut second = vec![dated_entry("c"), dated_entry("b"), dated_entry("a")];

        first.sort_by(|a, b| compare_entries(a, b, &sort));
        second.sort_by(|a, b| compare_entries(a, b, &sort));

        let first_names: Vec<_> = first.iter().map(|entry| entry.name.as_str()).collect();
        let second_names: Vec<_> = second.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(first_names, second_names);
    }
}
