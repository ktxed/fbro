use crate::jobs::viewer_prefetch::ViewerPrefetchQueue;
use crate::platform::{self, Platform};
use crate::state::SharedState;
use crate::thumb_pool::{ThumbJobKey, ThumbPool};
/// Minimal HTTP file server for the viewer and icon serving.
///
/// On Linux, WebKitGTK hands <video> URLs to GStreamer for playback.
/// GStreamer does not know about custom URI scheme handlers registered via
/// Tauri's register_uri_scheme_protocol.  It only handles well-known schemes
/// like http://.  This server runs on localhost and serves files with proper
/// HTTP range-request support so that GStreamer can buffer and seek in media
/// files.
///
/// Also serves panel icons at /__icon__/{name} so that custom URI schemes
/// (which are unreliable on WebView2/Windows) are not needed for icons.
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type SharedStateSlot = Arc<Mutex<Option<SharedState>>>;
const REMOTE_THUMB_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const REMOTE_MEDIA_COPY_CHUNK: usize = 256 * 1024;

/// Per-process secret required by `/__remote_media__/`. The loopback server is
/// otherwise unauthenticated; this stops other local processes from reading
/// remote files through an open viewer session.
pub fn media_token() -> &'static str {
    static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TOKEN.get_or_init(|| uuid::Uuid::new_v4().simple().to_string())
}

/// Loopback URL that streams `path` from the remote source `source_id`.
/// External players read it with Range requests, like the embedded viewer.
pub fn remote_media_url(port: u16, source_id: &str, path: &str) -> String {
    fn enc(part: &str) -> String {
        part.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    }
    let path = path
        .trim_start_matches('/')
        .split('/')
        .map(enc)
        .collect::<Vec<_>>()
        .join("/");
    format!(
        "http://127.0.0.1:{port}/__remote_media__/{}/{}/{path}",
        media_token(),
        enc(source_id)
    )
}

/// In-memory thumbnail LRU cache, keyed by (path, size, mtime_secs).
/// Capped by entry count; thumbnails are tens of KB each.
pub struct ThumbCache {
    inner: Mutex<ThumbCacheInner>,
    capacity: usize,
}

struct ThumbCacheInner {
    map: HashMap<ThumbKey, (Vec<u8>, u64)>, // value: (bytes, last_used_seq)
    seq: u64,
}

#[derive(Clone, Eq, PartialEq, Hash)]
struct ThumbKey {
    path: String,
    size: u32,
    mtime: u64,
}

impl ThumbCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(ThumbCacheInner {
                map: HashMap::new(),
                seq: 0,
            }),
            capacity,
        }
    }

    fn get(&self, key: &ThumbKey) -> Option<Vec<u8>> {
        let mut inner = self.inner.lock().ok()?;
        inner.seq += 1;
        let seq = inner.seq;
        let entry = inner.map.get_mut(key)?;
        entry.1 = seq;
        Some(entry.0.clone())
    }

    pub fn clear(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.map.clear();
        }
    }

    fn put(&self, key: ThumbKey, bytes: Vec<u8>) {
        let Ok(mut inner) = self.inner.lock() else {
            return;
        };
        inner.seq += 1;
        let seq = inner.seq;
        inner.map.insert(key, (bytes, seq));
        if inner.map.len() > self.capacity {
            // Evict the least-recently-used entry.
            if let Some((evict_key, _)) = inner
                .map
                .iter()
                .min_by_key(|(_, v)| v.1)
                .map(|(k, v)| (k.clone(), v.1))
            {
                inner.map.remove(&evict_key);
            }
        }
    }
}

pub fn start(
    plat: Arc<dyn Platform>,
    prefetch: Arc<ViewerPrefetchQueue>,
    thumb_cache: Arc<ThumbCache>,
    thumb_pool: Arc<ThumbPool>,
    state_slot: SharedStateSlot,
) -> u16 {
    let bind = std::env::var("FBRO_FILESERVER_BIND").unwrap_or_else(|_| "127.0.0.1:0".to_string());
    let listener = TcpListener::bind(&bind).expect("file server bind");
    let port = listener.local_addr().expect("file server addr").port();
    eprintln!("[fbro fs] listening on http://{bind} (advertising port {port})");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let plat = plat.clone();
            let prefetch = Arc::clone(&prefetch);
            let thumb_cache = Arc::clone(&thumb_cache);
            let thumb_pool = Arc::clone(&thumb_pool);
            let state_slot = Arc::clone(&state_slot);
            std::thread::spawn(move || {
                let _ = handle(
                    stream,
                    &*plat,
                    &prefetch,
                    &thumb_cache,
                    &thumb_pool,
                    &state_slot,
                );
            });
        }
    });
    port
}

fn handle(
    mut stream: TcpStream,
    plat: &dyn Platform,
    prefetch: &ViewerPrefetchQueue,
    thumb_cache: &ThumbCache,
    thumb_pool: &ThumbPool,
    state_slot: &SharedStateSlot,
) -> std::io::Result<()> {
    // Read until end-of-headers (\r\n\r\n). A single read() may return only
    // part of the request — TCP can split it arbitrarily — and parsing a
    // truncated request silently drops headers like Range:, which breaks
    // <video> seeking and produces a broken-icon error in WebKitGTK.
    let mut buf = Vec::with_capacity(8192);
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 64 * 1024 {
            break;
        }
    }
    let req = std::str::from_utf8(&buf).unwrap_or("");
    let query = req
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|target| target.split_once('?'))
        .map_or("", |(_, query)| query);
    let panel_id = query
        .split('&')
        .find_map(|part| part.strip_prefix("panelId="))
        .map(percent_decode);
    let panel_epoch = query
        .split('&')
        .find_map(|part| part.strip_prefix("panelEpoch="))
        .and_then(|value| value.parse::<u64>().ok());
    let speculative = req
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|target| target.split_once('?'))
        .is_some_and(|(_, query)| query.split('&').any(|part| part == "prefetch=1"));
    let foreground = !speculative
        && req
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|target| target.split_once('?'))
            .is_some_and(|(_, query)| query.split('&').any(|part| part == "foreground=1"));

    // Parse path from request line: "GET /url-encoded-path HTTP/1.1"
    let url_path = match req.lines().next().and_then(|l| l.split_whitespace().nth(1)) {
        Some(p) => p.split('?').next().unwrap_or(p).to_string(),
        None => {
            stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")?;
            return Ok(());
        }
    };
    let range_dbg = req
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
        .unwrap_or("(no range)");
    eprintln!("[fbro fs] {} | {}", url_path, range_dbg);

    // Icon requests: /__icon__/{name}
    if let Some(icon_name) = url_path.strip_prefix("/__icon__/") {
        let icon_name = percent_decode(icon_name);
        let (data, ct) = platform::resolve_icon(plat, &icon_name);
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nCache-Control: public, max-age=31536000, immutable\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
            data.len()
        )?;
        stream.write_all(&data)?;
        return Ok(());
    }

    // Thumbnail requests: /__thumb__/{size}/{percent-encoded-host-path}
    if let Some(rest) = url_path.strip_prefix("/__thumb__/") {
        return handle_thumb(
            stream,
            thumb_cache,
            thumb_pool,
            rest,
            speculative,
            foreground,
            panel_id.zip(panel_epoch),
        );
    }

    // Remote thumbnail requests:
    // /__remote_thumb__/{sourceId}/{size}/{mtime}/{fileSize}/{remote-path}
    if let Some(rest) = url_path.strip_prefix("/__remote_thumb__/") {
        if speculative {
            eprintln!("[thumbnail prefetch] skip remote request path={url_path:?}");
            return skip_prefetch(&mut stream);
        }
        return handle_remote_thumb(stream, state_slot, rest);
    }

    // Remote media streaming: /__remote_media__/{token}/{sourceId}/{remote-path}
    if let Some(rest) = url_path.strip_prefix("/__remote_media__/") {
        let range = req
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("range:"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_string());
        return handle_remote_media(stream, state_slot, rest, range.as_deref());
    }

    let decoded = percent_decode(&url_path);
    // On Windows the URL path has a leading / before the drive letter: /C:/... → C:/...
    #[cfg(windows)]
    let path = decoded.trim_start_matches('/').to_string();
    #[cfg(not(windows))]
    let path = decoded;

    // Parse optional Range header (case-insensitive)
    let range_str = req
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
        .and_then(|l| l.splitn(2, ':').nth(1))
        .map(|v| v.trim().to_string());

    let started = Instant::now();
    let total = match std::fs::metadata(&path).map(|m| m.len()) {
        Ok(n) => n,
        Err(error) => {
            eprintln!("[viewer http] failed path={path:?} error={error}");
            stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
            return Ok(());
        }
    };
    let mime = mime_for_path(&path);

    if let Some(ref rstr) = range_str {
        if let Some((start, end)) = parse_range(rstr, total) {
            let want = (end - start + 1) as usize;
            let mut file = std::fs::File::open(&path)?;
            file.seek(SeekFrom::Start(start))?;
            let mut data = vec![0u8; want];
            let n = file.read(&mut data)?;
            data.truncate(n);
            let actual_end = start + n as u64 - 1;
            write!(
                stream,
                "HTTP/1.1 206 Partial Content\r\n\
                 Content-Type: {mime}\r\n\
                 Content-Range: bytes {start}-{actual_end}/{total}\r\n\
                 Content-Length: {n}\r\n\
                 Accept-Ranges: bytes\r\n\
                 Access-Control-Allow-Origin: *\r\n\
                 Cache-Control: no-store\r\n\
                 Connection: close\r\n\r\n"
            )?;
            stream.write_all(&data)?;
            return Ok(());
        }
    }

    // Full file (for images or non-range requests).
    // Check the BE prefetch cache first; fall back to disk on miss.
    // The prefetch only caches a prefix of large files (e.g. videos), so we
    // must verify the cached content is the complete file before using it —
    // otherwise we'd serve a truncated MP4 and qtdemux would reject it.
    let cached = prefetch
        .get_cached_by_path(&path)
        .filter(|entry| entry.file_size == Some(total) && entry.content.len() as u64 == total);
    let disk_data;
    let data = if let Some(ref entry) = cached {
        entry.content.as_slice()
    } else {
        disk_data = std::fs::read(&path)?;
        disk_data.as_slice()
    };
    let read_ms = started.elapsed().as_millis();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\n\
         Content-Type: {mime}\r\n\
         Content-Length: {}\r\n\
         Accept-Ranges: bytes\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        data.len()
    )?;
    let result = stream.write_all(data);
    eprintln!(
        "[viewer http] path={path:?} source={} bytes={} read_ms={read_ms} total_ms={} result={:?}",
        if cached.is_some() { "cache" } else { "disk" },
        data.len(),
        started.elapsed().as_millis(),
        result.as_ref().err()
    );
    result?;
    Ok(())
}

/// Streams a (possibly ranged) remote file to a media element without
/// buffering the range in memory.
fn handle_remote_media(
    mut stream: TcpStream,
    state_slot: &SharedStateSlot,
    rest: &str,
    range: Option<&str>,
) -> std::io::Result<()> {
    let mut parts = rest.splitn(3, '/');
    let (Some(token), Some(source_part), Some(path_part)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return write_status(&mut stream, "400 Bad Request");
    };
    if token != media_token() {
        return write_status(&mut stream, "403 Forbidden");
    }
    let source_id = percent_decode(source_part);
    let path = format!("/{}", percent_decode(path_part).trim_start_matches('/'));
    if source_id.is_empty() || path.split('/').any(|part| part == "..") {
        return write_status(&mut stream, "400 Bad Request");
    }
    let Some(state) = state_slot.lock().ok().and_then(|slot| slot.clone()) else {
        return write_status(&mut stream, "503 Service Unavailable");
    };
    let driver = futures::executor::block_on(async {
        let guard = state.lock().await;
        guard.drivers.get(&source_id).cloned()
    });
    let Some(driver) = driver else {
        return write_status(&mut stream, "404 Not Found");
    };
    let Some(total) = driver.file_size(&path) else {
        return write_status(&mut stream, "404 Not Found");
    };
    let mime = mime_for_path(&path);
    let (status, start, end) = match range {
        Some(r) => match parse_range(r, total) {
            Some((s, e)) if total > 0 => ("206 Partial Content", s, e),
            _ => {
                write!(
                    stream,
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )?;
                return Ok(());
            }
        },
        None => ("200 OK", 0, total.saturating_sub(1)),
    };
    let len = if total == 0 { 0 } else { end - start + 1 };
    let content_range = if status.starts_with("206") {
        format!("Content-Range: bytes {start}-{end}/{total}\r\n")
    } else {
        String::new()
    };
    let mut reader: Box<dyn Read + Send> = if len == 0 {
        Box::new(std::io::empty())
    } else {
        match driver.open_read_at(&path, start) {
            Ok(r) => r,
            Err(error) => {
                eprintln!("[viewer http] remote media open failed path={path:?} error={error}");
                return write_status(&mut stream, "502 Bad Gateway");
            }
        }
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\n{content_range}Content-Length: {len}\r\nAccept-Ranges: bytes\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
    )?;
    copy_exact(&mut reader, &mut stream, len)
    // Returning drops `reader`, which stops the SFTP read-ahead on a
    // client disconnect or seek (write error above).
}

fn write_status(stream: &mut TcpStream, status: &str) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

/// Copies at most `len` bytes from `reader` in bounded chunks.
fn copy_exact<R: Read + ?Sized, W: Write>(
    reader: &mut R,
    writer: &mut W,
    mut len: u64,
) -> std::io::Result<()> {
    let mut buf = vec![0u8; REMOTE_MEDIA_COPY_CHUNK];
    while len > 0 {
        let want = (len as usize).min(buf.len());
        let n = reader.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        len -= n as u64;
    }
    Ok(())
}

fn handle_remote_thumb(
    mut stream: TcpStream,
    state_slot: &SharedStateSlot,
    rest: &str,
) -> std::io::Result<()> {
    let mut parts = rest.splitn(5, '/');
    let Some(source_part) = parts.next() else {
        stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    let Some(size_part) = parts.next() else {
        stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    let Some(mtime_part) = parts.next() else {
        stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    let Some(file_size_part) = parts.next() else {
        stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    let Some(path_part) = parts.next() else {
        stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    let source_id = percent_decode(source_part);
    let size = size_part.parse::<u32>().unwrap_or(128).clamp(32, 512);
    let mtime = percent_decode(mtime_part);
    let file_size = percent_decode(file_size_part);
    let path = percent_decode(path_part);
    if source_id.is_empty() || path.is_empty() || path.split('/').any(|part| part == "..") {
        stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    }

    if let Some(cached) = read_remote_thumb_cache(&source_id, &path, &mtime, &file_size, size) {
        return write_remote_thumb_response(&mut stream, &cached);
    }

    let state = match state_slot.lock().ok().and_then(|slot| slot.clone()) {
        Some(state) => state,
        None => {
            stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n")?;
            return Ok(());
        }
    };
    let driver = futures::executor::block_on(async {
        let guard = state.lock().await;
        guard.drivers.get(&source_id).cloned()
    });
    let Some(driver) = driver else {
        stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    };
    let bytes = match driver
        .as_any()
        .downcast_ref::<crate::vfs::sftp::SftpFsDriver>()
        .and_then(|sftp| sftp.remote_thumbnail(&path, size).ok())
    {
        Some(bytes) => bytes,
        None => {
            stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )?;
            return Ok(());
        }
    };
    write_remote_thumb_cache(&source_id, &path, &mtime, &file_size, size, &bytes);
    write_remote_thumb_response(&mut stream, &bytes)
}

fn remote_thumb_cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .or_else(|| Some(std::env::temp_dir()))?;
    Some(base.join("fbro").join("remote-thumbnails"))
}

fn remote_thumb_cache_path(
    source_id: &str,
    path: &str,
    mtime: &str,
    file_size: &str,
    thumb_size: u32,
) -> Option<PathBuf> {
    let mut h = blake3::Hasher::new();
    h.update(source_id.as_bytes());
    h.update(b"\0");
    h.update(path.as_bytes());
    h.update(b"\0");
    h.update(mtime.as_bytes());
    h.update(b"\0");
    h.update(file_size.as_bytes());
    h.update(b"\0");
    h.update(&thumb_size.to_le_bytes());
    Some(remote_thumb_cache_dir()?.join(format!("{}.png", h.finalize().to_hex())))
}

fn read_remote_thumb_cache(
    source_id: &str,
    path: &str,
    mtime: &str,
    file_size: &str,
    thumb_size: u32,
) -> Option<Vec<u8>> {
    let cache_path = remote_thumb_cache_path(source_id, path, mtime, file_size, thumb_size)?;
    let meta = std::fs::metadata(&cache_path).ok()?;
    let fresh = meta
        .modified()
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .map(|age| age <= REMOTE_THUMB_TTL)
        .unwrap_or(false);
    if !fresh {
        let _ = std::fs::remove_file(&cache_path);
        return None;
    }
    std::fs::read(cache_path).ok()
}

fn write_remote_thumb_cache(
    source_id: &str,
    path: &str,
    mtime: &str,
    file_size: &str,
    thumb_size: u32,
    bytes: &[u8],
) {
    let Some(cache_path) = remote_thumb_cache_path(source_id, path, mtime, file_size, thumb_size)
    else {
        return;
    };
    if let Some(parent) = cache_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = cache_path.with_extension("png.tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(tmp, cache_path);
    }
}

fn handle_thumb(
    mut stream: TcpStream,
    cache: &ThumbCache,
    pool: &ThumbPool,
    rest: &str,
    speculative: bool,
    foreground: bool,
    scope: Option<(String, u64)>,
) -> std::io::Result<()> {
    let Some((panel_id, epoch)) = scope else {
        return skip_prefetch(&mut stream);
    };
    if !pool.accepts_request(&panel_id, epoch) {
        return skip_prefetch(&mut stream);
    }
    // Parse {size}/{rest-as-path}
    let (size_str, path_part) = match rest.split_once('/') {
        Some((a, b)) => (a, b),
        None => {
            stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")?;
            return Ok(());
        }
    };
    let size: u32 = size_str.parse().unwrap_or(128).clamp(32, 512);

    let decoded = percent_decode(path_part);
    #[cfg(windows)]
    let path = {
        // On Windows the path includes a leading drive letter; URL might not have leading slash.
        decoded.trim_start_matches('/').to_string()
    };
    #[cfg(not(windows))]
    let path = if decoded.starts_with('/') {
        decoded
    } else {
        format!("/{decoded}")
    };

    let policy = crate::storage::registry();
    let permit = if speculative {
        match policy.authorize(&path) {
            Some(permit) => Some(permit),
            None => return skip_prefetch(&mut stream),
        }
    } else {
        None
    };
    let path = permit
        .as_ref()
        .map_or(path, |permit| permit.path.to_string_lossy().into_owned());
    let mtime = std::fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let key = ThumbKey {
        path: path.clone(),
        size,
        mtime,
    };

    if let Some(cached) = cache.get(&key) {
        if permit.as_ref().is_some_and(|p| !policy.valid(p)) {
            return skip_prefetch(&mut stream);
        }
        return write_thumb_response(&mut stream, &cached);
    }

    // Submit to the worker pool. Multiple concurrent requests for the same
    // (path, size, mtime) dedupe onto a single generation, so refreshing the
    // panel doesn't multiply work.
    let rx = pool.request_scoped(
        ThumbJobKey {
            path: path.clone(),
            size,
            mtime,
            speculative_generation: permit.as_ref().map(|permit| permit.generation()),
            foreground,
            owner: None,
        },
        &panel_id,
        epoch,
    );
    let bytes_opt = rx.recv().unwrap_or(None);
    if !pool.accepts_request(&panel_id, epoch) {
        return skip_prefetch(&mut stream);
    }
    if permit.as_ref().is_some_and(|p| !policy.valid(p)) {
        return skip_prefetch(&mut stream);
    }

    match bytes_opt {
        Some(bytes) => {
            cache.put(key, bytes.clone());
            write_thumb_response(&mut stream, &bytes)
        }
        None => {
            stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )?;
            Ok(())
        }
    }
}

fn skip_prefetch(stream: &mut TcpStream) -> std::io::Result<()> {
    stream.write_all(b"HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n")
}

fn write_thumb_response(stream: &mut TcpStream, bytes: &[u8]) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nCache-Control: public, max-age=3600\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        bytes.len()
    )?;
    stream.write_all(bytes)?;
    Ok(())
}

fn write_remote_thumb_response(stream: &mut TcpStream, bytes: &[u8]) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nCache-Control: public, max-age=86400\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        bytes.len()
    )?;
    stream.write_all(bytes)?;
    Ok(())
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) =
                u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
            {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_range(header: &str, total: u64) -> Option<(u64, u64)> {
    let s = header.strip_prefix("bytes=")?;
    let (start_str, end_str) = s.split_once('-')?;
    let start: u64 = start_str.parse().ok()?;
    let end: u64 = if end_str.is_empty() {
        total.saturating_sub(1)
    } else {
        end_str.parse::<u64>().ok()?.min(total.saturating_sub(1))
    };
    if start > end {
        return None;
    }
    Some((start, end))
}

fn mime_for_path(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "heif" => "image/heif",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::{copy_exact, media_token, mime_for_path, parse_range, remote_media_url};

    #[test]
    fn parse_range_clamps_open_ended_and_rejects_inverted() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=50-40", 100), None);
    }

    #[test]
    fn copy_exact_stops_at_len_and_at_eof() {
        let data: Vec<u8> = (0..=255u8).cycle().take(600_000).collect();
        let mut out = Vec::new();
        copy_exact(&mut &data[..], &mut out, 400_000).unwrap();
        assert_eq!(out, data[..400_000]);
        let mut out = Vec::new();
        copy_exact(&mut &data[..10], &mut out, 400_000).unwrap();
        assert_eq!(out.len(), 10);
    }

    #[test]
    fn remote_media_url_encodes_source_and_path_segments() {
        let url = remote_media_url(4000, "remote:a b", "/Movies/Café #1.mkv");
        assert!(url.starts_with("http://127.0.0.1:4000/__remote_media__/"));
        assert!(url.ends_with("/remote%3Aa%20b/Movies/Caf%C3%A9%20%231.mkv"));
    }

    #[test]
    fn media_token_is_stable_and_nonempty() {
        assert!(!media_token().is_empty());
        assert_eq!(media_token(), media_token());
    }

    #[test]
    fn mp3_has_audio_content_type() {
        assert_eq!(mime_for_path("C:/Music/song.mp3"), "audio/mpeg");
        assert_eq!(mime_for_path("/music/song.MP3"), "audio/mpeg");
    }

    #[test]
    fn heic_and_heif_have_image_content_types() {
        assert_eq!(mime_for_path("/photos/camera.heic"), "image/heic");
        assert_eq!(mime_for_path("/photos/camera.HEIC"), "image/heic");
        assert_eq!(mime_for_path("/photos/camera.heif"), "image/heif");
        assert_eq!(mime_for_path("/photos/camera.HEIF"), "image/heif");
    }
}
