use super::{arg_str, now, viewer_reader, IntentContext, ServerMessage, Value, VfsDriver};
use crate::ws::protocol::MediaTag;
use nom_exif::{MediaKind, MediaParser, MediaSource};
use std::io::{self, Seek, SeekFrom};
use std::{io::Read, sync::Arc};

// Let the parser skip video payloads, including on remote sources.
struct MediaReader {
    driver: Arc<dyn VfsDriver>,
    path: String,
    offset: u64,
    remaining: usize,
}

impl Read for MediaReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            return Err(io::Error::other("Metadata read limit exceeded"));
        }
        let size = buf.len().min(self.remaining).min(256 * 1024);
        let bytes = self
            .driver
            .read_chunk(&self.path, self.offset, size)
            .map_err(|e| io::Error::other(e.to_string()))?;
        let n = bytes.len();
        if n > size {
            return Err(io::Error::other("Driver returned oversized metadata range"));
        }
        buf[..n].copy_from_slice(&bytes);
        self.remaining -= n;
        self.offset += n as u64;
        Ok(n)
    }
}

impl Seek for MediaReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.offset = match pos {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.offset.checked_add_signed(n),
            SeekFrom::End(n) => self
                .driver
                .file_size(&self.path)
                .and_then(|s| s.checked_add_signed(n)),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.offset)
    }
}

type Metadata = (Vec<MediaTag>, Option<[f64; 2]>);

fn parse(reader: impl Read + Seek) -> Result<Metadata, nom_exif::Error> {
    let source = MediaSource::seekable(reader)?;
    let mut parser = MediaParser::new();
    let (mut entries, gps): (Vec<_>, _) = match source.kind() {
        MediaKind::Image => {
            let exif = match parser.parse_exif(source) {
                Ok(exif) => nom_exif::Exif::from(exif),
                Err(nom_exif::Error::ExifNotFound) => return Ok(Default::default()),
                Err(e) => return Err(e),
            };
            (
                exif.entries()
                    .map(|e| MediaTag {
                        directory: format!("{}.{}", e.ifd(), e.ifd_kind()),
                        name: e.tag().to_string(),
                        value: e.value().to_string(),
                    })
                    .collect(),
                exif.gps_info().cloned(),
            )
        }
        MediaKind::Track => {
            let track = match parser.parse_track(source) {
                Ok(track) => track,
                Err(nom_exif::Error::TrackNotFound) => return Ok(Default::default()),
                Err(e) => return Err(e),
            };
            (
                track
                    .iter()
                    .map(|(tag, value)| MediaTag {
                        directory: "track".into(),
                        name: format!("{tag:?}"),
                        value: value.to_string(),
                    })
                    .collect(),
                track.gps_info().cloned(),
            )
        }
    };
    entries.sort_by(|a, b| (&a.directory, &a.name).cmp(&(&b.directory, &b.name)));
    Ok((
        entries,
        gps.and_then(|g| Some([g.latitude_decimal()?, g.longitude_decimal()?])),
    ))
}

pub(super) async fn handle(args: &Value, ctx: &mut IntentContext<'_>) {
    let (Some(id), Some(source), Some(path)) = (
        arg_str(args, "requestId"),
        arg_str(args, "sourceId"),
        arg_str(args, "path"),
    ) else {
        return;
    };
    let request_id = id.to_owned();
    let (driver, path) = viewer_reader(source.into(), path.into(), ctx).await;
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        let result = tokio::task::spawn_blocking(move || {
            parse(MediaReader {
                driver: driver?,
                path,
                offset: 0,
                remaining: 16 * 1024 * 1024,
            })
            .ok()
        })
        .await
        .ok()
        .flatten();
        let error = result
            .is_none()
            .then(|| "Could not read metadata".to_string());
        let (entries, gps) = result.unwrap_or_default();
        let _ = tx
            .send(ServerMessage::ViewerMetadataResult {
                timestamp: now(),
                request_id,
                entries,
                gps,
                error,
            })
            .await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn viewer_metadata_seek_and_budget() {
        let mut reader = MediaReader {
            driver: Arc::new(crate::vfs::local::LocalFsDriver),
            path: concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../tests/e2e/smoke/fixtures/geo.mov"
            )
            .into(),
            offset: 0,
            remaining: 4,
        };
        reader.seek(SeekFrom::Current(4)).unwrap();
        let mut buf = [0; 8];
        assert_eq!(reader.read(&mut buf).unwrap(), 4);
        assert_eq!(&buf[..4], b"ftyp");
        assert!(reader.read(&mut buf).is_err());
        reader.rewind().unwrap();
        reader.remaining = 16 * 1024 * 1024;
        let (_, gps) = parse(reader).unwrap();
        let [latitude, longitude] = gps.unwrap();
        assert!((latitude - 45.9833).abs() < 0.001);
        assert!((longitude - 9.25).abs() < 0.001);
    }

    #[test]
    fn viewer_metadata_fixtures() {
        let (photo, gps) = parse(Cursor::new(include_bytes!(
            "../../../../../tests/e2e/smoke/fixtures/geo.jpg"
        )))
        .unwrap();
        assert!(gps.is_some());
        assert!(photo.iter().any(|e| e.directory.ends_with(".gps")));
        let (video, _) = parse(Cursor::new(include_bytes!(
            "../../../../../tests/e2e/smoke/fixtures/viewer.mp4"
        )))
        .unwrap();
        assert!(video.iter().any(|e| e.name == "DurationMs"));
        assert!(parse(Cursor::new(b"broken")).is_err());
    }
}
