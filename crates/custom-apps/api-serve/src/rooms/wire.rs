//! What travels: [`FromBrowser`] and [`ToBrowser`] on a socket, [`Envelope`]
//! between servers. Limits are here so both ends of a frame agree on them.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// The rooms' path under an app's root, before the room's name.
pub const ROOMS_PATH: &str = "__oxy/rooms/";
/// The channel servers `NOTIFY` each other on.
pub const NOTIFY_CHANNEL: &str = "oxy_app_rooms";
/// The version of [`Envelope`]; a server skips what it does not know.
pub const ENVELOPE_VERSION: u8 = 1;

/// The most bytes one message's data, or one person's state, may be as JSON.
pub const MAX_DATA_BYTES: usize = 1024;
/// The most bytes one browser frame may be: the data and its wrapper.
pub const MAX_FRAME_BYTES: usize = MAX_DATA_BYTES + 256;
/// The most bytes one envelope may be. Postgres refuses a `NOTIFY` payload of
/// 8000 bytes or more.
pub const MAX_ENVELOPE_BYTES: usize = 7800;
/// The longest a room's name may be.
pub const MAX_ROOM_NAME: usize = 64;
/// The longest a person's name is sent as, in characters.
const MAX_PERSON_NAME: usize = 80;

/// A room: one name in one app's environment. Staging never meets production.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RoomKey {
    pub app: Uuid,
    pub env: String,
    pub room: String,
}

/// A name a room may have: letters, digits, `-`, `_`, `:` and `.`.
pub fn is_room_name(name: &str) -> bool {
    (1..=MAX_ROOM_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'))
}

/// One connection in a room. `user` and `name` are the session's, never what
/// the browser said; one person with two tabs is two members of one `user`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub id: Uuid,
    pub user: Uuid,
    pub name: String,
    /// The last state it set: late arrivals are told it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
}

impl Member {
    pub fn new(user: Uuid, name: &str) -> Self {
        Self {
            id: Uuid::new_v4(),
            user,
            name: name.chars().take(MAX_PERSON_NAME).collect(),
            state: None,
        }
    }
}

/// What a browser may send.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
pub enum FromBrowser {
    /// To everyone else here now. Not kept: who joins later never sees it.
    Msg { d: Value },
    /// What is true of me now. Only the newest matters, so another
    /// server may skip some; who joins later is told the last.
    State { d: Value },
    /// How far away are you? Answered to this browser alone, with its `n`.
    /// It cannot see the protocol's own pings.
    Ping { n: u32 },
}

/// Why a browser's frame was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadFrame {
    Unreadable,
    TooLarge,
}

/// Read one browser frame.
pub fn read_browser(text: &str) -> Result<FromBrowser, BadFrame> {
    if text.len() > MAX_FRAME_BYTES {
        return Err(BadFrame::TooLarge);
    }
    let frame: FromBrowser = serde_json::from_str(text).map_err(|_| BadFrame::Unreadable)?;
    // Measured as it will be sent: re-encoding may be longer than what came.
    match &frame {
        FromBrowser::Msg { d } | FromBrowser::State { d }
            if d.to_string().len() > MAX_DATA_BYTES =>
        {
            Err(BadFrame::TooLarge)
        }
        _ => Ok(frame),
    }
}

/// What a browser is told.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum ToBrowser {
    /// First, once: which member you are, and who is here, you included.
    Open {
        you: Uuid,
        members: Vec<Member>,
    },
    Join {
        member: Member,
    },
    Leave {
        id: Uuid,
    },
    Msg {
        from: Uuid,
        d: Value,
    },
    State {
        from: Uuid,
        d: Value,
    },
    /// The answer to a ping.
    Pong {
        n: u32,
    },
}

/// One thing a server tells the others.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "lowercase")]
pub enum Item {
    /// This member is with me. Said on joining and in answer to an `Ask`, so
    /// hearing it twice changes nothing.
    Here {
        room: RoomKey,
        member: Member,
    },
    Gone {
        room: RoomKey,
        id: Uuid,
    },
    /// Who is with you in this room?
    Ask {
        room: RoomKey,
    },
    Msg {
        room: RoomKey,
        from: Uuid,
        d: Value,
    },
    State {
        room: RoomKey,
        from: Uuid,
        d: Value,
    },
}

impl Item {
    /// Whether losing it would leave another server wrong about who is here.
    pub fn is_roster(&self) -> bool {
        matches!(
            self,
            Item::Here { .. } | Item::Gone { .. } | Item::Ask { .. }
        )
    }
}

/// What one server sends the others in one go. An empty one says "still here".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u8,
    pub server: Uuid,
    /// Counts up. `NOTIFY` folds equal payloads of one transaction into one,
    /// and this keeps every envelope different.
    pub n: u64,
    pub items: Vec<Item>,
}

/// Pack `items`, in order, into as few envelopes under [`MAX_ENVELOPE_BYTES`]
/// as they fit, numbering them from `n`. Always at least one.
pub fn pack(server: Uuid, n: &mut u64, items: &[Item]) -> Vec<String> {
    let mut envelope = |body: &[String]| {
        *n += 1;
        format!(
            r#"{{"v":{ENVELOPE_VERSION},"server":"{server}","n":{n},"items":[{}]}}"#,
            body.join(",")
        )
    };
    // The wrapper at its longest: a 20-digit count.
    const WRAPPER: usize = 96;
    let (mut out, mut body, mut size) = (Vec::new(), Vec::new(), WRAPPER);
    for item in items {
        let Ok(text) = serde_json::to_string(item) else {
            continue;
        };
        if !body.is_empty() && size + text.len() + 1 > MAX_ENVELOPE_BYTES {
            out.push(envelope(&body));
            body.clear();
            size = WRAPPER;
        }
        size += text.len() + 1;
        body.push(text);
    }
    if !body.is_empty() || out.is_empty() {
        out.push(envelope(&body));
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_room_name_is_short_and_plain() {
        for good in ["lobby", "order:42", "a.b_c-D"] {
            assert!(is_room_name(good), "{good}");
        }
        let long = "a".repeat(MAX_ROOM_NAME + 1);
        for bad in ["", "a b", "a/b", "é", long.as_str()] {
            assert!(!is_room_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_browser_frame_is_a_message_or_a_state_of_bounded_size() {
        assert_eq!(
            read_browser(r#"{"t":"msg","d":[1,2]}"#),
            Ok(FromBrowser::Msg { d: json!([1, 2]) })
        );
        assert_eq!(
            read_browser(r#"{"t":"state","d":{"x":1}}"#),
            Ok(FromBrowser::State { d: json!({"x": 1}) })
        );
        assert_eq!(
            read_browser(r#"{"t":"ping","n":7}"#),
            Ok(FromBrowser::Ping { n: 7 })
        );
        // Nobody says who they are, or speaks for somebody else.
        for bad in [
            "",
            "[]",
            r#"{"t":"open"}"#,
            r#"{"t":"msg"}"#,
            r#"{"t":"ping"}"#,
            r#"{"t":"ping","n":1,"d":"x"}"#,
            r#"{"t":"msg","d":1,"from":"x"}"#,
        ] {
            assert_eq!(read_browser(bad), Err(BadFrame::Unreadable), "{bad}");
        }
        let big = json!({ "t": "msg", "d": "x".repeat(MAX_DATA_BYTES) }).to_string();
        assert_eq!(read_browser(&big), Err(BadFrame::TooLarge));
    }

    /// The largest items there can be still fit, and every one arrives once,
    /// in order.
    #[test]
    fn envelopes_fit_a_notify_and_lose_nothing() {
        let room = RoomKey {
            app: Uuid::new_v4(),
            env: "dev-abcdefghijkl".into(),
            room: "r".repeat(MAX_ROOM_NAME),
        };
        let mut member = Member::new(Uuid::new_v4(), &"😀".repeat(200));
        member.state = Some(json!("s".repeat(MAX_DATA_BYTES - 2)));
        let items: Vec<Item> = (0..40)
            .map(|_| Item::Here {
                room: room.clone(),
                member: Member {
                    id: Uuid::new_v4(),
                    ..member.clone()
                },
            })
            .collect();
        let mut n = u64::MAX - 100;
        let packed = pack(Uuid::new_v4(), &mut n, &items);
        assert!(packed.len() > 1);
        assert!(packed.iter().all(|p| p.len() <= MAX_ENVELOPE_BYTES));
        let read: Vec<Item> = packed
            .iter()
            .flat_map(|p| serde_json::from_str::<Envelope>(p).unwrap().items)
            .collect();
        assert_eq!(read, items);
    }

    #[test]
    fn nothing_to_say_is_still_one_envelope() {
        let mut n = 0;
        let packed = pack(Uuid::new_v4(), &mut n, &[]);
        assert_eq!(packed.len(), 1);
        let read: Envelope = serde_json::from_str(&packed[0]).unwrap();
        assert!(read.items.is_empty());
        assert_eq!(read.n, 1);
    }
}
