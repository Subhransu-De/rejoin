use std::path::{Path, PathBuf};

use anyhow::Result;
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;

use crate::model::{Agent, Session, SessionStatus};

use super::cache::SessionCache;
use super::common::{clean_text, head_values, message_text, tail_values};
use super::parallel_map;

pub fn scan(home: &Path, scope: Option<&Path>, cache: &SessionCache) -> Result<Vec<Session>> {
    if !home.join("chats").exists() {
        return Ok(Vec::new());
    }
    let normalized_scope = scope.map(super::normalize_path);
    let mut transcript_roots = None;
    let mut sessions = Vec::new();
    let metadata = parallel_map(
        named_files(&home.join("chats"), "meta.json", cache)?,
        |path| {
            let id = path
                .parent()
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned());
            let meta = std::fs::read(&path)
                .map_err(anyhow::Error::from)
                .and_then(|bytes| serde_json::from_slice::<CursorMeta>(&bytes).map_err(Into::into));
            (path, id, meta)
        },
    );
    for (path, id, meta) in metadata {
        let Some(id) = id else {
            continue;
        };
        let meta = match meta {
            Ok(meta) => meta,
            Err(error) => {
                cache.warn(format!("Cursor {}: {error}", path.display()));
                continue;
            }
        };
        if !meta.has_conversation {
            continue;
        }
        let cwd = cursor_workspace(&meta.cwd, home);
        if normalized_scope
            .as_ref()
            .is_some_and(|scope| scope != &super::normalize_path(&cwd))
        {
            continue;
        }
        let roots = transcript_roots.get_or_insert_with(|| {
            match find_transcript_roots(&home.join("projects")) {
                Ok(roots) => roots,
                Err(error) => {
                    cache.warn(format!("Cursor transcripts: {error}"));
                    Vec::new()
                }
            }
        });
        let transcript = resolve_transcript_in_roots(&path, &id, roots);
        let title = meta
            .title
            .filter(|title| !title.trim().is_empty())
            .or_else(|| first_user(&transcript).ok().flatten())
            .unwrap_or_else(|| "Untitled Cursor session".to_owned());
        sessions.push(Session {
            id,
            agent: Agent::Cursor,
            project: project_name(&cwd),
            repository: None,
            branch: None,
            cwd,
            title: clean_text(&title, 72),
            status: SessionStatus::Stale,
            last_activity: meta
                .updated_at_ms
                .and_then(|millis| Timestamp::from_millisecond(millis).ok())
                .unwrap_or_else(|| super::common::modified_time(&path)),
            transcript,
            preview: String::new(),
            archived: false,
            parse_error: None,
            preview_loaded: false,
        });
    }
    Ok(sessions)
}

pub(crate) fn load_preview(path: &Path) -> Result<String> {
    if path.file_name().is_some_and(|name| name == "meta.json") {
        return Ok(String::new());
    }
    Ok(tail_values(path)?
        .iter()
        .rev()
        .filter(|value| value.get("role").and_then(Value::as_str) == Some("assistant"))
        .find_map(|value| value.get("message").and_then(message_text))
        .map(|text| clean_text(&text, 320))
        .unwrap_or_default())
}

pub(crate) fn resolve_transcript(path: &Path, session_id: &str) -> Result<PathBuf> {
    if !path.file_name().is_some_and(|name| name == "meta.json") {
        return Ok(path.to_path_buf());
    }
    let Some(cursor_home) = path
        .ancestors()
        .find(|ancestor| ancestor.file_name().is_some_and(|name| name == "chats"))
        .and_then(Path::parent)
    else {
        return Ok(path.to_path_buf());
    };
    let roots = find_transcript_roots(&cursor_home.join("projects"))?;
    Ok(resolve_transcript_in_roots(path, session_id, &roots))
}

fn find_transcript_roots(projects: &Path) -> Result<Vec<PathBuf>> {
    if !projects.exists() {
        return Ok(Vec::new());
    }
    let mut roots = Vec::new();
    for entry in std::fs::read_dir(projects)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            roots.push(entry.path().join("agent-transcripts"));
        }
    }
    Ok(roots)
}

fn resolve_transcript_in_roots(path: &Path, session_id: &str, roots: &[PathBuf]) -> PathBuf {
    for root in roots {
        let candidate = root.join(session_id).join(format!("{session_id}.jsonl"));
        if candidate.is_file() {
            return candidate;
        }
    }
    path.to_path_buf()
}

fn first_user(path: &Path) -> Result<Option<String>> {
    if path.file_name().is_some_and(|name| name == "meta.json") {
        return Ok(None);
    }
    Ok(head_values(path)?
        .iter()
        .filter(|value| value.get("role").and_then(Value::as_str) == Some("user"))
        .filter_map(|value| value.get("message").and_then(message_text))
        .find_map(|text| super::common::prompt_text(&text))
        .map(|text| clean_text(&text, 72)))
}

fn named_files(root: &Path, name: &str, cache: &SessionCache) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if !root.exists() {
        return Ok(files);
    }
    visit_named(root, name, &mut files, cache)?;
    Ok(files)
}

fn visit_named(
    directory: &Path,
    name: &str,
    files: &mut Vec<PathBuf>,
    cache: &SessionCache,
) -> Result<()> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            cache.warn(format!("Cursor {}: {error}", directory.display()));
            return Ok(());
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                cache.warn(format!("Cursor: {error}"));
                continue;
            }
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(kind) => kind,
            Err(error) => {
                cache.warn(format!("Cursor {}: {error}", path.display()));
                continue;
            }
        };
        if file_type.is_dir() {
            visit_named(&path, name, files, cache)?;
        } else if file_type.is_file() && path.file_name().is_some_and(|file_name| file_name == name)
        {
            files.push(path);
        }
    }
    Ok(())
}

#[cfg(windows)]
fn wsl_to_windows(path: &str) -> PathBuf {
    let bytes = path.as_bytes();
    if bytes.len() >= 7
        && path.starts_with("/mnt/")
        && bytes[5].is_ascii_alphabetic()
        && bytes[6] == b'/'
    {
        let drive = (bytes[5] as char).to_ascii_uppercase();
        let rest = path[6..].replace('/', "\\");
        return PathBuf::from(format!("{drive}:{rest}"));
    }
    PathBuf::from(path)
}

fn project_name(cwd: &Path) -> String {
    cwd.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unknown".to_owned())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CursorMeta {
    #[serde(default)]
    has_conversation: bool,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    updated_at_ms: Option<i64>,
    cwd: String,
}

fn cursor_workspace(path: &str, home: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let mapped = wsl_to_windows(path);
        if !path.starts_with("/mnt/")
            && path.starts_with('/')
            && let Some((distro, _)) = super::wsl_path(home)
        {
            return PathBuf::from(format!(
                r"\\wsl.localhost\{distro}{}",
                path.replace('/', r"\")
            ));
        }
        mapped
    }
    #[cfg(not(windows))]
    {
        let _ = home;
        PathBuf::from(path)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    #[cfg(windows)]
    fn converts_wsl_workspace_path() {
        assert_eq!(
            wsl_to_windows("/mnt/x/workspace/project"),
            PathBuf::from(r"X:\workspace\project")
        );
    }

    #[test]
    fn resolves_transcript_lazily_from_cursor_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let metadata = directory
            .path()
            .join("chats")
            .join("workspace")
            .join("session-id")
            .join("meta.json");
        let transcript = directory
            .path()
            .join("projects")
            .join("project")
            .join("agent-transcripts")
            .join("session-id")
            .join("session-id.jsonl");
        fs::create_dir_all(metadata.parent().unwrap()).unwrap();
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        fs::write(&metadata, "{}").unwrap();
        fs::write(&transcript, "{}\n").unwrap();

        assert_eq!(
            resolve_transcript(&metadata, "session-id").unwrap(),
            transcript
        );
    }

    #[test]
    fn corrupt_metadata_does_not_hide_readable_sessions() {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("chats/good")).unwrap();
        fs::create_dir_all(directory.path().join("chats/bad")).unwrap();
        fs::write(
            directory.path().join("chats/good/meta.json"),
            r#"{"hasConversation":true,"title":"Synthetic task","cwd":"/synthetic"}"#,
        )
        .unwrap();
        fs::write(directory.path().join("chats/bad/meta.json"), "{").unwrap();
        let cache = SessionCache::test_cache();
        let sessions = scan(directory.path(), None, &cache).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].title, "Synthetic task");
        assert_eq!(cache.warnings().len(), 1);
    }

    #[test]
    #[cfg(not(windows))]
    fn linux_mount_paths_remain_linux_paths() {
        assert_eq!(
            cursor_workspace("/mnt/c/synthetic", Path::new("/home/synthetic/.cursor")),
            PathBuf::from("/mnt/c/synthetic")
        );
    }
}
