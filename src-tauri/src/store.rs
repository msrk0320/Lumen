//! JSON persistence under the data folder: settings, projects, conversations and a metadata index.
//!
//! Layout: `settings.json`, `projects.json`, `index.json` and `conversations/<id>.json`.
//! Every write goes to `<file>.tmp` first and is renamed over the target, so a crash never leaves a
//! half-written file behind.
use crate::model::{ConvMeta, Conversation, Message, ModelInfo, Project, SearchHit, Settings, Step};
use anyhow::{Context, Result, anyhow, bail};
use serde::de::DeserializeOwned;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

const CONVERSATIONS_DIR: &str = "conversations";
const SETTINGS_FILE: &str = "settings.json";
const PROJECTS_FILE: &str = "projects.json";
const MODELS_FILE: &str = "models.json";
const INDEX_FILE: &str = "index.json";
const SNIPPET_CHARS: usize = 120;
const RENAME_ATTEMPTS: u32 = 5;

pub struct Store {
    dir: PathBuf,
    inner: Mutex<Inner>,
}

struct Inner {
    settings: Settings,
    projects: Vec<Project>,
    models: Vec<ModelInfo>,
    index: Vec<ConvMeta>,
    /// Searchable text per conversation: filled by the first search, kept current by every save.
    texts: HashMap<String, Arc<SearchText>>,
}

#[derive(Default)]
struct SearchText {
    /// User text and assistant text steps, one per line.
    text: String,
    /// `text` lower-cased one char at a time, so char positions line up with `text`.
    folded: String,
}

impl SearchText {
    fn new(c: &Conversation) -> Self {
        let mut text = String::new();
        let mut push = |s: &str| {
            if !s.is_empty() {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(s);
            }
        };
        for message in &c.messages {
            match message {
                Message::User(m) => push(&m.text),
                Message::Assistant(m) => {
                    for step in &m.steps {
                        if let Step::Text { text } = step {
                            push(text);
                        }
                    }
                }
            }
        }
        SearchText {
            folded: fold(&text),
            text,
        }
    }
}

impl Store {
    /// Opens (and creates, if needed) the data folder, then loads settings, projects and the index.
    pub fn open(dir: PathBuf) -> Result<Store> {
        let conversations = dir.join(CONVERSATIONS_DIR);
        fs::create_dir_all(&conversations)
            .with_context(|| format!("creating {}", conversations.display()))?;
        let mut settings: Settings = load_or_backup(&dir.join(SETTINGS_FILE));
        crate::providers::migrate_settings(&mut settings);
        let inner = Inner {
            settings,
            projects: load_or_backup(&dir.join(PROJECTS_FILE)),
            models: load_or_backup(&dir.join(MODELS_FILE)),
            index: load_index(&dir),
            texts: HashMap::new(),
        };
        Ok(Store {
            dir,
            inner: Mutex::new(inner),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Releases the in-memory full-text search cache (rebuilt lazily on the next search).
    pub fn clear_search_cache(&self) {
        let mut inner = self.lock();
        inner.texts.clear();
        inner.texts.shrink_to_fit();
    }

    // ---------- settings ----------

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    pub fn set_settings(&self, s: &Settings) -> Result<()> {
        let mut normalized = s.clone();
        crate::providers::migrate_settings(&mut normalized);
        crate::providers::sync_legacy_fields(&mut normalized);
        let bytes = serde_json::to_vec_pretty(&normalized).context("serialising settings")?;
        let mut inner = self.lock();
        write_atomic(&self.dir.join(SETTINGS_FILE), &bytes)?;
        inner.settings = normalized;
        Ok(())
    }

    // ---------- models catalog (models.json) ----------

    pub fn models(&self) -> Vec<ModelInfo> {
        self.lock().models.clone()
    }

    pub fn set_models(&self, models: &[ModelInfo]) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(models).context("serialising models")?;
        let mut inner = self.lock();
        write_atomic(&self.dir.join(MODELS_FILE), &bytes)?;
        inner.models = models.to_vec();
        Ok(())
    }

    // ---------- conversations ----------

    /// Pinned first, then most recently updated.
    pub fn list_conversations(&self) -> Vec<ConvMeta> {
        let mut list = self.lock().index.clone();
        list.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then(b.updated_at.cmp(&a.updated_at))
                .then_with(|| a.id.cmp(&b.id))
        });
        list
    }

    pub fn get_conversation(&self, id: &str) -> Result<Conversation> {
        check_id(id)?;
        read_conversation(&self.dir, id)
    }

    pub fn save_conversation(&self, c: &Conversation) -> Result<()> {
        check_id(&c.id)?;
        let bytes = serde_json::to_vec(c).context("serialising conversation")?;
        let text = Arc::new(SearchText::new(c));
        let mut inner = self.lock();
        write_atomic(&conversation_path(&self.dir, &c.id), &bytes)?;
        inner.texts.insert(c.id.clone(), text);
        let mut index = inner.index.clone();
        let meta = c.meta();
        match index.iter_mut().find(|m| m.id == c.id) {
            Some(slot) => *slot = meta,
            None => index.push(meta),
        }
        self.commit_index(&mut inner, index)
    }

    pub fn delete_conversation(&self, id: &str) -> Result<()> {
        check_id(id)?;
        let mut inner = self.lock();
        match fs::remove_file(conversation_path(&self.dir, id)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("deleting conversation {id}")),
        }
        inner.texts.remove(id);
        let mut index = inner.index.clone();
        index.retain(|m| m.id != id);
        self.commit_index(&mut inner, index)
    }

    /// Writes `index.json`, then makes `index` the in-memory index.
    fn commit_index(&self, inner: &mut Inner, index: Vec<ConvMeta>) -> Result<()> {
        write_atomic(&self.dir.join(INDEX_FILE), &serde_json::to_vec(&index)?)?;
        inner.index = index;
        Ok(())
    }

    // ---------- search ----------

    /// Case-insensitive search over titles, user text and assistant text. Title matches come first,
    /// then newer chats. The snippet is centred on the first match in the chat text (or is the
    /// start of the chat when only the title matched).
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let needle = fold(query.trim());
        if needle.is_empty() || limit == 0 {
            return Vec::new();
        }
        let rows = self.search_rows();

        struct Hit<'a> {
            meta: &'a ConvMeta,
            text: &'a SearchText,
            title: bool,
            at: Option<usize>,
        }
        let mut hits: Vec<Hit> = rows
            .iter()
            .filter_map(|(meta, text)| {
                let title = fold(&meta.title).contains(&needle);
                let at = text.folded.find(&needle);
                (title || at.is_some()).then_some(Hit {
                    meta,
                    text,
                    title,
                    at,
                })
            })
            .collect();
        hits.sort_by(|a, b| {
            b.title
                .cmp(&a.title)
                .then(b.meta.updated_at.cmp(&a.meta.updated_at))
        });
        hits.truncate(limit);

        let needle_chars = needle.chars().count();
        hits.into_iter()
            .map(|h| SearchHit {
                id: h.meta.id.clone(),
                title: h.meta.title.clone(),
                snippet: snippet(h.text, h.at, needle_chars),
                updated_at: h.meta.updated_at,
            })
            .collect()
    }

    /// Every conversation with its searchable text. Missing texts are read from disk without
    /// holding the lock; a conversation whose file cannot be read is still searchable by title.
    fn search_rows(&self) -> Vec<(ConvMeta, Arc<SearchText>)> {
        let (index, cached) = {
            let inner = self.lock();
            let cached: Vec<Option<Arc<SearchText>>> = inner
                .index
                .iter()
                .map(|m| inner.texts.get(&m.id).cloned())
                .collect();
            (inner.index.clone(), cached)
        };
        let mut rows = Vec::with_capacity(index.len());
        let mut fresh = Vec::new();
        for (meta, cached) in index.into_iter().zip(cached) {
            let text = match cached {
                Some(text) => text,
                None => match read_conversation(&self.dir, &meta.id) {
                    Ok(c) => {
                        let text = Arc::new(SearchText::new(&c));
                        fresh.push((meta.id.clone(), Arc::clone(&text)));
                        text
                    }
                    Err(_) => Arc::default(),
                },
            };
            rows.push((meta, text));
        }
        if !fresh.is_empty() {
            // `or_insert`: a save that raced with the disk read has already stored newer text.
            let mut inner = self.lock();
            for (id, text) in fresh {
                inner.texts.entry(id).or_insert(text);
            }
        }
        rows
    }

    // ---------- projects ----------

    /// Most recently updated first.
    pub fn list_projects(&self) -> Vec<Project> {
        let mut list = self.lock().projects.clone();
        list.sort_by_key(|p| Reverse(p.updated_at));
        list
    }

    pub fn save_project(&self, p: &Project) -> Result<()> {
        check_id(&p.id)?;
        let mut inner = self.lock();
        let mut projects = inner.projects.clone();
        match projects.iter_mut().find(|x| x.id == p.id) {
            Some(slot) => *slot = p.clone(),
            None => projects.push(p.clone()),
        }
        self.commit_projects(&mut inner, projects)
    }

    /// Deletes the project and detaches its conversations. Conversations that cannot be rewritten
    /// keep their (now dangling) project id and are reported in the error.
    pub fn delete_project(&self, id: &str) -> Result<()> {
        check_id(id)?;
        let mut inner = self.lock();
        let projects: Vec<Project> = inner
            .projects
            .iter()
            .filter(|p| p.id != id)
            .cloned()
            .collect();
        self.commit_projects(&mut inner, projects)?;

        let mut index = inner.index.clone();
        let mut failures: Vec<anyhow::Error> = Vec::new();
        for meta in index
            .iter_mut()
            .filter(|m| m.project_id.as_deref() == Some(id))
        {
            match self.detach_project(&meta.id) {
                Ok(()) => meta.project_id = None,
                Err(e) => failures.push(e),
            }
        }
        self.commit_index(&mut inner, index)?;
        match failures.first() {
            None => Ok(()),
            Some(first) => bail!(
                "project deleted, but {} conversation(s) could not be detached: {first:#}",
                failures.len()
            ),
        }
    }

    fn commit_projects(&self, inner: &mut Inner, projects: Vec<Project>) -> Result<()> {
        write_atomic(
            &self.dir.join(PROJECTS_FILE),
            &serde_json::to_vec(&projects)?,
        )?;
        inner.projects = projects;
        Ok(())
    }

    fn detach_project(&self, conversation_id: &str) -> Result<()> {
        let mut c = read_conversation(&self.dir, conversation_id)?;
        c.project_id = None;
        write_atomic(
            &conversation_path(&self.dir, conversation_id),
            &serde_json::to_vec(&c)?,
        )
    }
}

// ---------- helpers ----------

fn check_id(id: &str) -> Result<()> {
    let valid = (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if valid {
        Ok(())
    } else {
        bail!("invalid id: expected 1-64 characters from A-Z a-z 0-9 - _")
    }
}

fn conversation_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(CONVERSATIONS_DIR).join(format!("{id}.json"))
}

fn read_conversation(dir: &Path, id: &str) -> Result<Conversation> {
    let bytes = match fs::read(conversation_path(dir, id)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => bail!("conversation {id} not found"),
        Err(e) => return Err(anyhow!(e).context(format!("reading conversation {id}"))),
    };
    serde_json::from_slice(&bytes).with_context(|| format!("parsing conversation {id}"))
}

/// Missing file: the default. Unparseable file: the default, with the bad file kept as `<name>.bak`.
fn load_or_backup<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(bytes) = fs::read(path) else {
        return T::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        let mut backup = path.as_os_str().to_owned();
        backup.push(".bak");
        // A failed backup only costs the user the chance to inspect the bad file.
        let _ = fs::rename(path, PathBuf::from(backup));
        T::default()
    })
}

/// Ids of the conversation files on disk (files that are not `<valid id>.json` are ignored).
fn conversation_ids(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir.join(CONVERSATIONS_DIR)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let id = name.strip_suffix(".json")?;
            check_id(id).is_ok().then(|| id.to_owned())
        })
        .collect()
}

/// The stored index when it is readable and lists exactly the conversation files on disk;
/// otherwise an index rebuilt from the files (unreadable files are skipped).
fn load_index(dir: &Path) -> Vec<ConvMeta> {
    let on_disk = conversation_ids(dir);
    let stored: Option<Vec<ConvMeta>> = fs::read(dir.join(INDEX_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if let Some(index) = stored {
        let listed: HashSet<&str> = index.iter().map(|m| m.id.as_str()).collect();
        let wanted: HashSet<&str> = on_disk.iter().map(String::as_str).collect();
        if listed.len() == index.len() && listed == wanted {
            return index;
        }
    }
    let index: Vec<ConvMeta> = on_disk
        .iter()
        .filter_map(|id| {
            let mut meta = read_conversation(dir, id).ok()?.meta();
            meta.id.clone_from(id);
            Some(meta)
        })
        .collect();
    // The index is a cache of the files; if it cannot be saved now the next save writes it again.
    if let Ok(bytes) = serde_json::to_vec(&index) {
        let _ = write_atomic(&dir.join(INDEX_FILE), &bytes);
    }
    index
}

/// Writes `<path>.tmp`, flushes it to disk, then renames it over `path`.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let result = write_synced(&tmp, bytes).and_then(|()| rename_with_retry(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.with_context(|| format!("writing {}", path.display()))
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// On Windows an antivirus scan or the search indexer can hold the target for a few milliseconds.
fn rename_with_retry(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 1;
    loop {
        match fs::rename(from, to) {
            Err(_) if attempt < RENAME_ATTEMPTS => {
                attempt += 1;
                thread::sleep(Duration::from_millis(20));
            }
            result => return result,
        }
    }
}

/// Lower-cases one char at a time (keeping the first char of any multi-char lowercase form), so the
/// folded text has the same number of chars as the original.
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// About `SNIPPET_CHARS` characters of the chat text centred on the match at byte offset `at` of the
/// folded text (the start of the text when there is no match), on one line.
fn snippet(t: &SearchText, at: Option<usize>, needle_chars: usize) -> String {
    let total = t.text.chars().count();
    let start = at
        .map_or(0, |byte| {
            t.folded[..byte].chars().count() + needle_chars / 2
        })
        .saturating_sub(SNIPPET_CHARS / 2)
        .min(total.saturating_sub(SNIPPET_CHARS));
    let window: String = t.text.chars().skip(start).take(SNIPPET_CHARS).collect();
    let mut out = window.split_whitespace().collect::<Vec<_>>().join(" ");
    if start > 0 {
        out.insert(0, '…');
    }
    if start + SNIPPET_CHARS < total {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AssistantMsg, UserMsg};
    use tempfile::TempDir;

    fn chat(id: &str, title: &str, updated_at: i64, turns: &[(&str, &str)]) -> Conversation {
        let mut messages = Vec::new();
        for (user, assistant) in turns {
            messages.push(Message::User(UserMsg {
                id: crate::model::new_id(),
                text: (*user).into(),
                ..Default::default()
            }));
            messages.push(Message::Assistant(AssistantMsg {
                id: crate::model::new_id(),
                steps: vec![
                    Step::Thinking {
                        text: "secret reasoning".into(),
                        ms: 5,
                    },
                    Step::Text {
                        text: (*assistant).into(),
                    },
                ],
                ..Default::default()
            }));
        }
        Conversation {
            id: id.into(),
            title: title.into(),
            created_at: updated_at,
            updated_at,
            messages,
            ..Default::default()
        }
    }

    fn open(dir: &TempDir) -> Store {
        Store::open(dir.path().to_path_buf()).unwrap()
    }

    fn json_of<T: serde::Serialize>(v: &T) -> serde_json::Value {
        serde_json::to_value(v).unwrap()
    }

    fn ids(list: &[ConvMeta]) -> Vec<&str> {
        list.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn store_is_shareable_across_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Store>();
    }

    #[test]
    fn conversation_round_trip() {
        let dir = TempDir::new().unwrap();
        let store = open(&dir);
        let c = chat(
            "abc",
            "Hello",
            10,
            &[("hi", "hello there"), ("more", "sure")],
        );
        store.save_conversation(&c).unwrap();

        assert_eq!(
            json_of(&store.get_conversation("abc").unwrap()),
            json_of(&c)
        );
        let list = store.list_conversations();
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].title.as_str(), list[0].message_count),
            ("Hello", 4)
        );

        // A second open sees the same data.
        let again = open(&dir);
        assert_eq!(ids(&again.list_conversations()), ["abc"]);
        assert_eq!(
            json_of(&again.get_conversation("abc").unwrap()),
            json_of(&c)
        );

        assert!(
            store
                .get_conversation("missing")
                .unwrap_err()
                .to_string()
                .contains("not found")
        );
    }

    #[test]
    fn list_puts_pinned_first_then_newest() {
        let dir = TempDir::new().unwrap();
        let store = open(&dir);
        for (id, updated, pinned) in [
            ("old", 1, false),
            ("new", 3, false),
            ("mid_pin", 2, true),
            ("old_pin", 0, true),
        ] {
            let mut c = chat(id, id, updated, &[]);
            c.pinned = pinned;
            store.save_conversation(&c).unwrap();
        }
        assert_eq!(
            ids(&store.list_conversations()),
            ["mid_pin", "old_pin", "new", "old"]
        );

        // Updating an existing chat replaces its entry instead of adding one.
        store
            .save_conversation(&chat("old", "renamed", 9, &[]))
            .unwrap();
        let list = store.list_conversations();
        assert_eq!(list.len(), 4);
        assert_eq!(list[2].title, "renamed");
    }

    #[test]
    fn save_is_atomic() {
        let dir = TempDir::new().unwrap();
        let store = open(&dir);
        store
            .save_conversation(&chat("c1", "first", 1, &[("a", "b")]))
            .unwrap();
        let file = conversation_path(dir.path(), "c1");
        let before = fs::read(&file).unwrap();

        // A leftover temp file from a crashed write does not get in the way and is replaced.
        fs::write(file.with_extension("json.tmp"), b"half a jso").unwrap();
        store
            .save_conversation(&chat("c1", "second", 2, &[("a", "b")]))
            .unwrap();
        assert_ne!(fs::read(&file).unwrap(), before);
        assert_eq!(store.get_conversation("c1").unwrap().title, "second");

        // A write that cannot even create its temp file leaves the old file untouched.
        let good = fs::read(&file).unwrap();
        let tmp = file.with_extension("json.tmp");
        fs::remove_file(&tmp).ok();
        fs::create_dir(&tmp).unwrap();
        assert!(
            store
                .save_conversation(&chat("c1", "third", 3, &[]))
                .is_err()
        );
        assert_eq!(fs::read(&file).unwrap(), good);
        assert_eq!(store.list_conversations()[0].title, "second");
        fs::remove_dir(&tmp).unwrap();

        let leftovers: Vec<_> = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn index_is_rebuilt_when_missing_unreadable_or_stale() {
        let dir = TempDir::new().unwrap();
        let store = open(&dir);
        for (id, t) in [("a", 1), ("b", 2), ("c", 3)] {
            store
                .save_conversation(&chat(id, id, t, &[("x", "y")]))
                .unwrap();
        }
        let index_file = dir.path().join(INDEX_FILE);
        let expected = ["c", "b", "a"];

        fs::remove_file(&index_file).unwrap();
        assert_eq!(ids(&open(&dir).list_conversations()), expected);
        assert!(index_file.exists(), "rebuilt index is written back");

        fs::write(&index_file, b"{ not json").unwrap();
        assert_eq!(ids(&open(&dir).list_conversations()), expected);

        // A conversation file that appeared without an index update (crash after the file write).
        fs::copy(
            conversation_path(dir.path(), "a"),
            conversation_path(dir.path(), "d"),
        )
        .unwrap();
        assert_eq!(open(&dir).list_conversations().len(), 4);

        // An unreadable conversation file is skipped, not fatal; stray files are ignored.
        fs::write(conversation_path(dir.path(), "bad"), b"garbage").unwrap();
        fs::write(dir.path().join(CONVERSATIONS_DIR).join("notes.txt"), b"x").unwrap();
        fs::write(dir.path().join(CONVERSATIONS_DIR).join("c.json.tmp"), b"x").unwrap();
        let rebuilt = open(&dir).list_conversations();
        assert_eq!(rebuilt.len(), 4);
        assert!(!ids(&rebuilt).contains(&"bad"));
    }

    #[test]
    fn search_ranks_titles_first_then_recency_and_centres_snippets() {
        let dir = TempDir::new().unwrap();
        let store = open(&dir);
        let filler = "lorem ipsum dolor sit amet ".repeat(20);
        let deep = format!("{filler}the Painter bake failed on seam {filler}");
        store
            .save_conversation(&chat(
                "body_old",
                "Chat one",
                1,
                &[("how do I bake", &deep)],
            ))
            .unwrap();
        store
            .save_conversation(&chat(
                "body_new",
                "Chat two",
                5,
                &[("Painter question", "short answer")],
            ))
            .unwrap();
        store
            .save_conversation(&chat(
                "title_old",
                "Painter notes",
                2,
                &[("unrelated", "text")],
            ))
            .unwrap();
        store
            .save_conversation(&chat(
                "title_new",
                "painter setup",
                3,
                &[("unrelated", "text")],
            ))
            .unwrap();
        store
            .save_conversation(&chat("none", "Other", 9, &[("hello", "world")]))
            .unwrap();

        let hits = store.search("  PAINTER ", 10);
        let order: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(order, ["title_new", "title_old", "body_new", "body_old"]);

        let deep_hit = &hits[3];
        assert!(
            deep_hit.snippet.contains("Painter bake failed"),
            "{}",
            deep_hit.snippet
        );
        assert!(deep_hit.snippet.starts_with('…') && deep_hit.snippet.ends_with('…'));
        assert!(deep_hit.snippet.chars().count() <= SNIPPET_CHARS + 2);
        assert_eq!(hits[2].snippet, "Painter question short answer");
        // Title-only hit: the snippet is the start of the chat.
        assert_eq!(hits[0].snippet, "unrelated text");
        assert_eq!(hits[1].updated_at, 2);

        assert_eq!(store.search("painter", 2).len(), 2);
        assert!(store.search("   ", 10).is_empty());
        assert!(store.search("painter", 0).is_empty());
        assert!(store.search("zzzz", 10).is_empty());
        // Reasoning text is not searchable; assistant text is; user text is.
        assert!(store.search("secret reasoning", 10).is_empty());
        assert_eq!(store.search("short answer", 10).len(), 1);
    }

    #[test]
    fn search_matches_unicode_case_insensitively() {
        let dir = TempDir::new().unwrap();
        let store = open(&dir);
        store
            .save_conversation(&chat("u", "Café", 1, &[("Ünïcode ÉCLAIR", "ok")]))
            .unwrap();
        let hits = store.search("éclair", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].snippet, "Ünïcode ÉCLAIR ok");
        assert_eq!(store.search("CAFÉ", 5).len(), 1);
    }

    #[test]
    fn search_cache_follows_saves_and_deletes() {
        let dir = TempDir::new().unwrap();
        // Texts are read from disk by the first search after opening.
        {
            let store = open(&dir);
            store
                .save_conversation(&chat("a", "t", 1, &[("alpha", "x")]))
                .unwrap();
        }
        let store = open(&dir);
        assert_eq!(store.search("alpha", 5).len(), 1);
        // Same updated_at, new content: the save refreshes the cached text.
        store
            .save_conversation(&chat("a", "t", 1, &[("beta", "x")]))
            .unwrap();
        assert!(store.search("alpha", 5).is_empty());
        assert_eq!(store.search("beta", 5).len(), 1);
        store.delete_conversation("a").unwrap();
        assert!(store.search("beta", 5).is_empty());
        assert!(store.list_conversations().is_empty());
        store.delete_conversation("a").unwrap();
    }

    #[test]
    fn unreadable_conversation_is_still_found_by_title() {
        let dir = TempDir::new().unwrap();
        let store = open(&dir);
        store
            .save_conversation(&chat("a", "Findable title", 1, &[("x", "y")]))
            .unwrap();
        fs::write(conversation_path(dir.path(), "a"), b"garbage").unwrap();
        // A fresh store has no cached text, so the search has to read the broken file.
        let store = open(&dir);
        let hits = store.search("findable", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].snippet, "");
    }

    #[test]
    fn bad_ids_are_rejected_everywhere() {
        let dir = TempDir::new().unwrap();
        let store = open(&dir);
        let long = "x".repeat(65);
        for bad in [
            "",
            "..",
            "../x",
            "a/b",
            "a\\b",
            "a.b",
            "a b",
            "é",
            "con:",
            long.as_str(),
        ] {
            assert!(store.get_conversation(bad).is_err(), "{bad:?}");
            assert!(store.delete_conversation(bad).is_err(), "{bad:?}");
            assert!(
                store.save_conversation(&chat(bad, "t", 1, &[])).is_err(),
                "{bad:?}"
            );
            assert!(store.delete_project(bad).is_err(), "{bad:?}");
            let project = Project {
                id: bad.into(),
                ..Default::default()
            };
            assert!(store.save_project(&project).is_err(), "{bad:?}");
        }
        assert!(store.list_conversations().is_empty() && store.list_projects().is_empty());
        assert!(
            fs::read_dir(dir.path().join(CONVERSATIONS_DIR))
                .unwrap()
                .next()
                .is_none()
        );

        let longest = "A-b_9".repeat(12) + "wxyz";
        assert_eq!(longest.len(), 64);
        for good in ["a", "A-b_9", longest.as_str()] {
            store.save_conversation(&chat(good, "t", 1, &[])).unwrap();
            store.get_conversation(good).unwrap();
        }
    }

    #[test]
    fn settings_default_persist_and_survive_corruption() {
        let dir = TempDir::new().unwrap();
        let file = dir.path().join(SETTINGS_FILE);
        assert_eq!(
            json_of(&open(&dir).settings()),
            json_of(&Settings::default())
        );

        let store = open(&dir);
        let s = Settings {
            user_name: "Sam".into(),
            idle_stop_minutes: 3,
            temperature: Some(0.5),
            ..Default::default()
        };
        store.set_settings(&s).unwrap();
        assert_eq!(json_of(&open(&dir).settings()), json_of(&s));

        // Partial file: missing fields take their defaults.
        fs::write(&file, br#"{"userName":"Kim"}"#).unwrap();
        let partial = open(&dir).settings();
        assert_eq!(partial.user_name, "Kim");
        assert_eq!(partial.font_size, Settings::default().font_size);

        // Corrupt file: defaults, and the bad file is kept as settings.json.bak.
        fs::write(&file, b"{ \"userName\": ").unwrap();
        let recovered = open(&dir);
        assert_eq!(
            json_of(&recovered.settings()),
            json_of(&Settings::default())
        );
        assert_eq!(
            fs::read(dir.path().join("settings.json.bak")).unwrap(),
            b"{ \"userName\": "
        );
        recovered.set_settings(&s).unwrap();
        assert_eq!(open(&dir).settings().user_name, "Sam");
    }

    #[test]
    fn legacy_settings_json_migrates_on_store_open() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path()).unwrap();
        fs::write(
            dir.path().join(SETTINGS_FILE),
            br#"{"backendMode":"external","apiBaseUrl":"http://127.0.0.1:11434","apiKey":"","defaultModel":"llama3.2"}"#,
        )
        .unwrap();
        let loaded = open(&dir).settings();
        assert_eq!(loaded.default_provider, "ollama");
        assert_eq!(loaded.providers.len(), 2);
        assert_eq!(loaded.providers[0].id, "local");
        assert_eq!(loaded.providers[1].id, "ollama");
        assert_eq!(loaded.providers[1].base_url, "http://127.0.0.1:11434");
        assert_eq!(loaded.providers[1].models[0].id, "llama3.2");
    }

    #[test]
    fn projects_save_list_and_delete_detaches_conversations() {
        let dir = TempDir::new().unwrap();
        let store = open(&dir);
        let project = |id: &str, updated_at: i64| Project {
            id: id.into(),
            name: id.into(),
            updated_at,
            ..Default::default()
        };
        store.save_project(&project("p1", 1)).unwrap();
        store.save_project(&project("p2", 2)).unwrap();
        let mut renamed = project("p1", 3);
        renamed.name = "renamed".into();
        store.save_project(&renamed).unwrap();
        let list = store.list_projects();
        assert_eq!(
            list.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["p1", "p2"]
        );
        assert_eq!(list[0].name, "renamed");
        assert_eq!(open(&dir).list_projects().len(), 2);

        for (id, project_id) in [
            ("in1", Some("p1")),
            ("in2", Some("p1")),
            ("other", Some("p2")),
            ("free", None),
        ] {
            let mut c = chat(id, id, 5, &[("x", "y")]);
            c.project_id = project_id.map(str::to_owned);
            store.save_conversation(&c).unwrap();
        }
        store.delete_project("p1").unwrap();

        assert_eq!(store.list_projects().len(), 1);
        for id in ["in1", "in2", "free"] {
            assert_eq!(store.get_conversation(id).unwrap().project_id, None, "{id}");
        }
        assert_eq!(
            store
                .get_conversation("other")
                .unwrap()
                .project_id
                .as_deref(),
            Some("p2")
        );
        let metas = store.list_conversations();
        assert!(
            metas
                .iter()
                .filter(|m| m.project_id.is_some())
                .all(|m| m.id == "other")
        );
        // The cleared links are on disk, not only in memory.
        let again = open(&dir);
        assert_eq!(
            again
                .list_conversations()
                .iter()
                .filter(|m| m.project_id.is_some())
                .count(),
            1
        );
        assert_eq!(again.list_projects().len(), 1);
    }

    #[test]
    fn corrupt_projects_file_is_backed_up() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path()).unwrap();
        fs::write(dir.path().join(PROJECTS_FILE), b"[{").unwrap();
        assert!(open(&dir).list_projects().is_empty());
        assert!(dir.path().join("projects.json.bak").exists());
    }

    #[test]
    fn concurrent_saves_all_land() {
        let dir = TempDir::new().unwrap();
        let store = Arc::new(open(&dir));
        let workers: Vec<_> = (0..8)
            .map(|t| {
                let store = Arc::clone(&store);
                thread::spawn(move || {
                    for n in 0..5 {
                        let id = format!("t{t}_{n}");
                        store
                            .save_conversation(&chat(
                                &id,
                                &id,
                                i64::from(t * 10 + n),
                                &[("q", "a")],
                            ))
                            .unwrap();
                        store.search("q", 3);
                    }
                })
            })
            .collect();
        for w in workers {
            w.join().unwrap();
        }
        assert_eq!(store.list_conversations().len(), 40);
        assert_eq!(open(&dir).list_conversations().len(), 40);
    }
}
