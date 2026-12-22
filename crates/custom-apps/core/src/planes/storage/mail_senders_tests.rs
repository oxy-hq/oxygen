use super::*;

#[test]
fn an_address_or_a_whole_domain_is_taken_trimmed_and_lower_case() {
    for (raw, pattern) in [
        ("  AP@Vendor.com ", "ap@vendor.com"),
        ("*@Vendor.co.uk", "*@vendor.co.uk"),
        (
            "first.last+inv@mail.vendor.com",
            "first.last+inv@mail.vendor.com",
        ),
        ("someone@gmail.com", "someone@gmail.com"),
    ] {
        assert_eq!(parse_pattern(raw).as_deref(), Ok(pattern), "{raw}");
    }
}

#[test]
fn anything_else_is_refused() {
    for raw in [
        "",
        "*",
        "*@*",
        "*@",
        "ap@",
        "@vendor.com",
        "vendor.com",
        "a*p@vendor.com",
        "**@vendor.com",
        "ap@*.vendor.com",
        "ap@vendor",
        "ap@vendor..com",
        "ap@vendor.com.",
        "a p@vendor.com",
        "ap@ven dor.com",
        "a@b@vendor.com",
        "Pat <ap@vendor.com>",
        "ap@vendor.com,other@vendor.com",
    ] {
        assert_eq!(
            parse_pattern(raw),
            Err(PatternRefusal::Malformed),
            "{raw:?}"
        );
    }
    let long = format!("{}@vendor.com", "a".repeat(250));
    assert_eq!(parse_pattern(&long), Err(PatternRefusal::Malformed));
}

#[test]
fn a_public_mailbox_provider_cannot_be_allowed_as_a_whole_domain() {
    for domain in PUBLIC_PROVIDERS {
        let refusal = parse_pattern(&format!("*@{}", domain.to_uppercase())).expect_err(domain);
        assert_eq!(refusal, PatternRefusal::PublicProvider(domain.to_string()));
        assert!(refusal.to_string().contains("exact address"), "{refusal}");
    }
}

#[test]
fn senders_sit_outside_every_silo_of_the_app() {
    let app = Uuid::from_u128(9);
    for environment in [
        AppEnvironment::Production,
        AppEnvironment::Staging,
        AppEnvironment::Dev {
            handle: "a1".into(),
        },
    ] {
        let prefix = prefix(app, &environment);
        assert!(prefix.starts_with("customer-app-mail-senders/"), "{prefix}");
        let silo =
            oxy_shared::custom_apps_planes::storage::Silo::for_environment(app, &environment);
        let key = format!("{prefix}x.json");
        assert!(oxy_shared::custom_apps_planes::storage::validate_in(&silo, &key).is_err());
        assert_eq!(silo.relative(&key), None);
    }
}

#[tokio::test]
async fn a_sender_is_added_once_matched_and_removed() {
    let _state = super::super::tests::use_temp_state_dir();
    let (app, person) = (Uuid::new_v4(), Uuid::new_v4());
    let env = AppEnvironment::Staging;

    let Added::Stored(exact) = add(app, &env, "ap@vendor.com", person).await.unwrap() else {
        panic!("a new pattern is stored");
    };
    assert_eq!(exact.added_by, person);
    assert_eq!(
        add(app, &env, "ap@vendor.com", Uuid::new_v4())
            .await
            .unwrap(),
        Added::Unchanged
    );
    add(app, &env, "*@food.example", person).await.unwrap();
    let listed: Vec<String> = list(app, &env)
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.pattern)
        .collect();
    assert_eq!(listed, ["ap@vendor.com", "*@food.example"]);

    assert_eq!(
        matching(app, &env, "AP@Vendor.com").await.unwrap(),
        ["ap@vendor.com"]
    );
    assert_eq!(
        matching(app, &env, "billing@food.example").await.unwrap(),
        ["*@food.example"]
    );
    assert!(
        matching(app, &env, "other@vendor.com")
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        matching(app, &env, "x@sub.food.example")
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        matching(app, &AppEnvironment::Production, "ap@vendor.com")
            .await
            .unwrap()
            .is_empty(),
        "another environment's list is not this one's"
    );

    assert_eq!(
        remove(app, &env, exact.id).await.unwrap(),
        Some(exact.clone())
    );
    assert_eq!(remove(app, &env, exact.id).await.unwrap(), None);
    assert!(
        matching(app, &env, "ap@vendor.com")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn an_environment_lists_at_most_two_hundred() {
    let _state = super::super::tests::use_temp_state_dir();
    let (app, person) = (Uuid::new_v4(), Uuid::new_v4());
    let env = AppEnvironment::Staging;
    for n in 0..MAX_SENDERS_PER_ENVIRONMENT {
        add(app, &env, &format!("s{n}@vendor.com"), person)
            .await
            .unwrap();
    }
    assert_eq!(
        add(app, &env, "over@vendor.com", person).await.unwrap(),
        Added::Full
    );
    assert_eq!(
        add(app, &env, "s7@vendor.com", person).await.unwrap(),
        Added::Unchanged
    );
}

#[tokio::test]
async fn deleting_a_sandbox_or_the_app_takes_its_senders() {
    let _state = super::super::tests::use_temp_state_dir();
    let (app, person) = (Uuid::new_v4(), Uuid::new_v4());
    let sandbox = AppEnvironment::Dev {
        handle: "a1".into(),
    };
    add(app, &sandbox, "ap@vendor.com", person).await.unwrap();
    add(app, &AppEnvironment::Production, "ap@vendor.com", person)
        .await
        .unwrap();

    super::super::delete_environment_assets(app, &sandbox)
        .await
        .unwrap();
    assert!(list(app, &sandbox).await.unwrap().is_empty());
    assert_eq!(
        list(app, &AppEnvironment::Production).await.unwrap().len(),
        1
    );

    super::super::delete_app_assets(app).await.unwrap();
    assert!(
        list(app, &AppEnvironment::Production)
            .await
            .unwrap()
            .is_empty()
    );
}
