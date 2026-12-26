//! [`Hub`]s as servers, their mail carried by hand, on a clock of the test's.

use serde_json::json;

use super::*;

struct Two {
    a: Hub,
    b: Hub,
    now: Instant,
}

impl Two {
    fn new() -> Self {
        Self {
            a: Hub::new(Uuid::new_v4()),
            b: Hub::new(Uuid::new_v4()),
            now: Instant::now(),
        }
    }

    /// Carry mail both ways until neither has any, every envelope to both, as
    /// `NOTIFY` does.
    fn carry(&self) {
        for _ in 0..10 {
            let mail: Vec<Mail> = [&self.a, &self.b]
                .iter()
                .filter_map(|hub| hub.take_mail(self.now))
                .collect();
            if mail.is_empty() {
                return;
            }
            for envelope in mail.iter().flat_map(|m| &m.envelopes) {
                self.a.hear(envelope, self.now);
                self.b.hear(envelope, self.now);
            }
        }
        panic!("the servers never stopped talking");
    }
}

fn lobby() -> RoomKey {
    RoomKey {
        app: Uuid::from_u128(1),
        env: "production".into(),
        room: "lobby".into(),
    }
}

fn person(name: &str) -> Member {
    Member::new(Uuid::new_v4(), name)
}

fn told(rx: &mut mpsc::Receiver<Frame>) -> Vec<ToBrowser> {
    std::iter::from_fn(|| rx.try_recv().ok())
        .map(|f| serde_json::from_str(&f).unwrap())
        .collect()
}

fn state(d: Value) -> FromBrowser {
    FromBrowser::State { d }
}

fn msg(d: Value) -> FromBrowser {
    FromBrowser::Msg { d }
}

/// Two people on two servers: each is told of the other once, a message goes
/// one way and not back, and a leave is told.
#[test]
fn people_on_two_servers_meet_talk_and_part() {
    let t = Two::new();
    let (ann, bo) = (person("Ann"), person("Bo"));
    let mut at_a = t.a.join(&lobby(), ann.clone()).unwrap();
    t.carry();
    let mut at_b = t.b.join(&lobby(), bo.clone()).unwrap();
    t.carry();
    assert_eq!(
        told(&mut at_a),
        [
            ToBrowser::Open {
                you: ann.id,
                members: vec![ann.clone()]
            },
            ToBrowser::Join { member: bo.clone() }
        ]
    );
    assert_eq!(
        told(&mut at_b),
        [
            ToBrowser::Open {
                you: bo.id,
                members: vec![bo.clone()]
            },
            ToBrowser::Join {
                member: ann.clone()
            }
        ]
    );

    t.a.say(&lobby(), ann.id, msg(json!("hi")));
    t.carry();
    assert!(told(&mut at_a).is_empty(), "nobody hears themselves");
    assert_eq!(
        told(&mut at_b),
        [ToBrowser::Msg {
            from: ann.id,
            d: json!("hi")
        }]
    );

    t.a.leave(&lobby(), ann.id);
    t.carry();
    assert_eq!(told(&mut at_b), [ToBrowser::Leave { id: ann.id }]);
}

/// Between flushes only the newest state crosses, and who joins later is told
/// it without anybody saying it again.
#[test]
fn only_the_newest_state_crosses_and_a_late_arrival_is_told_it() {
    let t = Two::new();
    let (ann, bo, cy) = (person("Ann"), person("Bo"), person("Cy"));
    let _at_a = t.a.join(&lobby(), ann.clone()).unwrap();
    let mut at_b = t.b.join(&lobby(), bo).unwrap();
    t.carry();
    told(&mut at_b);
    for x in 0..5 {
        t.a.say(&lobby(), ann.id, state(json!({ "x": x })));
    }
    t.carry();
    assert_eq!(
        told(&mut at_b),
        [ToBrowser::State {
            from: ann.id,
            d: json!({"x": 4})
        }]
    );
    let mut late = t.b.join(&lobby(), cy).unwrap();
    let ToBrowser::Open { members, .. } = told(&mut late).remove(0) else {
        panic!("open is first");
    };
    let seen = members.iter().find(|m| m.id == ann.id).expect("Ann");
    assert_eq!(seen.state, Some(json!({"x": 4})));
}

/// Another room, environment or app hears nothing.
#[test]
fn rooms_do_not_leak() {
    let t = Two::new();
    let ann = person("Ann");
    let mut others = Vec::new();
    for key in [
        RoomKey {
            room: "other".into(),
            ..lobby()
        },
        RoomKey {
            env: "staging".into(),
            ..lobby()
        },
        RoomKey {
            app: Uuid::from_u128(2),
            ..lobby()
        },
    ] {
        others.push(t.a.join(&key, person("x")).unwrap());
        others.push(t.b.join(&key, person("y")).unwrap());
    }
    t.carry();
    for rx in &mut others {
        told(rx);
    }
    let _at_a = t.a.join(&lobby(), ann.clone()).unwrap();
    t.a.say(&lobby(), ann.id, msg(json!(1)));
    t.a.say(&lobby(), ann.id, state(json!(1)));
    t.carry();
    for rx in &mut others {
        assert!(told(rx).is_empty());
    }
}

/// A server killed without a goodbye: its people leave once it has been silent
/// too long, not before; heartbeats alone keep a quiet server's people.
#[test]
fn a_dead_servers_people_leave_and_a_quiet_ones_stay() {
    let mut t = Two::new();
    let (ann, bo) = (person("Ann"), person("Bo"));
    let mut at_a = t.a.join(&lobby(), ann).unwrap();
    let _at_b = t.b.join(&lobby(), bo.clone()).unwrap();
    t.carry();
    told(&mut at_a);
    let start = t.now;
    for beat in 1..=10 {
        t.now = start + HEARTBEAT * beat;
        t.carry();
        t.a.sweep(t.now);
    }
    assert!(
        told(&mut at_a).is_empty(),
        "a quiet server is not a dead one"
    );
    let died = t.now;
    t.a.sweep(died + SILENT_AFTER - Duration::from_millis(1));
    assert!(told(&mut at_a).is_empty());
    t.a.sweep(died + SILENT_AFTER);
    assert_eq!(told(&mut at_a), [ToBrowser::Leave { id: bo.id }]);
    // It was only cut off: its next word brings its people back.
    t.now = died + SILENT_AFTER + HEARTBEAT;
    t.carry();
    assert_eq!(told(&mut at_a), [ToBrowser::Join { member: bo }]);
}

/// While this server was not listening one left and one came. Once it listens
/// again it is told of the one, and drops the other when nobody claims it; who
/// stayed neither leaves nor joins.
#[test]
fn what_was_missed_while_not_listening_is_made_good() {
    let t = Two::new();
    let (bo, cy, di) = (person("Bo"), person("Cy"), person("Di"));
    let mut at_a = t.a.join(&lobby(), person("Ann")).unwrap();
    let _bo = t.b.join(&lobby(), bo.clone()).unwrap();
    let _cy = t.b.join(&lobby(), cy).unwrap();
    t.carry();
    told(&mut at_a);
    t.b.leave(&lobby(), bo.id);
    let _di = t.b.join(&lobby(), di.clone()).unwrap();
    t.b.take_mail(t.now).expect("said, and lost");

    t.a.reattached(t.now);
    t.carry();
    assert_eq!(told(&mut at_a), [ToBrowser::Join { member: di }]);
    t.a.sweep(t.now + CLAIM_WITHIN);
    assert_eq!(told(&mut at_a), [ToBrowser::Leave { id: bo.id }]);
}

/// A flush that failed says who came and went again, and no old messages.
#[test]
fn a_failed_flush_repeats_the_roster_and_not_messages() {
    let t = Two::new();
    let ann = person("Ann");
    let mut at_b = t.b.join(&lobby(), person("Bo")).unwrap();
    t.carry();
    told(&mut at_b);
    let _at_a = t.a.join(&lobby(), ann.clone()).unwrap();
    t.a.say(&lobby(), ann.id, msg(json!("lost")));
    let mail = t.a.take_mail(t.now).unwrap();
    t.a.put_back(mail);
    t.carry();
    assert_eq!(told(&mut at_b), [ToBrowser::Join { member: ann }]);
}

/// Somebody who stopped moving stays where they stopped, even when the flush
/// that said so was lost; a newer place wins over the lost one.
#[test]
fn a_failed_flush_repeats_the_newest_state() {
    let t = Two::new();
    let ann = person("Ann");
    let mut at_b = t.b.join(&lobby(), person("Bo")).unwrap();
    let _at_a = t.a.join(&lobby(), ann.clone()).unwrap();
    t.carry();
    told(&mut at_b);
    let state_told = |x: i32| {
        [ToBrowser::State {
            from: ann.id,
            d: json!(x),
        }]
    };

    t.a.say(&lobby(), ann.id, state(json!(1)));
    let lost = t.a.take_mail(t.now).unwrap();
    t.a.put_back(lost);
    t.carry();
    assert_eq!(told(&mut at_b), state_told(1));

    t.a.say(&lobby(), ann.id, state(json!(2)));
    let lost = t.a.take_mail(t.now).unwrap();
    t.a.say(&lobby(), ann.id, state(json!(3)));
    t.a.put_back(lost);
    t.carry();
    assert_eq!(told(&mut at_b), state_told(3));
}

/// Introduced with where they stand: it is not said a second time.
#[test]
fn a_state_the_introduction_carried_is_told_once() {
    let t = Two::new();
    let ann = person("Ann");
    let mut at_b = t.b.join(&lobby(), person("Bo")).unwrap();
    t.carry();
    told(&mut at_b);
    let _at_a = t.a.join(&lobby(), ann.clone()).unwrap();
    t.a.say(&lobby(), ann.id, state(json!(1)));
    t.carry();
    // The first envelope from `a` also makes `b` ask, and be answered.
    let states = told(&mut at_b)
        .iter()
        .filter(|frame| match frame {
            ToBrowser::State { .. } => true,
            ToBrowser::Join { member } => member.state.is_some(),
            _ => false,
        })
        .count();
    assert_eq!(states, 1);
}

#[test]
fn a_room_and_a_person_have_limits() {
    let hub = Hub::new(Uuid::new_v4());
    let user = Uuid::new_v4();
    let mut kept = Vec::new();
    for _ in 0..MAX_PER_USER {
        kept.push(hub.join(&lobby(), Member::new(user, "Ann")).unwrap());
    }
    let again = hub.join(&lobby(), Member::new(user, "Ann"));
    assert_eq!(again.unwrap_err(), Full::Person);
    while kept.len() < MAX_MEMBERS {
        kept.push(hub.join(&lobby(), person("x")).unwrap());
    }
    assert_eq!(hub.join(&lobby(), person("y")).unwrap_err(), Full::Room);
}

fn room(n: usize) -> RoomKey {
    RoomKey {
        room: format!("r{n}"),
        ..lobby()
    }
}

/// Another room's name is no way round a person's limit; leaving, once or
/// twice, gives one place back, and nobody else is held to it.
#[test]
fn a_person_has_one_limit_across_rooms() {
    let hub = Hub::new(Uuid::new_v4());
    let me = person("x");
    let again = || Member::new(me.user, "x");
    let _held: Vec<_> = (0..MAX_PER_USER_HERE - 1)
        .map(|n| hub.join(&room(n), again()).unwrap())
        .collect();
    let id = me.id;
    let _mine = hub.join(&room(100), me.clone()).unwrap();
    assert_eq!(hub.join(&room(101), again()).unwrap_err(), Full::Person);
    assert!(hub.join(&room(101), person("y")).is_ok());

    hub.leave(&room(100), id);
    hub.leave(&room(100), id);
    assert!(hub.join(&room(102), again()).is_ok());
    assert_eq!(hub.join(&room(103), again()).unwrap_err(), Full::Person);
}

/// A server holds so many connections, and a refused one leaves no room behind.
#[test]
fn a_server_has_a_limit() {
    let hub = Hub::new(Uuid::new_v4());
    let _held: Vec<_> = (0..MAX_CONNECTIONS)
        .map(|n| hub.join(&room(n), person("x")).unwrap())
        .collect();
    let refused = room(MAX_CONNECTIONS);
    assert_eq!(hub.join(&refused, person("y")).unwrap_err(), Full::Server);
    assert!(!hub.lock().rooms.contains_key(&refused));
}

/// A connection that stops reading is cut off with what it was given; the
/// others go on, and an empty room is forgotten.
#[test]
fn a_slow_reader_is_cut_off_and_an_empty_room_forgotten() {
    let hub = Hub::new(Uuid::new_v4());
    let (ann, slow, bo) = (person("Ann"), person("Slow"), person("Bo"));
    let _ann = hub.join(&lobby(), ann.clone()).unwrap();
    let mut slow_rx = hub.join(&lobby(), slow.clone()).unwrap();
    let mut bo_rx = hub.join(&lobby(), bo.clone()).unwrap();
    for i in 0..MEMBER_BUFFER + 1 {
        hub.say(&lobby(), ann.id, msg(json!(i)));
        told(&mut bo_rx);
    }
    assert_eq!(told(&mut slow_rx).len(), MEMBER_BUFFER);
    assert_eq!(
        slow_rx.try_recv(),
        Err(mpsc::error::TryRecvError::Disconnected)
    );
    hub.say(&lobby(), ann.id, msg(json!("on")));
    assert_eq!(told(&mut bo_rx).len(), 1);
    for id in [ann.id, slow.id, bo.id] {
        hub.leave(&lobby(), id);
    }
    assert!(hub.lock().rooms.is_empty());
}

/// Nothing is sent by a server nobody is on, so the feature costs nothing
/// where it is not used.
#[test]
fn an_empty_server_says_nothing() {
    let hub = Hub::new(Uuid::new_v4());
    hub.reattached(Instant::now());
    assert!(hub.take_mail(Instant::now()).is_none());
}
