use std::fs;
use std::path::{Path, PathBuf};

use crate::error::AppError;
use crate::model::{Provider, StreamInfo, StreamKind, Track};

const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "mp4", "webm",
];

/// Local audio file provider.
///
/// No provider auth is required. Only files inside `LOCAL_MUSIC_DIR` can be
/// searched and streamed. You are responsible for having the right to use the
/// files. No metadata database is parsed; filename/directory heuristics are
/// used and duration is left as 0.
pub struct LocalClient {
    root: PathBuf,
}

impl LocalClient {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<Track>, AppError> {
        let query = query.trim().to_ascii_lowercase();
        let mut files = Vec::new();
        let root = self.root_canonical()?;
        collect_audio_files(&root, &mut files)?;

        let mut tracks = Vec::new();
        for path in files {
            let relative = relative_string(&root, &path);
            let title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled")
                .to_string();
            let artist = path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Local")
                .to_string();
            let haystack = format!("{title} {artist} {relative}").to_ascii_lowercase();
            if !query.is_empty() && !haystack.contains(&query) {
                continue;
            }

            tracks.push(Track {
                id: relative,
                provider: Provider::Local,
                title,
                artist,
                album: None,
                duration_ms: 0,
                artwork_url: None,
                permalink_url: None,
                preview_url: None,
                streamable: true,
                explicit: false,
            });

            if tracks.len() >= limit {
                break;
            }
        }

        Ok(tracks)
    }

    pub async fn stream(&self, id: &str) -> Result<StreamInfo, AppError> {
        let _path = self.safe_path(id)?;
        let encoded = urlencoding::encode(id).into_owned();
        Ok(StreamInfo {
            provider: Provider::Local,
            track_id: id.to_string(),
            url: format!("/api/local-file/{encoded}"),
            kind: StreamKind::Progressive,
            expires_in_seconds: None,
            note: Some("Local audio file. You are responsible for usage rights.".to_string()),
        })
    }

    pub fn file_path(&self, id: &str) -> Result<PathBuf, AppError> {
        self.safe_path(id)
    }

    pub fn content_type(&self, path: &Path) -> &'static str {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            "flac" => "audio/flac",
            "ogg" => "audio/ogg",
            "opus" => "audio/opus",
            "m4a" | "aac" => "audio/aac",
            "mp4" => "audio/mp4",
            "webm" => "audio/webm",
            _ => "application/octet-stream",
        }
    }

    fn root_canonical(&self) -> Result<PathBuf, AppError> {
        if !self.root.exists() {
            return Err(AppError::Config(format!(
                "local music directory does not exist: {}",
                self.root.display()
            )));
        }
        Ok(self.root.canonicalize()?)
    }

    fn safe_path(&self, id: &str) -> Result<PathBuf, AppError> {
        let root = self.root_canonical()?;
        let id = id.trim().trim_start_matches('/');
        if id.is_empty() || id.contains("..") {
            return Err(AppError::NotFound(format!("local track {id}")));
        }

        let candidate = root.join(id);
        let canonical = candidate
            .canonicalize()
            .map_err(|_| AppError::NotFound(format!("local track {id}")))?;
        if !canonical.starts_with(&root) || !canonical.is_file() || !is_audio_file(&canonical) {
            return Err(AppError::NotFound(format!("local track {id}")));
        }
        Ok(canonical)
    }
}

fn collect_audio_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), AppError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_audio_files(&path, out)?;
        } else if path.is_file() && is_audio_file(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn relative_string(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}
