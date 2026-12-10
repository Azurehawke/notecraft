//! The Obsidian bridge's vault: the whole notebook in memory, with every change queued for the plugin.
//!
//! The store reads and writes synchronously, but the plugin answers asynchronously. So the plugin
//! loads the notebook into this vault when the page opens, reads and writes are answered here, and
//! each change waits in a queue that the plugin drains in the order it was made.

use std::collections::BTreeMap;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::fs::{Entry, Meta, ReadDir, Vault};

/// One change the plugin must make to the vault, in the order it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Put { path: PathBuf, bytes: Vec<u8> },
    Delete { path: PathBuf },
    MakeDir { path: PathBuf },
    RemoveDir { path: PathBuf },
}

#[derive(Clone, Debug)]
enum Node {
    File { bytes: Vec<u8>, modified: SystemTime },
    Dir,
}

const LOCK: &str = "bridge vault lock";

#[derive(Debug, Default)]
pub struct BridgeVault {
    nodes: Mutex<BTreeMap<PathBuf, Node>>,
    queue: Mutex<Vec<Change>>,
}

fn meta_of(node: &Node) -> Meta {
    match node {
        Node::File { bytes, modified } => {
            Meta { len: bytes.len() as u64, file: true, dir: false, symlink: false, modified: Some(*modified) }
        }
        Node::Dir => Meta { len: 0, file: false, dir: true, symlink: false, modified: Some(UNIX_EPOCH) },
    }
}

fn not_found(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("no such file or folder: {}", path.display()))
}

/// The folder above `path` exists (or `path` sits at the top level).
fn parent_is_dir(nodes: &BTreeMap<PathBuf, Node>, path: &Path) -> bool {
    match path.parent() {
        None => true,
        Some(p) if p.as_os_str().is_empty() => true,
        Some(p) => matches!(nodes.get(p), Some(Node::Dir)),
    }
}

impl BridgeVault {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a file the plugin read from the notebook, creating its folders. Nothing is queued:
    /// the plugin already has these bytes.
    pub fn load_file(&self, path: PathBuf, bytes: Vec<u8>) {
        let mut nodes = self.nodes.lock().expect(LOCK);
        let mut ancestor = path.parent().map(Path::to_path_buf);
        while let Some(dir) = ancestor {
            if dir.as_os_str().is_empty() {
                break;
            }
            nodes.entry(dir.clone()).or_insert(Node::Dir);
            ancestor = dir.parent().map(Path::to_path_buf);
        }
        nodes.insert(path, Node::File { bytes, modified: SystemTime::now() });
    }

    /// Takes every queued change, oldest first, leaving the queue empty.
    pub fn take_changes(&self) -> Vec<Change> {
        std::mem::take(&mut *self.queue.lock().expect(LOCK))
    }

    fn queue(&self, changes: impl IntoIterator<Item = Change>) {
        self.queue.lock().expect(LOCK).extend(changes);
    }
}

impl Vault for BridgeVault {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.nodes.lock().expect(LOCK).get(path) {
            Some(Node::File { bytes, .. }) => Ok(bytes.clone()),
            Some(Node::Dir) => Err(io::Error::new(io::ErrorKind::IsADirectory, "is a folder")),
            None => Err(not_found(path)),
        }
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        String::from_utf8(self.read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    fn read_prefix(&self, path: &Path, want: usize) -> io::Result<Vec<u8>> {
        let mut bytes = self.read(path)?;
        bytes.truncate(want);
        Ok(bytes)
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        {
            let mut nodes = self.nodes.lock().expect(LOCK);
            if !parent_is_dir(&nodes, path) {
                return Err(not_found(path.parent().unwrap_or(path)));
            }
            if matches!(nodes.get(path), Some(Node::Dir)) {
                return Err(io::Error::new(io::ErrorKind::IsADirectory, "is a folder"));
            }
            nodes.insert(path.to_path_buf(), Node::File { bytes: bytes.to_vec(), modified: SystemTime::now() });
        }
        self.queue([Change::Put { path: path.to_path_buf(), bytes: bytes.to_vec() }]);
        Ok(())
    }

    fn create_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        if self.nodes.lock().expect(LOCK).contains_key(path) {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "already exists"));
        }
        self.write(path, bytes)
    }

    fn metadata(&self, path: &Path) -> io::Result<Meta> {
        self.nodes.lock().expect(LOCK).get(path).map(meta_of).ok_or_else(|| not_found(path))
    }

    fn symlink_metadata(&self, path: &Path) -> io::Result<Meta> {
        self.metadata(path)
    }

    fn read_dir(&self, path: &Path) -> io::Result<ReadDir> {
        let nodes = self.nodes.lock().expect(LOCK);
        match nodes.get(path) {
            Some(Node::Dir) => {}
            Some(_) => return Err(io::Error::new(io::ErrorKind::NotADirectory, "not a folder")),
            None => return Err(not_found(path)),
        }
        let entries: Vec<io::Result<Entry>> = nodes
            .iter()
            .filter(|(child, _)| child.parent() == Some(path))
            .map(|(child, node)| Ok(Entry::new(child.clone(), meta_of(node))))
            .collect();
        Ok(entries.into_iter())
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        {
            let mut nodes = self.nodes.lock().expect(LOCK);
            if nodes.contains_key(path) {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "already exists"));
            }
            if !parent_is_dir(&nodes, path) {
                return Err(not_found(path.parent().unwrap_or(path)));
            }
            nodes.insert(path.to_path_buf(), Node::Dir);
        }
        self.queue([Change::MakeDir { path: path.to_path_buf() }]);
        Ok(())
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        let mut made = Vec::new();
        {
            let mut nodes = self.nodes.lock().expect(LOCK);
            let mut acc = PathBuf::new();
            for part in path.components() {
                acc.push(part);
                match nodes.get(&acc) {
                    Some(Node::File { .. }) => {
                        return Err(io::Error::new(io::ErrorKind::NotADirectory, "a file is in the way"));
                    }
                    Some(Node::Dir) => {}
                    None => {
                        nodes.insert(acc.clone(), Node::Dir);
                        made.push(Change::MakeDir { path: acc.clone() });
                    }
                }
            }
        }
        self.queue(made);
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        {
            let mut nodes = self.nodes.lock().expect(LOCK);
            match nodes.get(path) {
                Some(Node::File { .. }) => {
                    nodes.remove(path);
                }
                Some(Node::Dir) => return Err(io::Error::new(io::ErrorKind::IsADirectory, "is a folder")),
                None => return Err(not_found(path)),
            }
        }
        self.queue([Change::Delete { path: path.to_path_buf() }]);
        Ok(())
    }

    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        let mut changes = Vec::new();
        {
            let mut nodes = self.nodes.lock().expect(LOCK);
            if !matches!(nodes.get(path), Some(Node::Dir)) {
                return Err(not_found(path));
            }
            let doomed: Vec<PathBuf> = nodes.keys().filter(|k| k.starts_with(path)).cloned().collect();
            // Children first, so the plugin never removes a folder that still holds something.
            for key in doomed.iter().rev() {
                let node = nodes.remove(key).expect("listed above");
                changes.push(match node {
                    Node::Dir => Change::RemoveDir { path: key.clone() },
                    Node::File { .. } => Change::Delete { path: key.clone() },
                });
            }
        }
        self.queue(changes);
        Ok(())
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        {
            let mut nodes = self.nodes.lock().expect(LOCK);
            if !matches!(nodes.get(path), Some(Node::Dir)) {
                return Err(not_found(path));
            }
            if nodes.keys().any(|k| k.parent() == Some(path)) {
                return Err(io::Error::new(io::ErrorKind::DirectoryNotEmpty, "folder is not empty"));
            }
            nodes.remove(path);
        }
        self.queue([Change::RemoveDir { path: path.to_path_buf() }]);
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let mut changes = Vec::new();
        {
            let mut nodes = self.nodes.lock().expect(LOCK);
            if !nodes.contains_key(from) {
                return Err(not_found(from));
            }
            if !parent_is_dir(&nodes, to) {
                return Err(not_found(to.parent().unwrap_or(to)));
            }
            if matches!(nodes.get(to), Some(Node::Dir)) {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "destination is a folder"));
            }
            let keys: Vec<PathBuf> = nodes.keys().filter(|k| k.starts_with(from)).cloned().collect();
            let mut moved = Vec::new();
            for old in &keys {
                let rest = old.strip_prefix(from).expect("filtered by prefix");
                let new = if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) };
                let node = nodes.remove(old).expect("listed above");
                moved.push((old.clone(), new.clone(), node.clone()));
                nodes.insert(new, node);
            }
            // Folders appear first, then files are written, then the old files and folders go.
            for (_, new, node) in &moved {
                if matches!(node, Node::Dir) {
                    changes.push(Change::MakeDir { path: new.clone() });
                }
            }
            for (_, new, node) in &moved {
                if let Node::File { bytes, .. } = node {
                    changes.push(Change::Put { path: new.clone(), bytes: bytes.clone() });
                }
            }
            for (old, _, node) in moved.iter().rev() {
                changes.push(match node {
                    Node::File { .. } => Change::Delete { path: old.clone() },
                    Node::Dir => Change::RemoveDir { path: old.clone() },
                });
            }
        }
        self.queue(changes);
        Ok(())
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<u64> {
        let bytes = self.read(from)?;
        let len = bytes.len() as u64;
        self.write(to, &bytes)?;
        Ok(len)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        if self.nodes.lock().expect(LOCK).contains_key(path) {
            Ok(path.to_path_buf())
        } else {
            Err(not_found(path))
        }
    }

    fn read_link(&self, _path: &Path) -> io::Result<PathBuf> {
        Err(io::Error::new(io::ErrorKind::InvalidInput, "not a link"))
    }

    fn open_read(&self, path: &Path) -> io::Result<Box<dyn Read + Send>> {
        Ok(Box::new(Cursor::new(self.read(path)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notebook() -> BridgeVault {
        let v = BridgeVault::new();
        v.load_file(PathBuf::from("NoteCraft/book/page/index.html"), b"<p>hi</p>".to_vec());
        v
    }

    #[test]
    fn loaded_files_read_back_and_folders_exist() {
        let v = notebook();
        assert_eq!(v.read(Path::new("NoteCraft/book/page/index.html")).unwrap(), b"<p>hi</p>");
        assert!(v.metadata(Path::new("NoteCraft/book")).unwrap().is_dir());
        let names: Vec<String> = v
            .read_dir(Path::new("NoteCraft/book"))
            .unwrap()
            .map(|e| e.unwrap().path().display().to_string())
            .collect();
        assert_eq!(names, vec!["NoteCraft/book/page"]);
        assert!(v.take_changes().is_empty(), "loading must not queue changes");
    }

    #[test]
    fn writes_are_visible_at_once_and_queued_in_order() {
        let v = notebook();
        v.write(Path::new("NoteCraft/book/page/index.html"), b"<p>new</p>").unwrap();
        assert_eq!(v.read_to_string(Path::new("NoteCraft/book/page/index.html")).unwrap(), "<p>new</p>");
        v.create_dir(Path::new("NoteCraft/book/next")).unwrap();
        assert_eq!(
            v.take_changes(),
            vec![
                Change::Put { path: "NoteCraft/book/page/index.html".into(), bytes: b"<p>new</p>".to_vec() },
                Change::MakeDir { path: "NoteCraft/book/next".into() },
            ]
        );
        assert!(v.take_changes().is_empty());
    }

    #[test]
    fn writes_need_their_folder_and_create_new_refuses_existing() {
        let v = notebook();
        assert_eq!(v.write(Path::new("NoteCraft/missing/x.html"), b"x").unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(
            v.create_new(Path::new("NoteCraft/book/page/index.html"), b"x").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
    }

    #[test]
    fn removing_a_folder_queues_its_contents_first() {
        let v = notebook();
        v.remove_dir_all(Path::new("NoteCraft/book")).unwrap();
        assert!(v.metadata(Path::new("NoteCraft/book")).is_err());
        assert_eq!(
            v.take_changes(),
            vec![
                Change::Delete { path: "NoteCraft/book/page/index.html".into() },
                Change::RemoveDir { path: "NoteCraft/book/page".into() },
                Change::RemoveDir { path: "NoteCraft/book".into() },
            ]
        );
    }

    #[test]
    fn renaming_moves_the_subtree_and_queues_the_moves() {
        let v = notebook();
        v.rename(Path::new("NoteCraft/book"), Path::new("NoteCraft/renamed")).unwrap();
        assert_eq!(v.read(Path::new("NoteCraft/renamed/page/index.html")).unwrap(), b"<p>hi</p>");
        assert!(v.read(Path::new("NoteCraft/book/page/index.html")).is_err());
        assert_eq!(
            v.take_changes(),
            vec![
                Change::MakeDir { path: "NoteCraft/renamed".into() },
                Change::MakeDir { path: "NoteCraft/renamed/page".into() },
                Change::Put { path: "NoteCraft/renamed/page/index.html".into(), bytes: b"<p>hi</p>".to_vec() },
                Change::Delete { path: "NoteCraft/book/page/index.html".into() },
                Change::RemoveDir { path: "NoteCraft/book/page".into() },
                Change::RemoveDir { path: "NoteCraft/book".into() },
            ]
        );
    }

    #[test]
    fn a_folder_with_contents_cannot_be_removed_alone() {
        let v = notebook();
        assert_eq!(
            v.remove_dir(Path::new("NoteCraft/book")).unwrap_err().kind(),
            io::ErrorKind::DirectoryNotEmpty
        );
    }
}
