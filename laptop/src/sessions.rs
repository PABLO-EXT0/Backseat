//! Who is connected, and who is still trying to.

use std::collections::{BTreeMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use tokio::sync::{Notify, watch};

use crate::proto::Role;

/// Unproven connections kept from one address, and in all. Those on the home
/// network and those through the relay are counted apart, so that neither can
/// push the other out.
const PER_ADDRESS: usize = 2;
/// The same through the relay, where only holders of its key arrive. A phone
/// opens a connection for each of its four roles at once, and over a slow link
/// they are all still unproven together.
const PER_RELAYED: usize = 8;
const IN_ALL: usize = 32;

struct Waiting {
    id: u64,
    from: Option<IpAddr>,
    relayed: bool,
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
    pub fn enter(&self, from: Option<IpAddr>, relayed: bool) -> Stranger {
        let mut queue = self.0.lock().unwrap();
        let same = |w: &Waiting| from.is_some() && w.from == from && w.relayed == relayed;
        let most = if relayed { PER_RELAYED } else { PER_ADDRESS };
        let crowded = if queue.waiting.iter().filter(|w| same(w)).count() >= most {
            queue.waiting.iter().position(same)
        } else {
            let kind = |w: &Waiting| w.relayed == relayed;
            let full = queue.waiting.iter().filter(|w| kind(w)).count() >= IN_ALL;
            full.then(|| queue.waiting.iter().position(kind)).flatten()
        };
        if let Some(old) = crowded.and_then(|at| queue.waiting.remove(at)) {
            old.out.notify_one();
        }
        queue.next += 1;
        let (id, out) = (queue.next, Arc::new(Notify::new()));
        queue.waiting.push_back(Waiting {
            id,
            from,
            relayed,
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

#[cfg(test)]
mod tests {
    use std::task::{Context, Waker};

    use super::*;

    fn pushed_out(stranger: &Stranger) -> bool {
        let mut waiting = std::pin::pin!(stranger.pushed_out());
        let mut context = Context::from_waker(Waker::noop());
        waiting.as_mut().poll(&mut context).is_ready()
    }

    #[test]
    fn a_relayed_phone_can_open_all_its_connections_at_once() {
        let strangers = Strangers::default();
        let phone = Some(IpAddr::from([127, 0, 0, 1]));
        // Four roles, and the four they replace after a dropped link.
        let relayed: Vec<_> = (0..PER_RELAYED)
            .map(|_| strangers.enter(phone, true))
            .collect();
        assert!(!relayed.iter().any(pushed_out));
        // The same address on the home network is still held to two, and
        // counted apart.
        let direct: Vec<_> = (0..3).map(|_| strangers.enter(phone, false)).collect();
        assert!(!relayed.iter().any(pushed_out));
        assert!(pushed_out(&direct[0]));
        assert!(!pushed_out(&direct[1]) && !pushed_out(&direct[2]));
        // Still bounded: one more takes the oldest's place.
        let _one_more = strangers.enter(phone, true);
        assert!(pushed_out(&relayed[0]));
        assert!(!pushed_out(&relayed[1]));
    }

    #[test]
    fn the_relay_cannot_crowd_out_the_home_network() {
        let strangers = Strangers::default();
        let address = |n: usize| Some(IpAddr::from([10, 0, 0, n as u8]));
        let home = strangers.enter(address(0), false);
        let relayed: Vec<_> = (0..=IN_ALL)
            .map(|n| strangers.enter(address(n), true))
            .collect();
        assert!(!pushed_out(&home));
        // The relay's own oldest makes way.
        assert!(pushed_out(&relayed[0]) && !pushed_out(&relayed[1]));
        // Nor does the home network push those out.
        let _direct: Vec<_> = (1..=IN_ALL)
            .map(|n| strangers.enter(address(n), false))
            .collect();
        assert!(pushed_out(&home));
        assert!(!pushed_out(&relayed[1]));
    }
}
