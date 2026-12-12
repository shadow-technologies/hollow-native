// SPDX-License-Identifier: Apache-2.0

//! The samples of `docs/rust/production.md`: the four infrastructure
//! traits over an object store, pinning, and shard counts.

use std::collections::BTreeMap;
use std::error::Error;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

use hollow_native::blob::Blob;
use hollow_native::consumer::{
    AnnouncementWatcher, BlobRetriever, Consumer, FilesystemRetriever, VersionInfo, choose_delta,
};
use hollow_native::model::Model;
use hollow_native::producer::{self, Announcer, Producer, Publisher, StagedBlob};

use crate::movie::Movie;

/// What the adapters below need from an object store such as S3, GCS or
/// Azure Blob Storage. `put` replaces an object that exists; `get` returns
/// `None` for one that does not; deleting an object that does not exist
/// succeeds. A client of an async store blocks on its runtime here.
pub(crate) trait ObjectStore: Send + Sync {
    fn put(&self, key: &str, data: &mut dyn Read) -> io::Result<()>;
    fn get(&self, key: &str) -> io::Result<Option<Box<dyn Read + Send>>>;
    fn list(&self, prefix: &str) -> io::Result<Vec<String>>;
    fn delete(&self, key: &str) -> io::Result<()>;
}

/// A `Publisher` that stores each blob under `<namespace>/<name>`, with the
/// names of Hollow's filesystem layout.
struct BlobPublisher {
    store: Arc<dyn ObjectStore>,
    namespace: String,
}

impl Publisher for BlobPublisher {
    fn publish(&self, blob: &dyn StagedBlob) -> io::Result<()> {
        let key = format!("{}/{}", self.namespace, blob.blob());
        self.store.put(&key, &mut blob.open()?)
    }

    /// Called for each blob of a cycle that failed after publishing.
    fn withdraw(&self, blob: &Blob) -> io::Result<()> {
        self.store.delete(&format!("{}/{blob}", self.namespace))
    }
}

/// A `BlobRetriever` that reads what `BlobPublisher` stores.
struct ObjectStoreRetriever {
    store: Arc<dyn ObjectStore>,
    namespace: String,
}

impl ObjectStoreRetriever {
    /// The versions that end the names of the objects
    /// `<namespace>/<prefix><version>`.
    fn versions(&self, prefix: &str) -> io::Result<Vec<i64>> {
        let prefix = format!("{}/{prefix}", self.namespace);
        let keys = self.store.list(&prefix)?;
        Ok(keys
            .iter()
            .filter_map(|key| key[prefix.len()..].parse().ok())
            .collect())
    }
}

impl BlobRetriever for ObjectStoreRetriever {
    fn snapshot(&self, desired_version: i64) -> io::Result<Option<Blob>> {
        // The snapshot of desired_version or, if there is none, the newest
        // one before it.
        let best = self
            .versions("snapshot-")?
            .into_iter()
            .filter(|&version| version <= desired_version)
            .max();
        Ok(best.map(|version| Blob::Snapshot { version }))
    }

    fn delta(&self, current_version: i64, desired_version: i64) -> io::Result<Option<Blob>> {
        // Several deltas can start at one version: choose_delta picks the
        // one that leads to the desired version.
        let candidates: Vec<Blob> = self
            .versions(&format!("delta-{current_version}-"))?
            .into_iter()
            .map(|to| Blob::Delta {
                from: current_version,
                to,
            })
            .collect();
        Ok(choose_delta(&candidates, desired_version))
    }

    fn reverse_delta(
        &self,
        current_version: i64,
        desired_version: i64,
    ) -> io::Result<Option<Blob>> {
        let candidates: Vec<Blob> = self
            .versions(&format!("reversedelta-{current_version}-"))?
            .into_iter()
            .map(|to| Blob::ReverseDelta {
                from: current_version,
                to,
            })
            .collect();
        Ok(choose_delta(&candidates, desired_version))
    }

    fn open(&self, blob: &Blob) -> io::Result<Box<dyn Read + Send>> {
        let key = format!("{}/{blob}", self.namespace);
        self.store
            .get(&key)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, key))
    }
}

/// An `Announcer` that writes the version to `<namespace>/announced.version`.
struct ObjectStoreAnnouncer {
    store: Arc<dyn ObjectStore>,
    namespace: String,
}

impl Announcer for ObjectStoreAnnouncer {
    fn announce(&self, version: i64, _metadata: &BTreeMap<String, String>) -> io::Result<()> {
        let key = format!("{}/announced.version", self.namespace);
        self.store.put(&key, &mut version.to_string().as_bytes())
    }
}

/// An `AnnouncementWatcher` that reads `<namespace>/announced.version`; a
/// version in `<namespace>/pinned.version` overrides it.
struct ObjectStoreWatcher {
    store: Arc<dyn ObjectStore>,
    namespace: String,
}

impl ObjectStoreWatcher {
    fn read(&self, name: &str) -> io::Result<Option<i64>> {
        let Some(mut object) = self.store.get(&format!("{}/{name}", self.namespace))? else {
            return Ok(None);
        };
        let mut text = String::new();
        object.read_to_string(&mut text)?;
        let version = text.trim().parse().map_err(io::Error::other)?;
        Ok(Some(version))
    }
}

impl AnnouncementWatcher for ObjectStoreWatcher {
    fn latest(&self) -> io::Result<Option<VersionInfo>> {
        let version = match self.read("pinned.version")? {
            Some(pinned) => Some(pinned),
            None => self.read("announced.version")?,
        };
        Ok(version.map(|v| VersionInfo::announced(v, BTreeMap::new())))
    }
}

fn new_object_store_producer(
    store: Arc<dyn ObjectStore>,
    namespace: &str,
) -> Result<Producer, producer::Error> {
    Producer::builder(BlobPublisher {
        store: Arc::clone(&store),
        namespace: namespace.to_owned(),
    })
    .announcer(ObjectStoreAnnouncer {
        store,
        namespace: namespace.to_owned(),
    })
    .build()
}

fn new_object_store_consumer(
    store: Arc<dyn ObjectStore>,
    namespace: &str,
    cache_dir: &Path,
) -> Consumer {
    let remote = ObjectStoreRetriever {
        store: Arc::clone(&store),
        namespace: namespace.to_owned(),
    };
    // Blobs already downloaded are read from cache_dir; the others are
    // downloaded and saved there as they are read.
    let retriever = FilesystemRetriever::new(cache_dir).fallback(remote);
    Consumer::builder(retriever)
        .announcement_watcher(ObjectStoreWatcher {
            store,
            namespace: namespace.to_owned(),
        })
        .build()
}

fn pin_movie_shards(producer: &mut Producer, shards: u32) -> Result<(), Box<dyn Error>> {
    let model = Model::<Movie>::new()?;
    for schema in model.schemas() {
        if schema.name() == "Movie" {
            producer
                .write_state()
                .add_type_with_shards(schema.clone(), shards)?;
        }
    }
    producer.initialize_data_model_for::<Movie>()?;
    Ok(())
}

/// Prints an error and each of its causes. Each error's `Display` describes
/// its own layer only, and `source()` returns the layer below.
fn print_error(out: &mut impl io::Write, err: &dyn Error) -> io::Result<()> {
    writeln!(out, "error: {err}")?;
    let mut source = err.source();
    while let Some(cause) = source {
        writeln!(out, "  caused by: {cause}")?;
        source = cause.source();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::io::Write;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI64, Ordering};

    use hollow_native::write;

    use super::*;
    use crate::testing::{TempDir, check_output};

    /// An object store in memory.
    #[derive(Default)]
    struct MemoryStore(Mutex<BTreeMap<String, Vec<u8>>>);

    impl ObjectStore for MemoryStore {
        fn put(&self, key: &str, data: &mut dyn Read) -> io::Result<()> {
            let mut bytes = Vec::new();
            data.read_to_end(&mut bytes)?;
            self.0.lock().unwrap().insert(key.to_owned(), bytes);
            Ok(())
        }

        fn get(&self, key: &str) -> io::Result<Option<Box<dyn Read + Send>>> {
            let bytes = self.0.lock().unwrap().get(key).cloned();
            Ok(bytes.map(|b| Box::new(io::Cursor::new(b)) as Box<dyn Read + Send>))
        }

        fn list(&self, prefix: &str) -> io::Result<Vec<String>> {
            let objects = self.0.lock().unwrap();
            Ok(objects
                .keys()
                .filter(|k| k.starts_with(prefix))
                .cloned()
                .collect())
        }

        fn delete(&self, key: &str) -> io::Result<()> {
            self.0.lock().unwrap().remove(key);
            Ok(())
        }
    }

    fn movies(n: i64) -> Vec<Movie> {
        (1..=n)
            .map(|id| Movie {
                id,
                title: format!("Movie {id}"),
                release_year: 2000,
                actors: HashSet::new(),
            })
            .collect()
    }

    fn publish(producer: &mut Producer, movies: &[Movie]) -> Option<i64> {
        producer
            .run_cycle(|cycle| {
                let mut writer = cycle.writer();
                for m in movies {
                    writer.add(m)?;
                }
                Ok::<(), write::Error>(())
            })
            .unwrap()
    }

    #[test]
    fn object_store() {
        let store: Arc<dyn ObjectStore> = Arc::new(MemoryStore::default());
        let cache = TempDir::new("production-cache");
        let mut producer = new_object_store_producer(Arc::clone(&store), "movies/prod").unwrap();
        let v1 = publish(&mut producer, &movies(3)).unwrap();
        let v2 = publish(&mut producer, &movies(4)).unwrap();
        let v3 = publish(&mut producer, &movies(5)).unwrap();

        let consumer = new_object_store_consumer(Arc::clone(&store), "movies/prod", cache.path());
        assert_eq!(consumer.refresh().unwrap().version(), Some(v3));

        // Pinning: consumers move back to v1 along reverse deltas, then
        // forward again once unpinned.
        store
            .put("movies/prod/pinned.version", &mut v1.to_string().as_bytes())
            .unwrap();
        assert_eq!(consumer.refresh().unwrap().version(), Some(v1));
        store.delete("movies/prod/pinned.version").unwrap();
        assert_eq!(consumer.refresh().unwrap().version(), Some(v3));

        // The consumer saved the blobs it downloaded in its cache.
        assert!(
            Blob::Snapshot { version: v3 }
                .local_path(cache.path())
                .exists()
        );

        // A restored producer continues the chain from the store.
        let retriever = ObjectStoreRetriever {
            store: Arc::clone(&store),
            namespace: "movies/prod".into(),
        };
        let mut restarted = new_object_store_producer(Arc::clone(&store), "movies/prod").unwrap();
        restarted.initialize_data_model_for::<Movie>().unwrap();
        restarted.restore(v3, &retriever).unwrap();
        let v4 = publish(&mut restarted, &movies(6)).unwrap();
        assert!(
            store
                .get(&format!("movies/prod/delta-{v3}-{v4}"))
                .unwrap()
                .is_some()
        );
        let _ = v2;
    }

    #[test]
    fn shards() {
        let next = AtomicI64::new(0);
        let mut producer = Producer::builder(hollow_native::producer::InMemoryPublisher::new())
            .version_minter(move || next.fetch_add(1, Ordering::Relaxed) + 1)
            .build()
            .unwrap();
        pin_movie_shards(&mut producer, 4).unwrap();
        publish(&mut producer, &movies(10));
        let shards = producer
            .read_state()
            .unwrap()
            .type_state("Movie")
            .unwrap()
            .shard_count();
        let mut out = Vec::new();
        writeln!(out, "Movie shards: {shards}").unwrap();
        check_output("production", &String::from_utf8(out).unwrap());
    }

    #[test]
    fn error_chain() {
        // A snapshot cut short in the store: the refresh fails, and its
        // error is printed with its causes.
        let store: Arc<dyn ObjectStore> = Arc::new(MemoryStore::default());
        let next = AtomicI64::new(0);
        let mut producer = Producer::builder(BlobPublisher {
            store: Arc::clone(&store),
            namespace: "movies".into(),
        })
        .announcer(ObjectStoreAnnouncer {
            store: Arc::clone(&store),
            namespace: "movies".into(),
        })
        .version_minter(move || next.fetch_add(1, Ordering::Relaxed) + 1)
        .build()
        .unwrap();
        publish(&mut producer, &movies(10));
        let mut snapshot = Vec::new();
        store
            .get("movies/snapshot-1")
            .unwrap()
            .unwrap()
            .read_to_end(&mut snapshot)
            .unwrap();
        snapshot.truncate(snapshot.len() - 8);
        store.put("movies/snapshot-1", &mut &snapshot[..]).unwrap();
        let cache = TempDir::new("production-corrupt");
        let consumer = new_object_store_consumer(store, "movies", cache.path());
        let err = consumer.refresh().unwrap_err();
        let mut out = Vec::new();
        print_error(&mut out, &err).unwrap();
        check_output("production-errors", &String::from_utf8(out).unwrap());
    }
}
