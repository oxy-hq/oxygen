//! The crew: what a manager does at `/orgs/{org}/frontline/*` (enrol,
//! suspend and reinstate, re-PIN, decide a worker's apps, enrol and switch
//! off kiosks), and what a worker does at the counter (PIN sign-in on an
//! enrolled kiosk, and its refusal anywhere else).
//!
//! Every manager write lands on a row of the asking persona's own
//! ([`Persona::target`]), so one persona's success never changes the next
//! one's answer. Every sign-in cell has a worker of its own, so no refused
//! attempt charges another cell's lockout budget.

use axum::http::StatusCode;
use oxy_api_frontline::frontline_devices::{
    KIOSK_COOKIE_NAME, NewDevice, bind_with_token, create, revoke,
};
use serde_json::{Value, json};
use uuid::Uuid;

use super::seed::{
    self, APP_ORG, Crew, ORG, ORG_SLUG, OTHER_ORG, PERSONAS, PIN, Persona, Rostered, STORE_A,
    T_DEVICE, T_UNBOUND_DEVICE, T_WORKER,
};
use super::{ANONYMOUS, Snapshot, World, http_callers, put, send, status};

type Req = (&'static str, &'static str, String, Option<Value>);

fn requests(mine: &Persona) -> Vec<Req> {
    let base = format!("/orgs/{ORG}/frontline");
    let worker = mine.target(T_WORKER);
    let device = mine.target(T_DEVICE);
    vec![
        ("GET workers", "GET", format!("{base}/workers"), None),
        (
            "POST enrol worker",
            "POST",
            format!("{base}/workers"),
            Some(
                json!({ "name": "New crew", "identifier": format!("enrol-{}", mine.n), "pin": PIN }),
            ),
        ),
        (
            "POST enrol worker with store-ops",
            "POST",
            format!("{base}/workers"),
            Some(json!({
                "name": "New crew",
                "identifier": format!("enrol-app-{}", mine.n),
                "pin": PIN,
                "apps": [APP_ORG.id],
            })),
        ),
        (
            "PUT worker apps (grant store-ops)",
            "PUT",
            format!("{base}/workers/{worker}/apps"),
            Some(json!({ "apps": [APP_ORG.id] })),
        ),
        (
            "POST worker pin",
            "POST",
            format!("{base}/workers/{worker}/pin"),
            Some(json!({ "pin": "5931" })),
        ),
        (
            "PATCH worker suspend",
            "PATCH",
            format!("{base}/workers/{worker}"),
            Some(json!({ "active": false })),
        ),
        (
            "PATCH worker reinstate",
            "PATCH",
            format!("{base}/workers/{worker}"),
            Some(json!({ "active": true })),
        ),
        ("GET devices", "GET", format!("{base}/devices"), None),
        (
            "POST device",
            "POST",
            format!("{base}/devices"),
            Some(json!({ "name": format!("parity kiosk {}", mine.n), "location_id": STORE_A })),
        ),
        (
            "PATCH device",
            "PATCH",
            format!("{base}/devices/{device}"),
            Some(json!({ "name": format!("renamed {}", mine.n) })),
        ),
        (
            "GET device apps",
            "GET",
            format!("{base}/devices/{device}/apps"),
            None,
        ),
        (
            "PUT device apps",
            "PUT",
            format!("{base}/devices/{device}/apps"),
            Some(json!({ "apps": [APP_ORG.id] })),
        ),
        (
            "POST device enrol-link",
            "POST",
            format!(
                "{base}/devices/{}/enrol-link",
                mine.target(T_UNBOUND_DEVICE)
            ),
            None,
        ),
        // A bound kiosk of the persona's own, re-enrolled before the DELETE
        // below revokes it (a revoked one would answer 409, not 200).
        (
            "POST device re-enrol",
            "POST",
            format!("{base}/devices/{device}/re-enrol"),
            None,
        ),
        (
            "DELETE device",
            "DELETE",
            format!("{base}/devices/{device}"),
            None,
        ),
        (
            "GET other org workers",
            "GET",
            format!("/orgs/{OTHER_ORG}/frontline/workers"),
            None,
        ),
    ]
}

pub(super) async fn cells(world: &World, snap: &mut Snapshot) {
    for who in http_callers() {
        // Anonymous is refused before any row is read; it names the first
        // persona's rows.
        let mine = PERSONAS
            .iter()
            .find(|p| p.key == who)
            .unwrap_or(&PERSONAS[0]);
        for (action, method, uri, body) in requests(mine) {
            let (code, _) = send(&world.flat, method, &uri, &world.headers(who), body).await;
            put(snap, "crew", who, action, status(code));
        }
    }
}

/// A sign-in cell: its own worker, the kiosk it stands at, the PIN typed.
struct Login {
    action: &'static str,
    n: u32,
    status: Crew,
    rostered: Rostered,
    kiosk: Kiosk,
    pin: &'static str,
}

#[derive(Clone, Copy)]
enum Kiosk {
    StoreA,
    StoreB,
    Unplaced,
    OtherOrg,
    Revoked,
    None,
}

const LOGINS: &[Login] = &[
    Login {
        action: "rostered at the kiosk's store",
        n: 901,
        status: Crew::Active,
        rostered: Rostered::StoreA,
        kiosk: Kiosk::StoreA,
        pin: PIN,
    },
    Login {
        action: "wrong pin",
        n: 902,
        status: Crew::Active,
        rostered: Rostered::StoreA,
        kiosk: Kiosk::StoreA,
        pin: "0000",
    },
    Login {
        action: "rostered at another store",
        n: 903,
        status: Crew::Active,
        rostered: Rostered::StoreB,
        kiosk: Kiosk::StoreA,
        pin: PIN,
    },
    Login {
        action: "org-wide position",
        n: 904,
        status: Crew::Active,
        rostered: Rostered::OrgWide,
        kiosk: Kiosk::StoreA,
        pin: PIN,
    },
    Login {
        action: "rostered nowhere",
        n: 905,
        status: Crew::Active,
        rostered: Rostered::Nowhere,
        kiosk: Kiosk::StoreA,
        pin: PIN,
    },
    Login {
        action: "suspended",
        n: 906,
        status: Crew::Suspended,
        rostered: Rostered::StoreA,
        kiosk: Kiosk::StoreA,
        pin: PIN,
    },
    Login {
        action: "no kiosk",
        n: 907,
        status: Crew::Active,
        rostered: Rostered::StoreA,
        kiosk: Kiosk::None,
        pin: PIN,
    },
    Login {
        action: "revoked kiosk",
        n: 908,
        status: Crew::Active,
        rostered: Rostered::StoreA,
        kiosk: Kiosk::Revoked,
        pin: PIN,
    },
    Login {
        action: "another org's kiosk",
        n: 909,
        status: Crew::Active,
        rostered: Rostered::StoreA,
        kiosk: Kiosk::OtherOrg,
        pin: PIN,
    },
    Login {
        action: "kiosk with no place",
        n: 910,
        status: Crew::Active,
        rostered: Rostered::StoreA,
        kiosk: Kiosk::Unplaced,
        pin: PIN,
    },
    Login {
        action: "store B kiosk, rostered at B",
        n: 911,
        status: Crew::Active,
        rostered: Rostered::StoreB,
        kiosk: Kiosk::StoreB,
        pin: PIN,
    },
];

/// The kiosk cookie of a freshly enrolled and bound tablet.
async fn kiosk(world: &World, org: Uuid, at: Option<Uuid>) -> (Uuid, String) {
    let (row, token) = create(
        &world.db,
        org,
        NewDevice {
            name: "Front counter",
            location_id: at,
            ..Default::default()
        },
    )
    .await
    .expect("create kiosk");
    let (_, cookie) = bind_with_token(&world.db, &token)
        .await
        .expect("bind kiosk");
    (row.id, format!("{KIOSK_COOKIE_NAME}={cookie}"))
}

/// The counter: sign-in, the kiosk probe, and binding. No persona: the
/// caller is the tablet.
pub(super) async fn kiosk_cells(world: &World, snap: &mut Snapshot) {
    let hash = oxy_authn::frontline::hash_pin(PIN).expect("hash pin");
    let (_, at_a) = kiosk(world, ORG, Some(STORE_A)).await;
    let (_, at_b) = kiosk(world, ORG, Some(seed::STORE_B)).await;
    let (_, unplaced) = kiosk(world, ORG, None).await;
    let (_, elsewhere) = kiosk(world, OTHER_ORG, None).await;
    let (revoked_id, revoked) = kiosk(world, ORG, Some(STORE_A)).await;
    assert!(revoke(&world.db, ORG, revoked_id).await.expect("revoke"));
    let cookie = |k: Kiosk| -> Option<String> {
        match k {
            Kiosk::StoreA => Some(at_a.clone()),
            Kiosk::StoreB => Some(at_b.clone()),
            Kiosk::Unplaced => Some(unplaced.clone()),
            Kiosk::OtherOrg => Some(elsewhere.clone()),
            Kiosk::Revoked => Some(revoked.clone()),
            Kiosk::None => None,
        }
    };

    for login in LOGINS {
        let identifier = format!("pin-{}", login.n);
        let w = seed::Worker {
            id: seed::login_worker(login.n),
            identifier: &identifier,
            status: login.status,
            at: login.rostered,
            hash: &hash,
        };
        seed::worker(&world.db, &w).await;
        let headers: Vec<(&str, String)> = cookie(login.kiosk)
            .map(|c| ("cookie", c))
            .into_iter()
            .collect();
        let (code, _) = send(
            &world.flat,
            "POST",
            "/frontline/login",
            &headers,
            Some(json!({ "org": ORG_SLUG, "identifier": identifier, "pin": login.pin })),
        )
        .await;
        put(
            snap,
            "kiosk",
            ANONYMOUS,
            &format!("login: {}", login.action),
            status(code),
        );
    }

    for (action, k) in [
        ("device probe: store A kiosk", Kiosk::StoreA),
        ("device probe: revoked kiosk", Kiosk::Revoked),
        ("device probe: no kiosk", Kiosk::None),
    ] {
        let headers: Vec<(&str, String)> = cookie(k).map(|c| ("cookie", c)).into_iter().collect();
        let (code, _) = send(&world.flat, "GET", "/frontline/device", &headers, None).await;
        put(snap, "kiosk", ANONYMOUS, action, status(code));
    }

    bind_cells(world, snap).await;
}

/// The enrol link opened on a tablet: the first submit binds, a second is a
/// dead link.
async fn bind_cells(world: &World, snap: &mut Snapshot) {
    let (_, token) = create(
        &world.db,
        ORG,
        NewDevice {
            name: "Back counter",
            location_id: Some(STORE_A),
            ..Default::default()
        },
    )
    .await
    .expect("create kiosk");
    for action in ["bind: first submit", "bind: link reused"] {
        let code = form_post(world, "/frontline/devices/bind", &format!("token={token}")).await;
        put(snap, "kiosk", ANONYMOUS, action, status(code));
    }
}

async fn form_post(world: &World, uri: &str, body: &str) -> StatusCode {
    use axum::body::Body;
    use axum::http::{Request, header};
    use tower::ServiceExt;
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body.to_string()))
        .expect("request");
    world
        .flat
        .clone()
        .oneshot(req)
        .await
        .expect("oneshot")
        .status()
}
