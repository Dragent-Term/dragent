//! The open projects and workspaces, also kept beside the database: an agent
//! the database is closed to (it holds what was typed in terminals) still
//! finds its way with the `dragent` command.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use diesel::sqlite::SqliteConnection;
use serde::{Deserialize, Serialize};

use crate::types::SerializedWorkspace;

const FILE_NAME: &str = "open-workspaces.json";

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Listing {
    pub projects: Vec<PathBuf>,
    /// The sidebar's, then checkouts only the catalogue knows.
    pub workspaces: Vec<SerializedWorkspace>,
}

fn beside(database: &Path) -> PathBuf {
    database.with_file_name(FILE_NAME)
}

fn from_database(conn: &mut SqliteConnection) -> Result<Listing> {
    let session = crate::load_document_session(conn)?;
    let catalogue = crate::workspace_catalogue::load_local_workspaces(conn)?;
    let workspaces = session.workspaces.into_iter().chain(catalogue).collect();
    Ok(Listing { projects: session.open_project_roots, workspaces })
}

/// The current organisation's. Changes nothing.
pub fn open_workspaces() -> Result<Listing> {
    read(&crate::database_path()?)
}

fn read(database: &Path) -> Result<Listing> {
    if !database.exists() {
        return Ok(Listing::default());
    }
    // An open that is refused says so only as SQLite's "unable to open".
    let refused = std::fs::File::open(database).err();
    let Some(refused) = refused else {
        return from_database(&mut crate::establish_readonly(&database.to_path_buf())?);
    };
    let kept = std::fs::read(beside(database)).map_err(|_| refused).context("open the database")?;
    serde_json::from_slice(&kept).context("read the open workspaces")
}

/// Writes the list when it changed.
#[derive(Default)]
pub(crate) struct Keeper {
    last: Vec<u8>,
}

impl Keeper {
    pub fn keep(&mut self, conn: &mut SqliteConnection, database: &Path) {
        let written = from_database(conn).and_then(|listing| {
            let bytes = serde_json::to_vec(&listing)?;
            if bytes != self.last {
                let path = beside(database);
                let new = path.with_extension("new");
                std::fs::write(&new, &bytes)?;
                std::fs::rename(&new, &path)?;
                self.last = bytes;
            }
            Ok(())
        });
        if let Err(error) = written {
            log::warn!("couldn't keep the list of open workspaces: {error:#}");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn the_list_is_there_when_the_database_is_closed() {
        let folder = std::env::temp_dir().join(format!("dragent-listing-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(folder.join("shop/.git")).unwrap();
        let folder = folder.canonicalize().unwrap();
        let root = folder.join("shop");
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let database = folder.join("dragent.sqlite");
        assert!(read(&database).unwrap().workspaces.is_empty(), "nothing saved yet");
        let workspace = SerializedWorkspace {
            organisation_id: crate::current_org(),
            id: 1,
            root: root.clone(),
            title: "Shop".into(),
            tab_ids: vec![],
            active_tab_id: 0,
        };
        let writer = crate::start_writer(database.clone()).unwrap();
        writer.send(crate::types::ModelEvent::RecordLocalWorkspace(workspace));
        // The list is written after what was asked before the first.
        writer.flush();
        writer.flush();
        assert_eq!(read(&database).unwrap().workspaces[0].title, "Shop");
        std::fs::set_permissions(&database, std::fs::Permissions::from_mode(0o000)).unwrap();
        let kept = read(&database).unwrap();
        assert_eq!((kept.workspaces.len(), &kept.workspaces[0].root), (1, &root));
        std::fs::remove_file(folder.join(FILE_NAME)).unwrap();
        assert!(read(&database).is_err());
        let _ = std::fs::remove_dir_all(folder);
    }
}
