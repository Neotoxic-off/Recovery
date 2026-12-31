//! Serves file contents to the interface: `/scan/<scan>/<file>` straight from the
//! disk being scanned, `/recovered/<file>` from the recovered copy.

use std::io;
use std::ops::RangeInclusive;
use std::sync::Arc;

use recovery_core::{ContentReader, FoundFile, ReadAt, Source};
use tauri::http::response::Builder;
use tauri::http::{Request, Response, StatusCode, header};
use tauri::{AppHandle, Manager, UriSchemeResponder};

use crate::session::Workspace;

const MAX_RANGE_LENGTH: u64 = 4 * 1024 * 1024;
const MAX_WHOLE_LENGTH: u64 = 128 * 1024 * 1024;

type Body = Vec<u8>;
type HttpResult = tauri::http::Result<Response<Body>>;

pub fn serve(app: AppHandle, request: Request<Body>, responder: UriSchemeResponder) {
    tauri::async_runtime::spawn_blocking(move || {
        let range = request.headers().get(header::RANGE).and_then(|value| value.to_str().ok());
        let response = route(&app.state::<Workspace>(), request.uri().path(), range)
            .unwrap_or_else(|| empty(StatusCode::NOT_FOUND));
        responder.respond(response.unwrap_or_else(|_| Response::new(Vec::new())));
    });
}

fn route(workspace: &Workspace, path: &str, range: Option<&str>) -> Option<HttpResult> {
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    match parts[..] {
        ["scan", scan, file] => {
            let (source, file) = found(workspace, scan.parse().ok()?, file.parse().ok()?)?;
            let reader = ContentReader::new(&*source, &file.content, file.size);
            Some(respond(&reader, file.mime, range))
        }
        ["recovered", file] => {
            let recovered =
                workspace.recovered.lock().ok()?.get(file.parse::<usize>().ok()?)?.clone();
            let copy = Source::open_image(&recovered.path).ok()?;
            Some(respond(&copy, recovered.file.mime, range))
        }
        _ => None,
    }
}

fn found(workspace: &Workspace, scan: u32, file: usize) -> Option<(Arc<Source>, FoundFile)> {
    let session = workspace.session.read().ok()?;
    let session = session.as_ref().filter(|session| session.id == scan)?;
    Some((Arc::clone(&session.source), session.case.files.get(file)?.clone()))
}

/// The web view must not keep recovered pictures in its cache, on another disk.
fn uncached() -> Builder {
    Response::builder().header(header::CACHE_CONTROL, "no-store")
}

fn empty(status: StatusCode) -> HttpResult {
    uncached().status(status).body(Vec::new())
}

fn respond(reader: &dyn ReadAt, mime: &str, range: Option<&str>) -> HttpResult {
    let size = reader.size();
    let builder = uncached()
        .header(header::CONTENT_TYPE, mime)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::ACCEPT_RANGES, "bytes");
    let (builder, bytes) = match range {
        Some(range) => {
            let Some(range) = parse_range(range, size) else {
                return empty(StatusCode::RANGE_NOT_SATISFIABLE);
            };
            let content_range = format!("bytes {}-{}/{size}", range.start(), range.end());
            let builder = builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, content_range);
            (builder, read(reader, *range.start(), range.end() - range.start() + 1))
        }
        None if size > MAX_WHOLE_LENGTH => return empty(StatusCode::PAYLOAD_TOO_LARGE),
        None => (builder, read(reader, 0, size)),
    };
    match bytes {
        Ok(bytes) => builder.body(bytes),
        Err(_) => empty(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

fn read(reader: &dyn ReadAt, offset: u64, length: u64) -> io::Result<Body> {
    let mut bytes = vec![0; usize::try_from(length).map_err(io::Error::other)?];
    reader.read_at(offset, &mut bytes)?;
    Ok(bytes)
}

/// Accepts `bytes=start-` and `bytes=start-end`, the forms media players send.
/// The answer may be shorter than asked; players then request the rest.
fn parse_range(header: &str, size: u64) -> Option<RangeInclusive<u64>> {
    let (start, end) = header.strip_prefix("bytes=")?.split_once('-')?;
    let start: u64 = start.parse().ok()?;
    let end = if end.is_empty() { u64::MAX } else { end.parse().ok()? };
    let last = end.min(size.checked_sub(1)?).min(start.saturating_add(MAX_RANGE_LENGTH - 1));
    (start <= last).then_some(start..=last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_response_is_kept_in_the_cache() -> Result<(), Box<dyn std::error::Error>> {
        let file = tempfile::NamedTempFile::new()?;
        std::fs::write(file.path(), "photo")?;
        let source = Source::open_image(file.path())?;
        for range in [None, Some("bytes=1-2"), Some("bytes=9-")] {
            let response = respond(&source, "image/jpeg", range)?;
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store", "{range:?}");
        }
        Ok(())
    }

    #[test]
    fn parse_range_clamps_to_the_file_and_the_limit() {
        let huge = 10 * MAX_RANGE_LENGTH;
        let cases = [
            ("bytes=0-", 100, Some(0..=99)),
            ("bytes=10-19", 100, Some(10..=19)),
            ("bytes=10-500", 100, Some(10..=99)),
            ("bytes=5-", huge, Some(5..=MAX_RANGE_LENGTH + 4)),
            ("bytes=100-", 100, None),
            ("bytes=0-", 0, None),
            ("bytes=9-3", 100, None),
            ("bytes=-5", 100, None),
            ("items=0-1", 100, None),
        ];
        for (header, size, expected) in cases {
            assert_eq!(parse_range(header, size), expected, "{header} of {size}");
        }
    }
}
