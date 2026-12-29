//! Which project or worktree Dragent's per-folder databases belong to, read
//! from the databases themselves: their file names are only hashes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use diesel::connection::SimpleConnection;
use diesel::sql_types::{BigInt, Text};
use diesel::sqlite::SqliteConnection;
use diesel::{Connection, QueryableByName, RunQueryDsl};
use sha2::{Digest, Sha256};

#[derive(QueryableByName)]
struct Words {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

/// Opened without creating or changing anything (a plain open would create a
/// missing file).
fn open(path: &Path) -> Result<SqliteConnection> {
    anyhow::ensure!(path.is_file(), "no database at {}", path.display());
    let mut conn = SqliteConnection::establish(&path.to_string_lossy())
        .with_context(|| format!("open {}", path.display()))?;
    conn.batch_execute("PRAGMA query_only = ON; PRAGMA busy_timeout = 2000;")?;
    Ok(conn)
}

fn hex(text: &Path, length: usize) -> String {
    let digest = Sha256::digest(text.to_string_lossy().as_bytes());
    let full: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    full[..length].to_owned()
}

/// The folder each code index in `dir` (`<home>/code_index`) was made from.
/// One whose folder can't be worked out is left out.
pub fn index_roots(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let id = path.file_name()?.to_str()?.strip_suffix(".db")?;
            if id.len() != 16 {
                return None;
            }
            let found: Vec<Words> = diesel::sql_query("SELECT path AS value FROM chunks LIMIT 1")
                .load(&mut open(&path).ok()?)
                .ok()?;
            let inside = PathBuf::from(&found.first()?.value);
            inside
                .ancestors()
                .find(|dir| hex(dir, 16) == id)
                .map(Path::to_path_buf)
        })
        .collect()
}

/// The data folders in `dir` (`<home>/workspaces`) whose project or worktree
/// is known, by that root. Folders holding conversations or unsaved edits are
/// left out: those are never cleared by themselves.
pub fn workspace_data(dir: &Path) -> BTreeMap<PathBuf, PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return BTreeMap::new();
    };
    entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let root = clearable_root(&entry.path()).ok()??;
            Some((root, entry.path()))
        })
        .collect()
}

/// The root `data` belongs to, when every database in it could be read and
/// none holds something a person would miss.
fn clearable_root(data: &Path) -> Result<Option<PathBuf>> {
    let id = data
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let mut root = None;
    for entry in std::fs::read_dir(data)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if name == "legacy-conflicts" {
            return Ok(None);
        }
        if !name.ends_with(".sqlite") {
            continue;
        }
        let mut conn = open(&path)?;
        for table in ["agent_blocks", "conversation_events", "working_copies"] {
            let count: Count = diesel::sql_query(format!("SELECT COUNT(*) AS value FROM {table}"))
                .get_result(&mut conn)?;
            if count.value > 0 {
                return Ok(None);
            }
        }
        let roots: Vec<Words> =
            diesel::sql_query("SELECT root AS value FROM workspace_projects").load(&mut conn)?;
        for Words { value } in roots {
            let resolved = dragent_paths::gone::resolved(Path::new(&value));
            if hex(&resolved, 24) == id {
                root = Some(resolved);
            } else if hex(Path::new(&value), 24) == id {
                root = Some(PathBuf::from(value));
            }
        }
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database(path: &Path, sql: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut conn = SqliteConnection::establish(&path.to_string_lossy()).unwrap();
        conn.batch_execute(sql).unwrap();
    }

    #[test]
    fn an_index_is_traced_to_the_folder_it_was_made_from() {
        let dir = tempfile::tempdir().unwrap();
        let chunks = "CREATE TABLE chunks (path TEXT NOT NULL);";
        let root = Path::new("/projects/my app");
        let named = |name: &str| dir.path().join(format!("{name}.db"));
        let insert = format!("{chunks} INSERT INTO chunks VALUES ('/projects/my app/src/a.rs');");
        database(&named(&hex(root, 16)), &insert);
        // Belongs to none of the folders its file is in; holds nothing; no index.
        database(&named(&hex(Path::new("/other"), 16)), &insert);
        database(&named(&hex(Path::new("/empty"), 16)), chunks);
        database(&named("embed-cache-0011223344556677"), &insert);
        std::fs::write(named("0123456789abcdef"), "not a database").unwrap();
        assert_eq!(index_roots(dir.path()), [root]);
    }

    #[test]
    fn data_with_conversations_unsaved_edits_or_no_known_folder_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let make = |project: &str, stored: &str, more: &str| {
            let root = home.join(project);
            let data = home.join("workspaces").join(hex(&root, 24));
            database(
                &data.join("local.sqlite"),
                &format!(
                    "CREATE TABLE workspace_projects (root TEXT);
                     CREATE TABLE agent_blocks (id INTEGER);
                     CREATE TABLE conversation_events (id INTEGER);
                     CREATE TABLE working_copies (id INTEGER);
                     INSERT INTO workspace_projects VALUES ('{}');
                     {more}",
                    home.join(stored).display()
                ),
            );
            (root, data)
        };
        let (plain, plain_data) = make("plain", "plain", "");
        make("talked", "talked", "INSERT INTO agent_blocks VALUES (1);");
        make(
            "spoken",
            "spoken",
            "INSERT INTO conversation_events VALUES (1);",
        );
        make("edited", "edited", "INSERT INTO working_copies VALUES (1);");
        make("unknown", "another", "");
        make("old", "old", "DROP TABLE conversation_events;");
        let (_, mixed) = make("mixed", "mixed", "");
        std::fs::write(mixed.join("other.sqlite"), "not a database").unwrap();
        let found = workspace_data(&home.join("workspaces"));
        assert_eq!(found.into_iter().collect::<Vec<_>>(), [(plain, plain_data)]);
    }
}
