//! Who is in which room, in this server's memory. No I/O: a socket calls
//! [`Hub::join`], [`Hub::say`] and [`Hub::leave`]; the messenger drains
//! [`Hub::take_mail`] and feeds [`Hub::hear`]. A test runs two hubs in one
//! process as two servers.
//!
//! A server keeps, for each room one of its own people is in, everyone in the
//! room: its own ([`Room::local`]) and the other servers' ([`Room::remote`]).
//! That copy is kept right three ways: the other servers say who comes and
//! goes; one that says nothing for [`SILENT_AFTER`] is taken for dead and its
//! people leave; and after anything may have been missed, this server asks,
//! and forgets whoever nobody claims within [`CLAIM_WITHIN`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::{Notify, mpsc};
use uuid::Uuid;

use super::wire::{
    ENVELOPE_VERSION, Envelope, FromBrowser, Item, Member, RoomKey, ToBrowser, pack,
};

/// The most people one room holds. Two servers may each let the last one in at
/// the same moment, so it can be passed by a few.
pub const MAX_MEMBERS: usize = 50;
/// The most connections one person may have in one room: tabs and devices.
pub const MAX_PER_USER: usize = 5;
/// The most connections one person may have on this server, whatever the rooms:
/// a room's name is the browser's to choose, so the limit above alone is none.
pub const MAX_PER_USER_HERE: usize = 10;
/// The most connections this server holds.
pub const MAX_CONNECTIONS: usize = 2_000;
/// How many frames wait for one slow connection before it is closed.
pub const MEMBER_BUFFER: usize = 256;
/// The most messages that wait to be told to the other servers. Past it the
/// newest are dropped; who is here never is.
pub const MAX_WAITING: usize = 2_000;
/// How often a server with people in rooms says it is still here.
pub const HEARTBEAT: Duration = Duration::from_secs(5);
/// How long a server may say nothing before its people are taken as gone.
pub const SILENT_AFTER: Duration = Duration::from_secs(16);
/// How long after an `Ask` a person may go unclaimed.
pub const CLAIM_WITHIN: Duration = Duration::from_secs(5);

/// A frame, encoded once for everyone it goes to.
pub type Frame = Arc<str>;

/// Why nobody was let in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Full {
    Room,
    /// This person has [`MAX_PER_USER`] connections in it already, or
    /// [`MAX_PER_USER_HERE`] on this server.
    Person,
    /// This server holds [`MAX_CONNECTIONS`] already.
    Server,
}

struct Local {
    member: Member,
    /// Gone once it fell behind: its socket sees the end and closes.
    tx: Option<mpsc::Sender<Frame>>,
}

struct Remote {
    member: Member,
    server: Uuid,
    /// Forgotten then, unless its server says it is still here.
    claim_by: Option<Instant>,
}

#[derive(Default)]
struct Room {
    local: HashMap<Uuid, Local>,
    remote: HashMap<Uuid, Remote>,
}

impl Room {
    fn members(&self) -> impl Iterator<Item = &Member> {
        let local = self.local.values().map(|l| &l.member);
        local.chain(self.remote.values().map(|r| &r.member))
    }

    /// Give `told` to everyone connected here but `except`.
    fn tell(&mut self, told: &ToBrowser, except: Option<Uuid>) {
        let Ok(text) = serde_json::to_string(told) else {
            return;
        };
        let frame: Frame = text.into();
        for (id, local) in &mut self.local {
            if Some(*id) == except {
                continue;
            }
            if let Some(tx) = &local.tx
                && tx.try_send(frame.clone()).is_err()
            {
                local.tx = None;
            }
        }
    }
}

#[derive(Default)]
struct Inner {
    rooms: HashMap<RoomKey, Room>,
    /// How many connections each person has here, in any room.
    people: HashMap<Uuid, usize>,
    /// When each other server was last heard.
    servers: HashMap<Uuid, Instant>,
    /// What to tell the others, oldest first.
    waiting: Vec<Item>,
    /// The newest state of each member since the last flush.
    states: HashMap<Uuid, (RoomKey, Value)>,
    sent_at: Option<Instant>,
    n: u64,
}

impl Inner {
    /// Whether this server has a place left for `user`, whatever the room.
    fn place_for(&self, user: Uuid) -> Result<(), Full> {
        if self.people.values().sum::<usize>() >= MAX_CONNECTIONS {
            return Err(Full::Server);
        }
        if self
            .people
            .get(&user)
            .is_some_and(|n| *n >= MAX_PER_USER_HERE)
        {
            return Err(Full::Person);
        }
        Ok(())
    }

    /// `user` has one connection fewer here.
    fn give_back(&mut self, user: Uuid) {
        if let Some(n) = self.people.get_mut(&user) {
            *n -= 1;
            if *n == 0 {
                self.people.remove(&user);
            }
        }
    }
}

/// What [`Hub::take_mail`] hands the messenger.
pub struct Mail {
    pub envelopes: Vec<String>,
    /// What must be said again should it not arrive.
    roster: Vec<Item>,
    /// Each member's newest state, said again unless a newer one came since.
    states: HashMap<Uuid, (RoomKey, Value)>,
}

/// One server's rooms.
pub struct Hub {
    me: Uuid,
    inner: Mutex<Inner>,
    mail: Notify,
}

impl Hub {
    pub fn new(me: Uuid) -> Self {
        Self {
            me,
            inner: Mutex::default(),
            mail: Notify::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Let `member` in. The receiver's first frame is `open`: who is here.
    pub fn join(&self, key: &RoomKey, member: Member) -> Result<mpsc::Receiver<Frame>, Full> {
        let mut inner = self.lock();
        inner.place_for(member.user)?;
        let first = !inner.rooms.contains_key(key);
        let room = inner.rooms.entry(key.clone()).or_default();
        if room.members().count() >= MAX_MEMBERS {
            return Err(Full::Room);
        }
        if room.members().filter(|m| m.user == member.user).count() >= MAX_PER_USER {
            return Err(Full::Person);
        }
        let (tx, rx) = mpsc::channel(MEMBER_BUFFER);
        room.tell(
            &ToBrowser::Join {
                member: member.clone(),
            },
            None,
        );
        let id = member.id;
        room.local.insert(
            id,
            Local {
                member: member.clone(),
                tx: Some(tx),
            },
        );
        let open = ToBrowser::Open {
            you: id,
            members: room.members().cloned().collect(),
        };
        if let (Ok(text), Some(Local { tx: Some(tx), .. })) =
            (serde_json::to_string(&open), room.local.get(&id))
        {
            let _ = tx.try_send(text.into());
        }
        *inner.people.entry(member.user).or_default() += 1;
        if first {
            // Nobody here was in it, so nothing is known of the other servers'.
            inner.waiting.push(Item::Ask { room: key.clone() });
        }
        inner.waiting.push(Item::Here {
            room: key.clone(),
            member,
        });
        drop(inner);
        self.mail.notify_one();
        Ok(rx)
    }

    /// `id` said `frame` in `key`.
    pub fn say(&self, key: &RoomKey, id: Uuid, frame: FromBrowser) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        let Some(room) = inner.rooms.get_mut(key) else {
            return;
        };
        let Some(local) = room.local.get_mut(&id) else {
            return;
        };
        match frame {
            FromBrowser::Msg { d } => {
                room.tell(
                    &ToBrowser::Msg {
                        from: id,
                        d: d.clone(),
                    },
                    Some(id),
                );
                if inner.waiting.len() >= MAX_WAITING {
                    tracing::debug!("rooms: dropped a message; too many are waiting");
                    return;
                }
                inner.waiting.push(Item::Msg {
                    room: key.clone(),
                    from: id,
                    d,
                });
            }
            FromBrowser::State { d } => {
                local.member.state = Some(d.clone());
                room.tell(
                    &ToBrowser::State {
                        from: id,
                        d: d.clone(),
                    },
                    Some(id),
                );
                inner.states.insert(id, (key.clone(), d));
            }
            // Between one browser and its server: nobody else hears it.
            FromBrowser::Ping { .. } => return,
        }
        drop(guard);
        self.mail.notify_one();
    }

    /// `id` went. Saying it twice is harmless.
    pub fn leave(&self, key: &RoomKey, id: Uuid) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        let Some(room) = inner.rooms.get_mut(key) else {
            return;
        };
        let Some(gone) = room.local.remove(&id) else {
            return;
        };
        room.tell(&ToBrowser::Leave { id }, None);
        if room.local.is_empty() {
            inner.rooms.remove(key);
        }
        inner.give_back(gone.member.user);
        inner.states.remove(&id);
        inner.waiting.push(Item::Gone {
            room: key.clone(),
            id,
        });
        drop(guard);
        self.mail.notify_one();
    }

    /// Another server's envelope, as it arrived. One this build cannot read is
    /// skipped: during a deploy the other half may be a version ahead.
    pub fn hear(&self, payload: &str, now: Instant) {
        let Ok(envelope) = serde_json::from_str::<Envelope>(payload) else {
            tracing::debug!(bytes = payload.len(), "rooms: an unreadable envelope");
            return;
        };
        if envelope.server == self.me || envelope.v != ENVELOPE_VERSION {
            return;
        }
        let mut guard = self.lock();
        let inner = &mut *guard;
        let before = inner.waiting.len();
        if inner.servers.insert(envelope.server, now).is_none() {
            // New, or taken for dead: either way its people are unknown here.
            ask_all(inner, now, false);
        }
        for item in envelope.items {
            hear_item(inner, envelope.server, item);
        }
        let answered = inner.waiting.len() > before;
        drop(guard);
        if answered {
            self.mail.notify_one();
        }
    }

    /// Listening started (again): what was said before may have been missed.
    pub fn reattached(&self, now: Instant) {
        ask_all(&mut self.lock(), now, true);
        self.mail.notify_one();
    }

    /// Forget the servers that went silent and the people nobody claimed.
    pub fn sweep(&self, now: Instant) {
        let mut guard = self.lock();
        let inner = &mut *guard;
        inner
            .servers
            .retain(|_, heard| now.saturating_duration_since(*heard) < SILENT_AFTER);
        let servers = &inner.servers;
        for room in inner.rooms.values_mut() {
            let gone: Vec<Uuid> = room
                .remote
                .iter()
                .filter(|(_, r)| {
                    !servers.contains_key(&r.server) || r.claim_by.is_some_and(|by| by <= now)
                })
                .map(|(id, _)| *id)
                .collect();
            for id in gone {
                room.remote.remove(&id);
                room.tell(&ToBrowser::Leave { id }, None);
            }
        }
    }

    /// Waits until there is something to tell the others.
    pub async fn has_mail(&self) {
        self.mail.notified().await;
    }

    /// What to tell the others now, or `None`: nothing happened, and no
    /// heartbeat is due.
    pub fn take_mail(&self, now: Instant) -> Option<Mail> {
        let mut guard = self.lock();
        let inner = &mut *guard;
        let quiet = inner.waiting.is_empty() && inner.states.is_empty();
        let due = inner
            .sent_at
            .is_none_or(|at| now.saturating_duration_since(at) >= HEARTBEAT);
        if quiet && (inner.rooms.is_empty() || !due) {
            return None;
        }
        let mut items = std::mem::take(&mut inner.waiting);
        let roster = items.iter().filter(|i| i.is_roster()).cloned().collect();
        let states = std::mem::take(&mut inner.states);
        items.extend(states.iter().map(|(from, (room, d))| Item::State {
            room: room.clone(),
            from: *from,
            d: d.clone(),
        }));
        inner.sent_at = Some(now);
        let envelopes = pack(self.me, &mut inner.n, &items);
        Some(Mail {
            envelopes,
            roster,
            states,
        })
    }

    /// `mail` did not go out. Messages are old news by the next try; who came
    /// and went is not, nor is where somebody stands who has stopped moving.
    pub fn put_back(&self, mail: Mail) {
        let mut inner = self.lock();
        let mut waiting = mail.roster;
        waiting.append(&mut inner.waiting);
        inner.waiting = waiting;
        for (id, (room, d)) in mail.states {
            let still_here = inner
                .rooms
                .get(&room)
                .is_some_and(|r| r.local.contains_key(&id));
            if still_here {
                inner.states.entry(id).or_insert((room, d));
            }
        }
        drop(inner);
        self.mail.notify_one();
    }
}

/// Ask who is in every room with somebody here. `doubt`: the people already
/// known must be claimed again, for a `Gone` may have been missed.
fn ask_all(inner: &mut Inner, now: Instant, doubt: bool) {
    for (key, room) in &mut inner.rooms {
        inner.waiting.push(Item::Ask { room: key.clone() });
        if doubt {
            for remote in room.remote.values_mut() {
                remote.claim_by = Some(now + CLAIM_WITHIN);
            }
        }
    }
}

/// One thing `server` said. A room nobody here is in is not kept.
fn hear_item(inner: &mut Inner, server: Uuid, item: Item) {
    let (Item::Here { room: key, .. }
    | Item::Gone { room: key, .. }
    | Item::Ask { room: key }
    | Item::Msg { room: key, .. }
    | Item::State { room: key, .. }) = &item;
    let key = key.clone();
    let Some(room) = inner.rooms.get_mut(&key) else {
        return;
    };
    match item {
        Item::Here { member, .. } => hear_here(room, server, member),
        Item::Gone { id, .. } => {
            if room.remote.remove(&id).is_some() {
                room.tell(&ToBrowser::Leave { id }, None);
            }
        }
        Item::Ask { .. } => inner
            .waiting
            .extend(room.local.values().map(|local| Item::Here {
                room: key.clone(),
                member: local.member.clone(),
            })),
        // Only of somebody known here: the browser was told who is in the room.
        Item::Msg { from, d, .. } => {
            if room.remote.contains_key(&from) {
                room.tell(&ToBrowser::Msg { from, d }, None);
            }
        }
        // A `Here` in the same envelope may have said it already.
        Item::State { from, d, .. } => {
            if let Some(remote) = room.remote.get_mut(&from)
                && remote.member.state.as_ref() != Some(&d)
            {
                remote.member.state = Some(d.clone());
                room.tell(&ToBrowser::State { from, d }, None);
            }
        }
    }
}

fn hear_here(room: &mut Room, server: Uuid, member: Member) {
    let id = member.id;
    let known = room.remote.insert(
        id,
        Remote {
            member: member.clone(),
            server,
            claim_by: None,
        },
    );
    match (known, member.state.clone()) {
        (None, _) => room.tell(&ToBrowser::Join { member }, None),
        (Some(old), Some(d)) if old.member.state.as_ref() != Some(&d) => {
            room.tell(&ToBrowser::State { from: id, d }, None)
        }
        (Some(_), _) => {}
    }
}

#[cfg(test)]
#[path = "hub_tests.rs"]
mod tests;
