use anyhow::{Context, Result};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use whiteboard_core::{Profile, Reservations};

#[derive(Default, Serialize, Deserialize)]
struct Metadata {
    preview_key: String,
    clocks: BTreeMap<String, (u64, u64)>,
    profile: Option<Profile>,
}
struct Inner {
    dir: PathBuf,
    _lock: File,
    meta: Metadata,
}
#[derive(Clone)]
pub struct Instance(Arc<Mutex<Inner>>);
impl Instance {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir).context("Cannot create instance directory")?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("instance.lock"))?;
        lock.try_lock_exclusive()
            .context("Instance directory is in use; choose another --data-dir")?;
        let path = dir.join("metadata.json");
        let mut meta: Metadata = if path.exists() {
            serde_json::from_reader(File::open(path)?).context("Corrupt metadata; keep the directory for recovery and use a new instance directory")?
        } else {
            Metadata::default()
        };
        if meta.preview_key.is_empty() {
            meta.preview_key = format!("local-{}", uuid::Uuid::new_v4());
        }
        let this = Self(Arc::new(Mutex::new(Inner {
            dir: dir.to_owned(),
            _lock: lock,
            meta,
        })));
        this.persist()?;
        Ok(this)
    }
    fn write(inner: &Inner) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(&inner.dir)?;
        serde_json::to_writer(&mut file, &inner.meta)?;
        file.flush()?;
        file.as_file().sync_all()?;
        file.persist(inner.dir.join("metadata.json"))
            .map_err(|e| e.error)?;
        File::open(&inner.dir)?.sync_all()?;
        Ok(())
    }
    fn persist(&self) -> Result<()> {
        Self::write(&self.0.lock().unwrap())
    }
    pub fn preview_key(&self) -> String {
        self.0.lock().unwrap().meta.preview_key.clone()
    }
    pub fn clocks(&self, peer: &str) -> (u64, u64) {
        self.0
            .lock()
            .unwrap()
            .meta
            .clocks
            .get(peer)
            .copied()
            .unwrap_or_default()
    }
    pub fn profile(&self, peer: &str) -> Profile {
        let inner = self.0.lock().unwrap();
        inner
            .meta
            .profile
            .clone()
            .map(|mut p| {
                p.peer_key = peer.into();
                p
            })
            .unwrap_or(Profile {
                peer_key: peer.into(),
                display_name: "Rust artist".into(),
                color_argb: whiteboard_core::PALETTE[1],
            })
    }
    pub fn save_profile(&self, profile: Profile) -> Result<()> {
        profile.validate()?;
        let mut inner = self.0.lock().unwrap();
        inner.meta.profile = Some(profile);
        Self::write(&inner)
    }
    pub fn reservations(&self, peer: &str) -> Box<dyn Reservations> {
        Box::new(DurableReservations {
            instance: self.clone(),
            peer: peer.into(),
        })
    }
}
struct DurableReservations {
    instance: Instance,
    peer: String,
}
impl Reservations for DurableReservations {
    fn reserve(&mut self, sequence: u64, lamport: u64) -> Result<()> {
        let mut inner = self.instance.0.lock().unwrap();
        let prior = inner
            .meta
            .clocks
            .get(&self.peer)
            .copied()
            .unwrap_or_default();
        inner.meta.clocks.insert(
            self.peer.clone(),
            (sequence.max(prior.0), lamport.max(prior.1)),
        );
        Instance::write(&inner)
    }
}
