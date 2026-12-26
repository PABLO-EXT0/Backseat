//! Who is connected, and who is still trying to.

use std::collections::{BTreeMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use tokio::sync::{Notify, watch};

use crate::proto::Role;

/// Unproven connections kept from one address, and in all.
const PER_ADDRESS: usize = 2;
const IN_ALL: usize = 32;

struct Waiting {
    id: u64,
    from: Option<IpAddr>,
    out: Arc<Notify>,
}

#[derive(Default)]
struct Queue {
    next: u64,
    waiting: VecDeque<Waiting>,
}

/// Connections that have not proved who they are. When there is no room the
/// oldest goes, never the newest, so idle strangers cannot keep a phone out.
#[derive(Clone, Default)]
pub struct Strangers(Arc<Mutex<Queue>>);

pub struct Stranger {
    all: Strangers,
    id: u64,
    out: Arc<Notify>,
}

impl Strangers {
    pub fn enter(&self, from: Option<IpAddr>) -> Stranger {
        let mut queue = self.0.lock().unwrap();
        let same = |w: &Waiting| from.is_some() && w.from == from;
        let crowded = if queue.waiting.iter().filter(|w| same(w)).count() >= PER_ADDRESS {
            queue.waiting.iter().position(same)
        } else {
            (queue.waiting.len() >= IN_ALL).then_some(0)
        };
        if let Some(old) = crowded.and_then(|at| queue.waiting.remove(at)) {
            old.out.notify_one();
        }
        queue.next += 1;
        let (id, out) = (queue.next, Arc::new(Notify::new()));
        queue.waiting.push_back(Waiting {
            id,
            from,
            out: out.clone(),
        });
        Stranger {
            all: self.clone(),
            id,
            out,
        }
    }
}

impl Stranger {
    pub async fn pushed_out(&self) {
        self.out.notified().await;
    }
}

impl Drop for Stranger {
    fn drop(&mut self) {
        let mut queue = self.all.0.lock().unwrap();
        queue.waiting.retain(|w| w.id != self.id);
    }
}

type Open = BTreeMap<u64, (String, Role)>;

#[derive(Clone)]
pub struct Sessions(Arc<watch::Sender<(u64, Open)>>);

impl Default for Sessions {
    fn default() -> Self {
        Self(Arc::new(watch::Sender::new((0, Open::new()))))
    }
}

pub struct Listed {
    all: Sessions,
    id: u64,
}

impl Sessions {
    pub fn add(&self, name: &str, role: Role) -> Listed {
        let mut id = 0;
        self.0.send_modify(|(next, open)| {
            *next += 1;
            id = *next;
            open.insert(id, (name.into(), role));
        });
        Listed {
            all: self.clone(),
            id,
        }
    }

    pub fn list(&self) -> Vec<(String, Role)> {
        self.0.borrow().1.values().cloned().collect()
    }

    pub async fn empty(&self) {
        let _ = self
            .0
            .subscribe()
            .wait_for(|(_, open)| open.is_empty())
            .await;
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        self.all.0.send_modify(|(_, open)| {
            open.remove(&self.id);
        });
    }
}
