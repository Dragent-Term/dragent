//! What Dragent stored about projects and worktrees that no longer exist.
//!
//! Deleting one in Dragent clears its data straight away. This finds what is
//! left when a folder went some other way (deleted by hand or by git, or a
//! cleanup cut short): its code index, its workspace database and the
//! recordings of its ended terminals.
//!
//! Something goes only when its folder was deleted (not on an unplugged
//! drive), has been missing for [`gone::WAIT`], and nothing has it open.
//! Conversations and unsaved edits always stay.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use dragent_host::history::HistoryStore;
use dragent_paths::gone::{self, Missing};
use dragent_persistence::leftovers;

/// What one sweep cleared.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cleared {
    pub indexes: usize,
    pub workspaces: usize,
    pub recordings: usize,
}

/// Clear what is left in the data folder `home`. `remove_index` drops the
/// code index of a folder; the rest are parameters so the rules can be tested.
pub fn sweep(
    home: &Path,
    now: SystemTime,
    in_use: impl Fn(&Path) -> bool,
    mut remove_index: impl FnMut(&Path),
) -> Cleared {
    let mut indexes = leftovers::index_roots(&home.join("code_index"));
    indexes.retain(|root| gone::root_deleted(root));
    let mut data = leftovers::workspace_data(&home.join("workspaces"));
    data.retain(|root, _| gone::root_deleted(root));
    let histories = histories(home);
    let ran_in: Vec<PathBuf> = histories
        .iter()
        .flat_map(HistoryStore::list)
        .filter(|record| record.ended_at_unix_ms.is_some())
        .map(|record| PathBuf::from(record.cwd))
        .filter(|folder| gone::folder_deleted(folder))
        .collect();

    let missing: Vec<PathBuf> = indexes
        .iter()
        .chain(data.keys())
        .chain(&ran_in)
        .cloned()
        .collect();
    let mut ledger = Missing::load(home.join("cache").join("missing-folders.txt"));
    let due = match ledger.due(&missing, now) {
        Ok(due) => due,
        Err(error) => {
            log::warn!("[leftovers] couldn't record which folders are missing: {error}");
            return Cleared::default();
        }
    };

    let mut cleared = Cleared::default();
    for root in indexes.iter().filter(|root| due.contains(root)) {
        remove_index(root);
        cleared.indexes += 1;
    }
    for (_, folder) in data.iter().filter(|(root, _)| due.contains(root)) {
        if in_use(folder) {
            continue;
        }
        match dragent_paths::remove_data_dir(folder) {
            Ok(()) => cleared.workspaces += 1,
            Err(error) => log::warn!("[leftovers] couldn't remove {}: {error}", folder.display()),
        }
    }
    let due: Vec<PathBuf> = ran_in
        .into_iter()
        .filter(|folder| due.contains(folder))
        .collect();
    cleared.recordings = histories
        .iter()
        .map(|store| store.purge_ended_in(&due))
        .sum();
    cleared
}

/// The terminal recordings of every organisation, and those from before
/// organisations had folders of their own.
fn histories(home: &Path) -> Vec<HistoryStore> {
    let organisations = std::fs::read_dir(home.join("organisations"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path());
    std::iter::once(home.to_path_buf())
        .chain(organisations)
        .filter(|dir| dir.join("pty-history").is_dir())
        .filter_map(|dir| HistoryStore::open(&dir).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::connection::SimpleConnection;
    use diesel::Connection;
    use sha2::{Digest, Sha256};

    fn id(path: &Path, length: usize) -> String {
        hex::encode(Sha256::digest(path.to_string_lossy().as_bytes()))[..length].to_owned()
    }

    fn database(path: &Path, sql: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        diesel::sqlite::SqliteConnection::establish(&path.to_string_lossy())
            .unwrap()
            .batch_execute(sql)
            .unwrap();
    }

    /// Everything Dragent stores about `root`, in the data folder `home`.
    fn stored(home: &Path, root: &Path, name: &str) -> [PathBuf; 3] {
        let index = home.join("code_index").join(format!("{}.db", id(root, 16)));
        database(
            &index,
            &format!(
                "CREATE TABLE chunks (path TEXT); INSERT INTO chunks VALUES ('{}/a.rs');",
                root.display()
            ),
        );
        let data = home.join("workspaces").join(id(root, 24));
        database(
            &data.join("local.sqlite"),
            &format!(
                "CREATE TABLE workspace_projects (root TEXT);
                 CREATE TABLE agent_blocks (id INTEGER);
                 CREATE TABLE conversation_events (id INTEGER);
                 CREATE TABLE working_copies (id INTEGER);
                 INSERT INTO workspace_projects VALUES ('{}');",
                root.display()
            ),
        );
        let organisation = home.join("organisations").join("one");
        HistoryStore::open(&organisation).unwrap().write_meta(
            &dragent_host::protocol::HistoryRecord {
                session_id: name.into(),
                workspace_id: "w".into(),
                home_id: "h".into(),
                cols: 80,
                rows: 24,
                cwd: root.join("src").to_string_lossy().into_owned(),
                started_at_unix_ms: 1,
                ended_at_unix_ms: Some(2),
                exit_code: Some(0),
            },
        );
        [index, data, organisation.join("pty-history").join(name)]
    }

    #[test]
    fn a_deleted_worktrees_data_goes_after_a_week_and_the_rest_stays() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let home = base.join("data");
        let (kept, gone) = (base.join("kept"), base.join("gone"));
        for root in [&kept, &gone] {
            std::fs::create_dir_all(root.join("src")).unwrap();
        }
        let kept_data = stored(&home, &kept, "kept");
        let gone_data = stored(&home, &gone, "gone");
        let run = |after: std::time::Duration, busy: bool| {
            sweep(
                &home,
                SystemTime::UNIX_EPOCH + gone::WAIT + after,
                |_| busy,
                |root| {
                    std::fs::remove_file(
                        home.join("code_index").join(format!("{}.db", id(root, 16))),
                    )
                    .unwrap()
                },
            )
        };
        let day = std::time::Duration::from_secs(24 * 3600);
        assert_eq!(run(day * 0, false), Cleared::default());
        std::fs::remove_dir_all(&gone).unwrap();
        assert_eq!(run(day, false), Cleared::default(), "first found missing");
        assert_eq!(
            run(day * 7, false),
            Cleared::default(),
            "six days is not a week"
        );
        assert!(gone_data.iter().all(|path| path.exists()));
        let rest = run(day * 8, true);
        assert_eq!(
            rest,
            Cleared {
                indexes: 1,
                workspaces: 0,
                recordings: 1
            },
            "its database is open"
        );
        assert_eq!(
            run(day * 9, false),
            Cleared {
                workspaces: 1,
                ..Default::default()
            }
        );
        assert!(gone_data.iter().all(|path| !path.exists()));
        assert!(kept_data.iter().all(|path| path.exists()));
    }
}
