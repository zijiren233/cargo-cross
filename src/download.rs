//! Download and archive extraction utilities for cargo-cross

use crate::color;
use crate::error::{CrossError, Result};
use futures_util::StreamExt;
use indicatif::{ProgressBar, ProgressStyle};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::fs::{self, File};
use tokio::io::AsyncWriteExt;

/// Shared tick interval for progress bars (100ms)
const TICK_INTERVAL: Duration = Duration::from_millis(100);

/// Maximum number of retry attempts for downloads
const MAX_RETRIES: u32 = 3;

/// Initial retry delay (doubles with each retry)
const INITIAL_RETRY_DELAY: Duration = Duration::from_secs(1);

/// Cached progress styles to avoid repeated template parsing
static DOWNLOAD_SPINNER_STYLE: LazyLock<ProgressStyle> = LazyLock::new(|| {
    ProgressStyle::default_spinner()
        .template("{spinner:.green} Downloading [{elapsed_precise}] {bytes}")
        .unwrap()
});

static DOWNLOAD_BAR_STYLE: LazyLock<ProgressStyle> = LazyLock::new(|| {
    ProgressStyle::default_bar()
        .template("{spinner:.green} Downloading [{elapsed_precise}] [{bar:40.cyan/blue}] {bytes}/{total_bytes} ({bytes_per_sec}, {eta})")
        .unwrap()
        .progress_chars("=> ")
});

static EXTRACT_SPINNER_STYLE: LazyLock<ProgressStyle> = LazyLock::new(|| {
    ProgressStyle::default_spinner()
        .template("{spinner:.magenta} Extracting  [{elapsed_precise}] {pos} files ({my_per_sec}/s)")
        .unwrap()
        .with_key(
            "my_per_sec",
            |state: &indicatif::ProgressState, w: &mut dyn std::fmt::Write| {
                write!(w, "{:.0}", state.per_sec()).unwrap();
            },
        )
});

static EXTRACT_BAR_STYLE: LazyLock<ProgressStyle> = LazyLock::new(|| {
    ProgressStyle::default_bar()
        .template("{spinner:.magenta} Extracting  [{elapsed_precise}] [{bar:40.magenta/white}] {pos}/{len} files ({my_per_sec}/s, {eta})")
        .unwrap()
        .progress_chars("=> ")
        .with_key("my_per_sec", |state: &indicatif::ProgressState, w: &mut dyn std::fmt::Write| {
            write!(w, "{:.0}", state.per_sec()).unwrap();
        })
});

/// Archive format
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    TarGz,
    Zip,
}

impl ArchiveFormat {
    /// Detect format from URL or filename
    #[must_use]
    pub fn from_url(url: &str) -> Option<Self> {
        let lower = url.to_lowercase();
        if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
            Some(Self::TarGz)
        } else if lower.ends_with(".zip") {
            Some(Self::Zip)
        } else {
            None
        }
    }
}

/// HTTP client wrapper for consistent configuration
fn create_http_client() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent("cargo-cross")
        .http1_only()
        .timeout(Duration::from_mins(5)) // 5 minutes timeout
        .build()
}

/// Check if an error is retryable (network errors, timeouts, etc.)
fn is_retryable_error(err: &reqwest::Error) -> bool {
    err.is_timeout()
        || err.is_connect()
        || err.is_request()
        || (err.is_status() && err.status().is_some_and(|s| s.is_server_error()))
}

/// The delay before a retry: it doubles with every attempt, and it is short
/// in the tests, which fail on purpose
fn retry_delay(attempt: u32) -> Duration {
    let initial = if cfg!(test) {
        Duration::from_millis(10)
    } else {
        INITIAL_RETRY_DELAY
    };
    initial * 2_u32.pow(attempt - 1)
}

/// Send HTTP GET request with automatic retry on transient failures
async fn send_request_with_retry(client: &reqwest::Client, url: &str) -> Result<reqwest::Response> {
    send_request_with_retry_range(client, url, None).await
}

/// Send HTTP GET request with Range header support and automatic retry
async fn send_request_with_retry_range(
    client: &reqwest::Client,
    url: &str,
    start_pos: Option<u64>,
) -> Result<reqwest::Response> {
    let mut last_error = None;

    for attempt in 0..=MAX_RETRIES {
        if attempt > 0 {
            tokio::time::sleep(retry_delay(attempt)).await;
        }

        let mut request = client.get(url);

        // Add Range header if resuming
        if let Some(pos) = start_pos {
            if pos > 0 {
                request = request.header("Range", format!("bytes={pos}-"));
            }
        }

        match request.send().await {
            Ok(response) => {
                let status = response.status();

                // A server that gets a range beyond the content answers 416; the
                // caller decides whether the partial file is complete
                if status.is_success()
                    || status == reqwest::StatusCode::PARTIAL_CONTENT
                    || status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE
                {
                    return Ok(response);
                }

                return Err(CrossError::DownloadFailed(format!(
                    "HTTP {status} for {url}"
                )));
            }
            Err(err) => {
                if !is_retryable_error(&err) || attempt == MAX_RETRIES {
                    // Non-retryable error or max retries reached
                    return Err(err.into());
                }
                last_error = Some(err);
            }
        }
    }

    // This should never be reached, but just in case
    Err(last_error.map_or_else(
        || CrossError::DownloadFailed("Unknown error".to_string()),
        Into::into,
    ))
}

/// Download to file with resume support and automatic retry
///
/// A partial file of an earlier attempt is completed: the request asks for
/// the rest of the content. Servers differ in what they answer, and each
/// answer has to keep the file whole: the rest (206), the whole content (200,
/// the partial file starts over), or nothing (416, the partial file already
/// holds everything). A body that ends before the announced last byte is an
/// attempt that failed, like a broken connection.
async fn download_with_resume(
    client: &reqwest::Client,
    url: &str,
    file_path: &Path,
    pb: &ProgressBar,
    already_downloaded: u64,
    total_size: Option<u64>,
) -> Result<()> {
    // Set initial position if resuming
    pb.set_position(already_downloaded);

    let mut downloaded = already_downloaded;
    let mut attempt = 0;
    'retry: loop {
        let response = send_request_with_retry_range(client, url, Some(downloaded)).await?;

        if response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            if total_size == Some(downloaded) {
                break;
            }
            // The partial file is longer than the content has become: start over
            fs::remove_file(file_path).await?;
            downloaded = 0;
            pb.set_position(0);
            continue 'retry;
        }

        // A server that ignores the range sends the whole content: the
        // partial file starts over, appended to it would corrupt it
        let resuming = downloaded > 0 && response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        let mut file = if resuming {
            File::options()
                .append(true)
                .create(true)
                .open(file_path)
                .await?
        } else {
            downloaded = 0;
            pb.set_position(0);
            File::create(file_path).await?
        };

        // What this answer has to bring: its length from where the file stands
        let expected_end = response.content_length().map(|len| downloaded + len);

        let mut stream = response.bytes_stream();
        let mut failure = None;

        while let Some(chunk_result) = stream.next().await {
            let chunk = match chunk_result {
                Ok(chunk) => chunk,
                Err(err) => {
                    // Network error during streaming: the next attempt goes on from here
                    failure = Some(err);
                    break;
                }
            };
            file.write_all(&chunk).await?;
            downloaded += chunk.len() as u64;
            pb.inc(chunk.len() as u64);
        }
        file.flush().await?;

        // The connection may also close before the announced last byte
        let short = expected_end.is_some_and(|end| downloaded < end);
        if failure.is_none() && !short {
            break;
        }

        if attempt >= MAX_RETRIES {
            let reason = failure.map_or_else(
                || {
                    format!(
                        "{downloaded} of {} bytes arrived",
                        expected_end.unwrap_or(downloaded)
                    )
                },
                |err| err.to_string(),
            );
            return Err(CrossError::DownloadFailed(format!(
                "Max retries reached: {reason}"
            )));
        }

        attempt += 1;
        tokio::time::sleep(retry_delay(attempt)).await;
    }

    // Two runs writing the partial file at the same time, or a content that
    // changed in between: the file is not what was announced
    if let Some(total) = total_size {
        if downloaded != total {
            return Err(CrossError::DownloadFailed(format!(
                "{downloaded} of {total} bytes arrived for {url}"
            )));
        }
    }

    Ok(())
}

/// Download a file from URL with progress indication, resume support and automatic retry
pub async fn download_file(url: &str, dest: &Path) -> Result<()> {
    let client = create_http_client()?;

    // Ensure parent directory exists
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).await?;
    }

    // Download to temporary file
    // Note: Can't use with_extension() because dest may contain dots (e.g., v0.7.7)
    let temp_path = dest.parent().map_or_else(
        || {
            std::path::PathBuf::from(format!(
                "{}.tmp",
                dest.file_name().unwrap().to_string_lossy()
            ))
        },
        |p| {
            p.join(format!(
                "{}.tmp",
                dest.file_name().unwrap().to_string_lossy()
            ))
        },
    );

    // Check if partial file exists
    let already_downloaded = if temp_path.exists() {
        fs::metadata(&temp_path).await?.len()
    } else {
        0
    };

    // Get total size (try without Range first to get accurate size)
    let response = send_request_with_retry(&client, url).await?;
    let total_size = response.content_length();
    drop(response); // Close the connection

    // Create progress bar
    let pb = create_download_progress_bar(total_size);

    // Download with resume support
    download_with_resume(
        &client,
        url,
        &temp_path,
        &pb,
        already_downloaded,
        total_size,
    )
    .await?;

    pb.finish_with_message("Download complete");

    // Rename to final destination
    fs::rename(&temp_path, dest).await?;

    Ok(())
}

/// Download and extract an archive
pub async fn download_and_extract(
    url: &str,
    dest: &Path,
    format: Option<ArchiveFormat>,
    github_proxy: Option<&str>,
) -> Result<()> {
    let format = format
        .or_else(|| ArchiveFormat::from_url(url))
        .ok_or_else(|| CrossError::UnsupportedArchiveFormat(url.to_string()))?;

    // Apply GitHub proxy if configured
    let url = apply_github_proxy(url, github_proxy);

    // Get absolute path for destination
    let dest = if dest.is_absolute() {
        dest.to_path_buf()
    } else {
        std::env::current_dir()?.join(dest)
    };

    // Create parent directory
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).await?;
    }

    // Use temporary directory for extraction
    // Note: Can't use with_extension() because dest may contain dots (e.g., v0.7.7)
    let temp_dir = dest.parent().unwrap().join(format!(
        "{}.tmp",
        dest.file_name().unwrap().to_string_lossy()
    ));
    cleanup_and_create_dir(&temp_dir).await?;

    color::log_info(&format!(
        "Downloading \"{}\" to \"{}\"",
        color::green(&url),
        color::green(&dest.display().to_string())
    ));

    let start_time = std::time::Instant::now();

    // Download and extract based on format
    let result = match format {
        ArchiveFormat::TarGz => download_and_extract_tar_gz(&url, &temp_dir).await,
        ArchiveFormat::Zip => download_and_extract_zip(&url, &temp_dir).await,
    };

    // Clean up temp directory on failure
    if result.is_err() {
        fs::remove_dir_all(&temp_dir).await.ok();
        return result;
    }

    // Move extracted content to final destination
    finalize_extraction(&temp_dir, &dest).await?;

    let elapsed = start_time.elapsed();
    color::log_success(&format!(
        "Download and extraction successful (took {})",
        color::yellow(&format!("{}s", elapsed.as_secs()))
    ));

    Ok(())
}

/// Download archive file with resume support and progress tracking
async fn download_archive(url: &str, file_path: &Path) -> Result<()> {
    let client = create_http_client()?;

    // Check if partial file exists
    let already_downloaded = if file_path.exists() {
        fs::metadata(file_path).await?.len()
    } else {
        0
    };

    // Get total size for progress bar
    let response = send_request_with_retry(&client, url).await?;
    let total_size = response.content_length();
    drop(response); // Close the connection

    // Create download progress bar
    let download_pb = create_download_progress_bar(total_size);

    // Download with resume support
    download_with_resume(
        &client,
        url,
        file_path,
        &download_pb,
        already_downloaded,
        total_size,
    )
    .await?;

    download_pb.finish_with_message("Download complete");

    Ok(())
}

/// Download and extract a tar.gz archive with resume support and automatic retry
async fn download_and_extract_tar_gz(url: &str, dest: &Path) -> Result<()> {
    use async_compression::tokio::bufread::GzipDecoder;
    use tokio::io::BufReader;
    use tokio_tar::ArchiveBuilder;

    // Download to {dest}.tar.gz file first (with resume support)
    // Note: Can't use with_extension() because dest may contain dots (e.g., v0.7.7)
    let archive_path = dest.parent().unwrap().join(format!(
        "{}.tar.gz",
        dest.file_name().unwrap().to_string_lossy()
    ));
    download_archive(url, &archive_path).await?;

    // Now extract the downloaded archive
    let extract_pb = create_extract_spinner();

    let file = File::open(&archive_path).await?;
    let buf_reader = BufReader::new(file);

    // Decompress and extract with permission preservation for executable files
    let decoder = GzipDecoder::new(buf_reader);
    let mut archive = ArchiveBuilder::new(decoder)
        .set_preserve_permissions(true)
        .build();

    let mut entries = archive
        .entries()
        .map_err(|e| CrossError::ExtractionFailed(e.to_string()))?;

    while let Some(entry) = entries.next().await {
        let mut entry = entry.map_err(|e| CrossError::ExtractionFailed(e.to_string()))?;
        entry
            .unpack_in(dest)
            .await
            .map_err(|e| CrossError::ExtractionFailed(e.to_string()))?;
        extract_pb.inc(1);
    }

    extract_pb.finish_with_message(format!("{} files extracted", extract_pb.position()));

    // Clean up archive file after extraction
    fs::remove_file(&archive_path).await.ok();

    Ok(())
}

/// Download and extract a ZIP archive with resume support and automatic retry
async fn download_and_extract_zip(url: &str, dest: &Path) -> Result<()> {
    // Download to {dest}.zip file
    // Note: Can't use with_extension() because dest may contain dots (e.g., v0.7.7)
    let zip_path = dest.parent().unwrap().join(format!(
        "{}.zip",
        dest.file_name().unwrap().to_string_lossy()
    ));
    download_archive(url, &zip_path).await?;

    // Extract ZIP with progress (creates its own progress bar with known total)
    extract_zip_archive(&zip_path, dest)?;

    // Clean up zip file after extraction
    fs::remove_file(&zip_path).await.ok();

    Ok(())
}

/// Extract ZIP archive from file with progress reporting
/// Based on zip crate's `extract_internal` implementation
fn extract_zip_archive(zip_path: &Path, dest: &Path) -> Result<()> {
    use std::fs;
    use std::io::Read;

    // Create destination directory
    fs::create_dir_all(dest)?;

    let file = fs::File::open(zip_path)?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| CrossError::ExtractionFailed(e.to_string()))?;

    let total_files = archive.len();

    // Create progress bar with known total (shows speed and ETA)
    let pb = create_extract_progress_bar(total_files);

    // Collect files that need permission setting (set at the end)
    #[cfg(unix)]
    let mut files_by_unix_mode: Vec<(std::path::PathBuf, u32)> = Vec::new();

    for i in 0..total_files {
        let mut file = archive
            .by_index(i)
            .map_err(|e| CrossError::ExtractionFailed(e.to_string()))?;

        let outpath = match file.enclosed_name() {
            Some(path) => dest.join(path),
            None => continue,
        };

        // Handle symlinks: read target first, then drop file handle before creating symlink
        #[allow(clippy::cast_possible_truncation)] // symlink targets are typically small
        let symlink_target = if file.is_symlink() && (cfg!(unix) || cfg!(windows)) {
            let mut target = Vec::with_capacity(file.size() as usize);
            file.read_to_end(&mut target)
                .map_err(|e| CrossError::ExtractionFailed(e.to_string()))?;
            Some(target)
        } else if file.is_dir() {
            // Create directory and ensure it's writable for subsequent file extractions
            make_writable_dir_all(&outpath)?;
            continue;
        } else {
            None
        };

        // Drop file handle before creating symlink or re-opening for copy
        drop(file);

        if let Some(target) = symlink_target {
            // Create parent directory if needed
            if let Some(parent) = outpath.parent() {
                make_writable_dir_all(parent)?;
            }

            #[cfg(unix)]
            {
                use std::os::unix::fs::symlink;
                let target_str = std::str::from_utf8(&target)
                    .map_err(|e| CrossError::ExtractionFailed(e.to_string()))?;
                // Remove existing file/symlink if present
                if outpath.symlink_metadata().is_ok() {
                    fs::remove_file(&outpath).ok();
                }
                symlink(target_str, &outpath)
                    .map_err(|e| CrossError::ExtractionFailed(e.to_string()))?;
            }
            #[cfg(not(unix))]
            {
                // On non-Unix, write target as file content
                if let Some(parent) = outpath.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&outpath, &target)?;
            }
        } else {
            // Regular file: re-open file handle and copy content
            let mut file = archive
                .by_index(i)
                .map_err(|e| CrossError::ExtractionFailed(e.to_string()))?;

            if let Some(parent) = outpath.parent() {
                make_writable_dir_all(parent)?;
            }

            let mut outfile = fs::File::create(&outpath)?;
            std::io::copy(&mut file, &mut outfile)?;

            // Collect permissions for later (don't set immediately)
            #[cfg(unix)]
            if let Some(mode) = file.unix_mode() {
                files_by_unix_mode.push((outpath.clone(), mode));
            }
        }

        pb.inc(1);
    }

    // Set permissions at the end, in reverse path order
    // This ensures child permissions are set before parent becomes unwritable
    #[cfg(unix)]
    {
        use std::cmp::Reverse;
        use std::os::unix::fs::PermissionsExt;

        if files_by_unix_mode.len() > 1 {
            files_by_unix_mode.sort_by_key(|(path, _)| Reverse(path.clone()));
        }
        for (path, mode) in files_by_unix_mode {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
        }
    }

    pb.finish_with_message(format!("{total_files} files extracted"));
    Ok(())
}

/// Create directory and ensure it's writable (for subsequent file extractions)
fn make_writable_dir_all(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(path)?;
        let current_mode = metadata.permissions().mode();
        // Add owner rwx permissions to ensure directory is writable
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700 | current_mode))?;
    }
    Ok(())
}

/// Create a progress bar for download with steady tick
fn create_download_progress_bar(total_size: Option<u64>) -> ProgressBar {
    if std::env::var_os("CARGO_CROSS_SILENT").is_some() {
        return ProgressBar::hidden();
    }

    let pb = total_size.map_or_else(
        || {
            let pb = ProgressBar::new_spinner();
            pb.set_style(DOWNLOAD_SPINNER_STYLE.clone());
            pb
        },
        |size| {
            let pb = ProgressBar::new(size);
            pb.set_style(DOWNLOAD_BAR_STYLE.clone());
            pb
        },
    );
    pb.enable_steady_tick(TICK_INTERVAL);
    pb
}

/// Create a spinner for extraction progress with steady tick
fn create_extract_spinner() -> ProgressBar {
    if std::env::var_os("CARGO_CROSS_SILENT").is_some() {
        return ProgressBar::hidden();
    }

    let pb = ProgressBar::new_spinner();
    pb.set_style(EXTRACT_SPINNER_STYLE.clone());
    pb.enable_steady_tick(TICK_INTERVAL);
    pb
}

/// Create a progress bar for extraction with known total (shows speed and ETA)
fn create_extract_progress_bar(total: usize) -> ProgressBar {
    if std::env::var_os("CARGO_CROSS_SILENT").is_some() {
        return ProgressBar::hidden();
    }

    let pb = ProgressBar::new(total as u64);
    pb.set_style(EXTRACT_BAR_STYLE.clone());
    pb.enable_steady_tick(TICK_INTERVAL);
    pb
}

/// Apply GitHub proxy to URL if configured
fn apply_github_proxy(url: &str, proxy: Option<&str>) -> String {
    match proxy {
        Some(proxy) if url.starts_with("https://github.com") => format!("{proxy}{url}"),
        _ => url.to_string(),
    }
}

/// Clean up existing directory and create new one
async fn cleanup_and_create_dir(path: &Path) -> Result<()> {
    if path.exists() {
        fs::remove_dir_all(path).await.ok();
    }
    fs::create_dir_all(path).await?;
    Ok(())
}

/// Move extracted content to final destination, handling single top-level directory case
async fn finalize_extraction(temp_dir: &Path, dest: &Path) -> Result<()> {
    if dest.exists() {
        fs::remove_dir_all(dest).await.ok();
    }

    // Check if there's a single top-level directory
    let entries = collect_dir_entries(temp_dir).await?;

    if entries.len() == 1 && entries[0].file_type().await?.is_dir() {
        // Single directory - move it directly
        fs::rename(entries[0].path(), dest).await?;
        fs::remove_dir_all(temp_dir).await.ok();
    } else {
        // Multiple entries - move the whole temp directory
        fs::rename(temp_dir, dest).await?;
    }

    Ok(())
}

/// Collect directory entries
async fn collect_dir_entries(path: &Path) -> Result<Vec<fs::DirEntry>> {
    let mut entries = Vec::new();
    let mut read_dir = fs::read_dir(path).await?;
    while let Some(entry) = read_dir.next_entry().await? {
        entries.push(entry);
    }
    Ok(entries)
}

/// Check if a directory exists and has content
pub async fn dir_exists_and_not_empty(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }

    if let Ok(mut entries) = fs::read_dir(path).await {
        entries.next_entry().await.ok().flatten().is_some()
    } else {
        false
    }
}

/// Download cross-compiler if not already present
pub async fn download_cross_compiler(
    compiler_dir: &Path,
    download_url: &str,
    github_proxy: Option<&str>,
) -> Result<()> {
    if !dir_exists_and_not_empty(compiler_dir).await {
        download_and_extract(download_url, compiler_dir, None, github_proxy).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_archive_format_detection() {
        assert_eq!(
            ArchiveFormat::from_url("foo.tar.gz"),
            Some(ArchiveFormat::TarGz)
        );
        assert_eq!(
            ArchiveFormat::from_url("foo.tgz"),
            Some(ArchiveFormat::TarGz)
        );
        assert_eq!(ArchiveFormat::from_url("foo.zip"), Some(ArchiveFormat::Zip));
        assert_eq!(ArchiveFormat::from_url("foo.txt"), None);
        assert_eq!(ArchiveFormat::from_url("foo.tar.xz"), None); // Not supported
    }

    #[test]
    fn test_github_proxy() {
        assert_eq!(
            apply_github_proxy("https://github.com/foo/bar", Some("https://proxy.com/")),
            "https://proxy.com/https://github.com/foo/bar"
        );
        assert_eq!(
            apply_github_proxy("https://other.com/foo", Some("https://proxy.com/")),
            "https://other.com/foo"
        );
        assert_eq!(
            apply_github_proxy("https://github.com/foo/bar", None),
            "https://github.com/foo/bar"
        );
    }

    /// What a server answers to the request for the rest of a download
    #[derive(Clone, Copy)]
    enum Answer {
        /// The whole content again, the range ignored
        Whole,
        /// The rest of the content
        Rest,
        /// The rest, cut short every time
        Short,
    }

    /// A server for one content on a local port: the request that asks for
    /// the size gets everything, the download after it is cut off halfway, and
    /// what a request for the rest gets depends on `answer`
    async fn serve(listener: tokio::net::TcpListener, body: Vec<u8>, answer: Answer) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut bodies = 0;
        let mut cuts = 1;
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut head = Vec::new();
            let mut buf = [0u8; 1024];
            while let Ok(n) = socket.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                head.extend_from_slice(&buf[..n]);
                if head.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            let head = String::from_utf8_lossy(&head).to_string();
            let range = head
                .lines()
                .find_map(|line| line.strip_prefix("range: bytes="))
                .map(|value| value.trim().to_string());

            let is_range = range.is_some();
            let (response, content): (String, &[u8]) = match range {
                Some(range) => {
                    let start: usize = range.trim_end_matches('-').parse().unwrap();
                    if matches!(answer, Answer::Whole) {
                        (head_ok(&body), body.as_slice())
                    } else {
                        let response = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            start,
                            body.len() - 1,
                            body.len(),
                            body.len() - start,
                        );
                        (response, &body[start..])
                    }
                }
                None => {
                    bodies += 1;
                    (head_ok(&body), body.as_slice())
                }
            };

            // The first download is cut off halfway once, a short answer
            // ends halfway every time
            let half = if matches!(answer, Answer::Short) {
                true
            } else if !is_range && bodies == 2 && cuts > 0 {
                cuts -= 1;
                true
            } else {
                false
            };
            let sent = if half {
                content.len() / 2
            } else {
                content.len()
            };
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.write_all(&content[..sent]).await;
            if sent < content.len() {
                // Away with the connection before the announced last byte
                drop(socket);
            }
        }
    }

    fn head_ok(body: &[u8]) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
    }

    /// Download the content through a server that fails once and then answers
    /// as `answer` says; returns what the file holds, or that no file arrived
    async fn download_after_a_failure(answer: Answer) -> std::result::Result<Vec<u8>, String> {
        std::env::set_var("NO_PROXY", "127.0.0.1,localhost");
        std::env::set_var("CARGO_CROSS_SILENT", "1");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = content();
        let server = tokio::spawn(serve(listener, body.clone(), answer));

        let dir = std::env::temp_dir().join(format!(
            "cargo-cross-download-{}-{}.bin",
            std::process::id(),
            answer as u8
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let dest = dir.join("file.tar.gz");
        let result = download_file(&format!("http://127.0.0.1:{port}/file.tar.gz"), &dest).await;
        server.abort();
        std::env::remove_var("NO_PROXY");
        std::env::remove_var("CARGO_CROSS_SILENT");

        match result {
            Ok(()) => {
                let partial = std::fs::read_dir(&dir).unwrap().any(|entry| {
                    entry
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .ends_with(".tmp")
                });
                let content = std::fs::read(&dest).unwrap();
                let _ = std::fs::remove_dir_all(&dir);
                assert!(!partial, "the partial file stayed behind");
                Ok(content)
            }
            Err(error) => {
                assert!(!dest.exists(), "a failed download left {dest:?}");
                let _ = std::fs::remove_dir_all(&dir);
                Err(error.to_string())
            }
        }
    }

    /// The content of the tests: enough for a few chunks
    fn content() -> Vec<u8> {
        (0..64 * 1024).map(|i| (i * 7 % 251) as u8).collect()
    }

    /// The cases run one after the other: they change the environment
    #[tokio::test]
    async fn test_the_download_after_a_failure() {
        // The rest of the content comes, and completes the partial file
        assert_eq!(download_after_a_failure(Answer::Rest).await, Ok(content()));

        // Appending the whole content to the half of it makes no file of the content
        assert_eq!(download_after_a_failure(Answer::Whole).await, Ok(content()));

        let error = download_after_a_failure(Answer::Short).await.unwrap_err();
        assert!(error.contains("Max retries reached"), "{error}");
    }
}
