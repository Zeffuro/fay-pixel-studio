use super::{Target, View};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

const LIMIT: u64 = 1024 * 1024;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    ports: BTreeMap<u16, BTreeMap<String, BTreeMap<String, Target>>>,
}

impl Book {
    fn read(path: &Path) -> Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= LIMIT);
        let book: Self = serde_json::from_slice(&bytes)?;
        for (&port, collections) in &book.ports {
            ensure!(port != 0);
            for (name, links) in collections {
                ensure!((1..=1024).contains(&name.len()));
                ensure!(links.keys().all(|id| (1..=1024).contains(&id.len())));
            }
        }
        Ok(book)
    }
}

#[derive(Default)]
pub(super) struct Links {
    path: Option<PathBuf>,
    port: u16,
    book: Book,
    pub failed: bool,
}

pub(super) struct Update {
    path: PathBuf,
    book: Book,
}

impl Update {
    pub fn save(self) -> bool {
        serde_json::to_vec(&self.book).is_ok_and(|data| {
            data.len() as u64 <= LIMIT && pixel_show::atomic_write(&self.path, &data).is_ok()
        })
    }
}

impl Links {
    pub fn load(path: Option<PathBuf>, port: u16) -> Self {
        match path.as_deref().map(Book::read).transpose() {
            Ok(book) => Self {
                path,
                port,
                book: book.unwrap_or_default(),
                failed: false,
            },
            Err(_) => Self {
                failed: true,
                ..Self::default()
            },
        }
    }

    pub fn restore(&self, view: &mut View) {
        let Some(links) = self
            .book
            .ports
            .get(&self.port)
            .and_then(|p| p.get(&view.collection))
        else {
            return;
        };
        for (name, uuid) in &view.scenes {
            if let Some(target) = uuid.as_ref().and_then(|id| links.get(id))
                && !view.mappings.contains_key(name)
            {
                view.mappings.insert(name.clone(), target.clone());
                view.follow = false;
            }
        }
    }

    pub fn prune(&mut self, doc: &super::Project) -> Option<Update> {
        let path = self.path.clone()?;
        let mut removed = false;
        self.book.ports.retain(|_, collections| {
            collections.retain(|_, links| {
                links.retain(|_, target| {
                    let keep = match target {
                        Target::Scene(id) => doc.scenes.contains_key(id),
                        Target::Playlist(name) => doc.playlists.contains_key(name),
                    };
                    removed |= !keep;
                    keep
                });
                !links.is_empty()
            });
            !collections.is_empty()
        });
        removed.then(|| Update {
            path,
            book: self.book.clone(),
        })
    }

    pub fn change(&mut self, view: &View, name: &str) -> Option<Update> {
        let path = self.path.clone()?;
        let uuid = view.scenes.get(name)?.as_ref()?;
        let collections = self.book.ports.entry(self.port).or_default();
        let links = collections.entry(view.collection.clone()).or_default();
        if let Some(target) = view.mappings.get(name) {
            links.insert(uuid.clone(), target.clone());
        } else {
            links.remove(uuid);
            if links.is_empty() {
                collections.remove(&view.collection);
            }
        }
        Some(Update {
            path,
            book: self.book.clone(),
        })
    }
}
