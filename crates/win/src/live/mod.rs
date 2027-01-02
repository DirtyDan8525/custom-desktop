//! Measures the PC for widgets. Each source has its own sleeping thread, which only exists while
//! a widget needs it.

pub(crate) mod batteries;
mod sound;
mod system;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cd_core::live::{Source, Update};

use crate::worker::Worker;

type Changed = Arc<dyn Fn(Update) + Send + Sync>;

/// Stops everything when dropped.
pub struct Live {
    changed: Changed,
    running: BTreeMap<Source, Worker<()>>,
}

impl Live {
    /// `changed` runs on a background thread: once soon after a source starts, and then only
    /// when something is different. One more can still arrive just after a source was stopped.
    pub fn new(changed: impl Fn(Update) + Send + Sync + 'static) -> Self {
        Self { changed: Arc::new(changed), running: BTreeMap::new() }
    }

    /// Starts what is needed now and stops everything else. Call it when the widgets change, and
    /// with nothing at all while nobody can see them.
    pub fn want(&mut self, sources: impl IntoIterator<Item = Source>) {
        let wanted: BTreeSet<Source> = sources.into_iter().collect();
        self.running.retain(|source, _| wanted.contains(source));
        for source in wanted {
            if self.running.contains_key(&source) {
                continue;
            }
            let changed = self.changed.clone();
            let started = match source {
                Source::System => system::start(changed),
                Source::Batteries => batteries::start(changed),
                Source::Sound => sound::start(changed),
            };
            match started {
                Ok(worker) => drop(self.running.insert(source, worker)),
                Err(error) => log::error!("could not measure {}: {error}", source.name()),
            }
        }
    }
}
