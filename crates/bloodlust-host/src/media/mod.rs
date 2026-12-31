//! Web video and audio extraction via `yt-dlp` with bundled `ffmpeg` merging.

mod formats;
mod proxy;
mod session;

use std::collections::VecDeque;
use std::env;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use bloodlust_link::protocol::{MediaInfo, Request, TroubleKind};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

use self::proxy::MediaProxy;
use self::session::{ProcessKiller, SessionFiles, configure_child};
use crate::http::Http;
use crate::lock;
use crate::trouble::{Result, trouble};
use crate::veins::Share;

/// Prefix emitted by `--progress-template` so progress lines are distinguished cleanly.
const PROGRESS_PREFIX: &str = "BLOODLUST_PROG|";
/// Maximum stderr lines retained for diagnostics.
const MAX_ERR_LINES: usize = 20;
/// Maximum bytes accepted from `yt-dlp --dump-single-json`.
const MAX_PROBE_BYTES: usize = 32 * 1024 * 1024;
/// Minimum overall deadline for a single `yt-dlp --dump-single-json` probe.
const MIN_PROBE_DEADLINE: Duration = Duration::from_secs(45);
/// Maximum overall deadline for a single `yt-dlp --dump-single-json` probe.
const MAX_PROBE_DEADLINE: Duration = Duration::from_secs(120);

/// Located external helper binaries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tools {
    pub(crate) yt_dlp: Option<PathBuf>,
    pub(crate) ffmpeg: Option<PathBuf>,
    pub(crate) ffprobe: Option<PathBuf>,
}

/// Specification for running a `yt-dlp` + `ffmpeg` download into a claimed `.part` path.
#[derive(Clone, Debug)]
pub(crate) struct MediaJob {
    pub(crate) request: Request,
    pub(crate) part_path: PathBuf,
    pub(crate) selector: String,
    pub(crate) ext: String,
    pub(crate) audio_only: bool,
}

/// Live progress reported while `yt-dlp` downloads and `ffmpeg` merges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MediaProgress {
    pub(crate) done: u64,
    pub(crate) total: Option<u64>,
}

/// Handle used by `veins` to cancel an active `yt-dlp` process tree immediately.
#[derive(Clone, Default)]
pub(crate) struct MediaStop {
    halted: Arc<AtomicBool>,
    killer: Arc<Mutex<Option<ProcessKiller>>>,
}

impl MediaStop {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn halt(&self) {
        self.halted.store(true, Ordering::SeqCst);
        if let Some(killer) = lock(&self.killer).as_ref() {
            killer.kill_tree();
        }
    }

    pub(crate) fn is_halted(&self) -> bool {
        self.halted.load(Ordering::SeqCst)
    }

    fn attach(&self, killer: ProcessKiller) -> bool {
        let mut slot = lock(&self.killer);
        if self.is_halted() {
            killer.kill_tree();
            return false;
        }
        *slot = Some(killer);
        true
    }

    fn detach(&self) {
        let _ = lock(&self.killer).take();
    }
}

impl Tools {
    /// Finds `yt-dlp`, `ffmpeg`, and `ffprobe`, preferring bundled binaries beside the executable.
    pub(crate) fn locate(data_dir: Option<&Path>) -> Self {
        let roots = search_roots(data_dir);
        Self {
            yt_dlp: find_binary("yt-dlp", &roots),
            ffmpeg: find_binary("ffmpeg", &roots),
            ffprobe: find_binary("ffprobe", &roots),
        }
    }

    fn ffmpeg_dir(&self) -> Option<&Path> {
        self.ffmpeg.as_deref().and_then(Path::parent)
    }
}

/// Probes a web page URL with `yt-dlp --dump-single-json`.
///
/// Returns `Ok(None)` when `yt-dlp` is missing or reports that the URL is unsupported,
/// allowing BloodLust to fall back cleanly to normal page handling.
pub(crate) fn probe(
    request: &Request,
    data_dir: Option<&Path>,
    http: &Arc<Http>,
    runtime: &Handle,
    stop: &MediaStop,
) -> Result<Option<MediaInfo>> {
    if !is_http_url(&request.url) {
        return Ok(None);
    }
    if stop.is_halted() {
        return Err(trouble(TroubleKind::Cut, "halted"));
    }
    let tools = Tools::locate(data_dir);
    let Some(yt_dlp) = tools.yt_dlp.as_deref() else {
        return Ok(None);
    };

    let proxy = MediaProxy::start(runtime, Arc::clone(http), request.clone(), None)?;
    let network = http.network();
    let config = SessionFiles::create(request, &network, &proxy.url(), proxy.ca_pem(), data_dir)?;
    let deadline = Duration::from_secs(u64::from(network.patience).saturating_mul(3))
        .clamp(MIN_PROBE_DEADLINE, MAX_PROBE_DEADLINE);

    let mut command = Command::new(yt_dlp);
    configure_child(&mut command);
    command
        .env("SSL_CERT_FILE", config.ca_cert_path())
        .env("REQUESTS_CA_BUNDLE", config.ca_cert_path())
        .env("CURL_CA_BUNDLE", config.ca_cert_path())
        .arg("--ignore-config")
        .arg("--config-locations")
        .arg(config.config_path())
        .arg("--dump-single-json")
        .arg("--no-playlist")
        .arg("--no-warnings")
        .arg("--no-color")
        .arg("--skip-download")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(dir) = tools.ffmpeg_dir() {
        command.arg("--ffmpeg-location").arg(dir);
    }
    command.arg("--").arg(&request.url);

    let mut child = command.spawn().map_err(|err| {
        trouble(
            TroubleKind::Unable,
            format!("failed to start yt-dlp: {err}"),
        )
    })?;
    let killer = ProcessKiller::attach(&child);
    if !stop.attach(killer) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(trouble(TroubleKind::Cut, "halted"));
    }

    let timed_out = Arc::new(AtomicBool::new(false));
    let (done_tx, done_rx) = oneshot::channel::<()>();
    let watchdog = {
        let stop = stop.clone();
        let timed_out = Arc::clone(&timed_out);
        runtime.spawn(async move {
            tokio::select! {
                _ = done_rx => {}
                () = tokio::time::sleep(deadline) => {
                    timed_out.store(true, Ordering::SeqCst);
                    stop.halt();
                }
            }
        })
    };

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| trouble(TroubleKind::Unable, "yt-dlp stdout unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| trouble(TroubleKind::Unable, "yt-dlp stderr unavailable"))?;

    let err_reader = thread::spawn(move || read_tail_lines(BufReader::new(stderr)));
    let raw_result = read_bounded(stdout, MAX_PROBE_BYTES, stop);
    if raw_result.is_err() || stop.is_halted() {
        stop.halt();
        let _ = child.kill();
    }
    let status = child.wait();
    let err_lines = err_reader.join().unwrap_or_default();
    let _ = done_tx.send(());
    watchdog.abort();
    stop.detach();
    drop(config);
    drop(proxy);

    if timed_out.load(Ordering::SeqCst) {
        return Err(trouble(
            TroubleKind::Silence,
            "yt-dlp metadata probe timed out",
        ));
    }
    if stop.is_halted() {
        return Err(trouble(TroubleKind::Cut, "halted"));
    }

    let raw_json = raw_result?;
    let status =
        status.map_err(|err| trouble(TroubleKind::Unable, format!("yt-dlp wait failed: {err}")))?;

    if !status.success() {
        let joined = err_lines.join(" | ");
        if is_unsupported_error(&joined) {
            return Ok(None);
        }
        return Err(trouble(
            classify_ytdlp_error(&joined),
            if joined.is_empty() {
                format!("yt-dlp exited with {status}")
            } else {
                joined
            },
        ));
    }

    formats::parse_info(&raw_json, tools.ffmpeg.is_some())
}

/// Downloads and merges the selected format into `job.part_path`, returning the final byte length.
pub(crate) fn download(
    job: &MediaJob,
    data_dir: Option<&Path>,
    http: &Arc<Http>,
    runtime: &Handle,
    share: Share,
    stop: &MediaStop,
    mut on_progress: impl FnMut(MediaProgress),
) -> Result<u64> {
    if !is_http_url(&job.request.url) {
        return Err(trouble(TroubleKind::Address, "unsupported media URL"));
    }
    let tools = Tools::locate(data_dir);
    let yt_dlp = tools.yt_dlp.as_deref().ok_or_else(|| {
        trouble(
            TroubleKind::Unable,
            "yt-dlp was not found beside BloodLust or in PATH",
        )
    })?;

    if stop.is_halted() {
        return Err(trouble(TroubleKind::Cut, "halted"));
    }

    let stage_dir = staging_dir(&job.part_path);
    fs::create_dir_all(&stage_dir).map_err(|err| {
        trouble(
            TroubleKind::Disk,
            format!("cannot create staging dir: {err}"),
        )
    })?;

    let proxy = MediaProxy::start(runtime, Arc::clone(http), job.request.clone(), Some(share))?;
    let network = http.network();
    let config = SessionFiles::create(
        &job.request,
        &network,
        &proxy.url(),
        proxy.ca_pem(),
        data_dir,
    )?;

    let output_template = stage_dir.join("media.%(ext)s");
    let mut command = Command::new(yt_dlp);
    configure_child(&mut command);
    command
        .env("SSL_CERT_FILE", config.ca_cert_path())
        .env("REQUESTS_CA_BUNDLE", config.ca_cert_path())
        .env("CURL_CA_BUNDLE", config.ca_cert_path())
        .arg("--ignore-config")
        .arg("--config-locations")
        .arg(config.config_path())
        .arg("--no-playlist")
        .arg("--no-warnings")
        .arg("--no-color")
        .arg("--no-mtime")
        .arg("--newline")
        .arg("--continue")
        .arg("--progress")
        .arg("--progress-template")
        .arg(format!(
            "download:{PROGRESS_PREFIX}%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s"
        ))
        .arg("-f")
        .arg(if job.selector.is_empty() {
            "bestvideo+bestaudio/best"
        } else {
            &job.selector
        })
        .arg("-o")
        .arg(&output_template)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(dir) = tools.ffmpeg_dir() {
        command.arg("--ffmpeg-location").arg(dir);
    }

    if job.audio_only {
        command
            .arg("--extract-audio")
            .arg("--audio-format")
            .arg(if job.ext.is_empty() { "mp3" } else { &job.ext });
    } else if !job.ext.is_empty() && tools.ffmpeg.is_some() {
        command
            .arg("--merge-output-format")
            .arg(&job.ext)
            .arg("--remux-video")
            .arg(&job.ext);
    }

    command.arg("--").arg(&job.request.url);

    let mut child = command.spawn().map_err(|err| {
        trouble(
            TroubleKind::Unable,
            format!("failed to start yt-dlp: {err}"),
        )
    })?;
    let killer = ProcessKiller::attach(&child);

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| trouble(TroubleKind::Unable, "yt-dlp stdout unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| trouble(TroubleKind::Unable, "yt-dlp stderr unavailable"))?;

    if !stop.attach(killer) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(trouble(TroubleKind::Cut, "halted"));
    }

    let err_reader = thread::spawn(move || read_tail_lines(BufReader::new(stderr)));

    let mut committed: u64 = 0;
    let mut current_stream: u64 = 0;
    let mut reader = BufReader::new(stdout);
    let mut raw = Vec::new();
    let mut read_error = false;
    loop {
        raw.clear();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) => break,
            Ok(_) => {
                if stop.is_halted() {
                    break;
                }
                let line = String::from_utf8_lossy(&raw);
                if let Some((downloaded, total)) = parse_progress_line(line.trim()) {
                    if downloaded < current_stream {
                        committed = committed.saturating_add(current_stream);
                    }
                    current_stream = downloaded;
                    let done = committed.saturating_add(current_stream);
                    let combined_total =
                        total.map(|whole| committed.saturating_add(whole).max(done));
                    on_progress(MediaProgress {
                        done,
                        total: combined_total,
                    });
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => {
                read_error = true;
                break;
            }
        }
    }
    // Close our stdout read end before waiting so a child cannot block on a full pipe.
    drop(reader);

    if stop.is_halted() || read_error {
        if stop.is_halted() {
            stop.halt();
        }
        let _ = child.kill();
    }

    let status = child.wait();
    let err_lines = err_reader.join().unwrap_or_default();
    stop.detach();
    drop(config);
    drop(proxy);

    if stop.is_halted() {
        return Err(trouble(TroubleKind::Cut, "halted"));
    }

    let status =
        status.map_err(|err| trouble(TroubleKind::Unable, format!("yt-dlp wait failed: {err}")))?;

    if !status.success() {
        let joined = err_lines.join(" | ");
        return Err(trouble(
            classify_ytdlp_error(&joined),
            if joined.is_empty() {
                format!("yt-dlp exited with {status}")
            } else {
                joined
            },
        ));
    }

    let produced = find_produced_file(&stage_dir, &job.ext).ok_or_else(|| {
        trouble(
            TroubleKind::Disk,
            if job.ext.is_empty() {
                "yt-dlp finished but produced no output media file".to_owned()
            } else {
                format!("yt-dlp did not produce a .{} media file", job.ext)
            },
        )
    })?;

    let final_len = fs::metadata(&produced)
        .map_err(|err| trouble(TroubleKind::Disk, format!("cannot stat output file: {err}")))?
        .len();

    move_file_replace(&produced, &job.part_path)?;
    OpenOptions::new()
        .write(true)
        .open(&job.part_path)
        .and_then(|file| file.sync_all())
        .map_err(|err| trouble(TroubleKind::Disk, format!("cannot sync media: {err}")))?;
    let _ = fs::remove_dir_all(&stage_dir);

    on_progress(MediaProgress {
        done: final_len,
        total: Some(final_len),
    });
    Ok(final_len)
}

fn staging_dir(part_path: &Path) -> PathBuf {
    let mut name = part_path.as_os_str().to_os_string();
    name.push(".media");
    PathBuf::from(name)
}

fn find_produced_file(stage_dir: &Path, expected_ext: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(stage_dir).ok()?;
    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "part" | "ytdl" | "temp") {
            continue;
        }
        candidates.push((path, ext));
    }
    if !expected_ext.is_empty() {
        if let Some((path, _)) = candidates.iter().find(|(path, ext)| {
            path.file_stem() == Some(OsStr::new("media")) && ext.eq_ignore_ascii_case(expected_ext)
        }) {
            return Some(path.clone());
        }
        return candidates
            .into_iter()
            .filter(|(_, ext)| ext.eq_ignore_ascii_case(expected_ext))
            .max_by_key(|(path, _)| fs::metadata(path).map_or(0, |meta| meta.len()))
            .map(|(path, _)| path);
    }
    if let Some((path, _)) = candidates
        .iter()
        .find(|(path, _)| path.file_stem() == Some(OsStr::new("media")))
    {
        return Some(path.clone());
    }
    candidates
        .into_iter()
        .max_by_key(|(path, _)| fs::metadata(path).map_or(0, |meta| meta.len()))
        .map(|(path, _)| path)
}

fn move_file_replace(from: &Path, to: &Path) -> Result<()> {
    if to.exists() {
        let _ = fs::remove_file(to);
    }
    if fs::rename(from, to).is_err() {
        fs::copy(from, to)
            .map_err(|err| trouble(TroubleKind::Disk, format!("cannot place media: {err}")))?;
        let _ = fs::remove_file(from);
    }
    Ok(())
}

fn search_roots(data_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        roots.push(dir.to_path_buf());
        roots.push(dir.join("bin"));
    }
    if let Some(dir) = data_dir {
        roots.push(dir.join("tools"));
        roots.push(dir.to_path_buf());
    }
    roots
}

fn find_binary(name: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let file_name = format!("{name}{}", env::consts::EXE_SUFFIX);
    for root in roots {
        let candidate = root.join(&file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(&file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn is_http_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn is_unsupported_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("unsupported url") || lower.contains("no video formats found")
}

/// Maps `yt-dlp` stderr text to retryable network/server kinds vs. final failures.
fn classify_ytdlp_error(stderr: &str) -> TroubleKind {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("certificate verify failed")
        || lower.contains("self-signed certificate")
        || lower.contains("self signed certificate")
        || lower.contains("unable to get local issuer certificate")
        || lower.contains("ssl: cert")
    {
        return TroubleKind::Certificate;
    }
    if lower.contains("no space left on device") || lower.contains("disk full") {
        return TroubleKind::DiskFull;
    }
    if lower.contains("permission denied") || lower.contains("access is denied") {
        return TroubleKind::Denied;
    }
    if lower.contains("http error 429")
        || lower.contains("http error 500")
        || lower.contains("http error 502")
        || lower.contains("http error 503")
        || lower.contains("http error 504")
        || lower.contains("too many requests")
        || lower.contains("service unavailable")
        || lower.contains("bad gateway")
        || lower.contains("gateway timeout")
        || lower.contains("internal server error")
    {
        return TroubleKind::Status;
    }
    if lower.contains("http error 401")
        || lower.contains("http error 403")
        || lower.contains("http error 404")
        || lower.contains("http error 410")
        || lower.contains("private video")
        || lower.contains("video unavailable")
        || lower.contains("login required")
        || lower.contains("drm protected")
        || lower.contains("requested format is not available")
    {
        return TroubleKind::Unable;
    }
    if lower.contains("proxyerror")
        || lower.contains("proxy error")
        || lower.contains("407 proxy")
        || lower.contains("tunnel connection failed")
    {
        return TroubleKind::Proxy;
    }
    if lower.contains("timed out") || lower.contains("timeout") || lower.contains("time out") {
        return TroubleKind::Silence;
    }
    if lower.contains("getaddrinfo failed")
        || lower.contains("name or service not known")
        || lower.contains("temporary failure in name resolution")
        || lower.contains("nodename nor servname")
        || lower.contains("failed to resolve")
    {
        return TroubleKind::Name;
    }
    if lower.contains("connection refused")
        || lower.contains("errno 111")
        || lower.contains("winerror 10061")
    {
        return TroubleKind::Refused;
    }
    if lower.contains("connection reset")
        || lower.contains("connection aborted")
        || lower.contains("remotedisconnected")
        || lower.contains("remote end closed")
        || lower.contains("broken pipe")
        || lower.contains("unexpected eof")
        || lower.contains("incomplete read")
        || lower.contains("chunkedencodingerror")
        || lower.contains("network is unreachable")
        || lower.contains("unable to download webpage")
        || lower.contains("urlopen error")
    {
        return TroubleKind::Cut;
    }
    TroubleKind::Unable
}

fn read_bounded(mut reader: impl Read, limit: usize, stop: &MediaStop) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0_u8; 16 * 1024];
    loop {
        if stop.is_halted() {
            return Err(trouble(TroubleKind::Cut, "halted"));
        }
        let n = match reader.read(&mut chunk) {
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => {
                return Err(trouble(TroubleKind::Unable, format!("read failed: {err}")));
            }
        };
        if n == 0 {
            return Ok(buf);
        }
        let Some(slice) = chunk.get(..n) else {
            return Ok(buf);
        };
        if buf.len().saturating_add(slice.len()) > limit {
            return Err(trouble(
                TroubleKind::Large,
                "yt-dlp metadata exceeded limit",
            ));
        }
        buf.extend_from_slice(slice);
    }
}

fn read_tail_lines(mut reader: impl BufRead) -> Vec<String> {
    let mut lines = VecDeque::with_capacity(MAX_ERR_LINES);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        match reader.read_until(b'\n', &mut raw) {
            Ok(0) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&raw);
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if lines.len() == MAX_ERR_LINES {
                    lines.pop_front();
                }
                lines.push_back(trimmed.to_owned());
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    lines.into()
}

fn parse_progress_line(line: &str) -> Option<(u64, Option<u64>)> {
    let rest = line.strip_prefix(PROGRESS_PREFIX)?;
    let mut parts = rest.split('|');
    let downloaded = parts.next()?.trim().parse::<u64>().ok()?;
    let total = parts
        .next()
        .and_then(|value| value.trim().parse::<u64>().ok());
    let estimate = parts
        .next()
        .and_then(|value| value.trim().parse::<u64>().ok());
    Some((downloaded, total.or(estimate)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_yt_dlp_progress_lines() {
        assert_eq!(
            parse_progress_line("BLOODLUST_PROG|1048576|4194304|NA"),
            Some((1_048_576, Some(4_194_304)))
        );
        assert_eq!(
            parse_progress_line("BLOODLUST_PROG|512|NA|2048"),
            Some((512, Some(2048)))
        );
        assert_eq!(parse_progress_line("[download] 10.0%"), None);
    }

    #[test]
    fn reads_non_utf8_stderr_without_stopping() {
        let data: &[u8] = b"first line\n\xff\xfe bad bytes\nlast line\n";
        let lines = read_tail_lines(BufReader::new(data));
        assert_eq!(lines.len(), 3);
        assert_eq!(lines.first().map(String::as_str), Some("first line"));
        assert_eq!(lines.last().map(String::as_str), Some("last line"));
    }

    #[test]
    fn classifies_retryable_and_final_ytdlp_errors() {
        assert_eq!(
            classify_ytdlp_error(
                "ERROR: Unable to download webpage: HTTP Error 503: Service Unavailable"
            ),
            TroubleKind::Status
        );
        assert_eq!(
            classify_ytdlp_error("ERROR: HTTP Error 429: Too Many Requests"),
            TroubleKind::Status
        );
        assert_eq!(
            classify_ytdlp_error("ERROR: [Errno 104] Connection reset by peer"),
            TroubleKind::Cut
        );
        assert_eq!(
            classify_ytdlp_error("ERROR: Read timed out"),
            TroubleKind::Silence
        );
        assert_eq!(
            classify_ytdlp_error("ERROR: Failed to resolve host: getaddrinfo failed"),
            TroubleKind::Name
        );
        assert_eq!(
            classify_ytdlp_error("ERROR: SSL: CERTIFICATE_VERIFY_FAILED"),
            TroubleKind::Certificate
        );
        assert_eq!(
            classify_ytdlp_error("ERROR: Unable to download webpage: HTTP Error 404: Not Found"),
            TroubleKind::Unable
        );
        assert_eq!(
            classify_ytdlp_error("ERROR: Requested format is not available"),
            TroubleKind::Unable
        );
    }
}
