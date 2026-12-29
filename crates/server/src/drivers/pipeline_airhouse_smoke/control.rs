//! The control task against a real Airhouse and Postgres, and the metadata
//! option under the app writer's one-schema grant.

use super::*;

// ── 4. The control task: reset and rewind against Airhouse and Postgres ──

impl Smoke {
    /// The fence row's epoch of `resource`, read as the loader.
    async fn fence_epoch(&self, pipeline: &str, resource: &str) -> Option<i64> {
        let c = self.as_loader().await;
        scalar(
            &c,
            &format!(
                "SELECT CAST(epoch AS VARCHAR) FROM \"{}\".\"_aw_fence__{pipeline}\" \
                 WHERE resource = '{resource}'",
                self.dataset
            ),
        )
        .await
        .map(|s| s.parse().unwrap())
    }

    /// The pipeline's rows in the page ledger.
    async fn ledger_rows(&self, pipeline: &str) -> i64 {
        let c = self.as_loader().await;
        let sql = format!(
            "SELECT CAST(count(*) AS VARCHAR) FROM \"{}\"._aw_pipeline_pages \
             WHERE pipeline = '{pipeline}'",
            self.dataset
        );
        scalar(&c, &sql).await.unwrap().parse().unwrap()
    }

    /// The `events` row of `acme`, after asserting its epoch is the fence's.
    async fn same_epoch_both_sides(
        &self,
        pref: &PipelineRef,
        when: &str,
    ) -> agentic_airway::pages::state::ResourceRow {
        let row = load_resource(&self.db, self.workspace_id, pref, "events")
            .await
            .unwrap();
        let fence = self.fence_epoch("acme", "events").await;
        eprintln!("{when}: fence {fence:?}, postgres {}", row.epoch);
        assert_eq!(fence, Some(row.epoch), "{when}");
        row
    }

    fn resolved(
        &self,
        spec: &PipelineSpec,
    ) -> oxy_api_custom_apps_functions::pipeline_source::ResolvedPipeline {
        oxy_api_custom_apps_functions::pipeline_source::ResolvedPipeline {
            workspace_id: self.workspace_id,
            app_slug: self.dsn.app_slug.clone(),
            environment: oxy_surface_core::custom_app_environment::AppEnvironment::Production,
            spec: spec.clone(),
            source_function: "pull-acme".into(),
            source_timeout: std::time::Duration::from_secs(300),
        }
    }

    /// Queue a control request over the real queue and carry it out with the
    /// real fence: the executor's steps 3 to 6.
    async fn control(
        &self,
        spec: &PipelineSpec,
        action: agentic_core::pipeline_task::PipelineControlAction,
        (resources, cursor): (&[String], Option<&Value>),
    ) -> Result<&'static str, String> {
        use agentic_runtime::pipeline_control_store as control;
        let new = control::NewControl {
            workspace_id: self.workspace_id,
            app_id: self.app_id,
            environment: "production",
            pipeline: "acme",
            action,
            trigger: "manual",
            resources,
            cursor,
            source_function: "pull-acme",
        };
        let queue = crate::runtime_host::task_queue();
        let control::ControlStart::Queued(id) =
            control::start_control_run(&self.db, queue.as_ref(), new)
                .await
                .expect("queue the request")
        else {
            panic!("a control run is already live");
        };
        let request = control::read_control(&self.db, id).await.unwrap().unwrap();
        crate::drivers::pipeline_control::carry_out(
            &self.db,
            &request,
            &self.resolved(spec),
            &self.fence(),
            action,
        )
        .await
        .map_err(|f| f.text())
    }
}

/// A real reset and a real rewind through the control executor's steps: after
/// each, every touched resource's fence epoch equals its Postgres epoch; a
/// reset drops the tables and the pipeline's ledger rows, a rewind keeps them
/// and moves the cursor; a page from before either is refused.
#[tokio::test]
#[ignore]
async fn smoke_a_control_task_keeps_the_fence_and_postgres_equal() {
    use agentic_core::pipeline_task::PipelineControlAction;
    let s = Smoke::new("acme-control").await;
    let spec = spec(json!({ "events": { "disposition": "append" } }));
    let (source, loader) = (Source::default(), s.loader().await);
    let runs = Runs::new("events", 1, 0);
    source.push("events", rows(0..3), json!({ "at": 3 }), false);
    let end = s
        .run(
            &spec,
            (&source, &loader, &runs),
            &s.task("acme", "events", Uuid::new_v4(), 1, 0),
        )
        .await;
    assert!(matches!(end, PageEnd::RunSucceeded { .. }), "{end:?}");
    let (page, schema) = loader.last.lock().unwrap().clone().unwrap();
    let pref = PipelineRef::new(s.app_id, "production", "acme");
    assert_eq!(s.fence_epoch("acme", "events").await, Some(0));

    // Reset.
    let all = vec!["events".to_string()];
    let code = s
        .control(&spec, PipelineControlAction::Reset, (&all, None))
        .await
        .expect("reset");
    assert_eq!(code, "reset");
    let row = s.same_epoch_both_sides(&pref, "after reset").await;
    assert_eq!(row.epoch, 1);
    assert!(row.schema.is_none() && row.cursor("events").is_none());
    assert!(
        !s.table_exists(&s.dataset, "events").await,
        "the table is dropped"
    );
    assert_eq!(
        s.ledger_rows("acme").await,
        0,
        "the reset clears the ledger"
    );
    let stale = loader.inner.load(&page, &schema).await.expect("load");
    assert!(matches!(stale, PageOutcome::Superseded { .. }), "{stale:?}");

    // A page at the new epoch loads, then a rewind to a cursor.
    let runs = Runs::new("events", 2, 1);
    source.push("events", rows(0..2), json!({ "at": 2 }), false);
    let end = s
        .run(
            &spec,
            (&source, &loader, &runs),
            &s.task("acme", "events", Uuid::new_v4(), 1, 1),
        )
        .await;
    assert!(matches!(end, PageEnd::RunSucceeded { .. }), "{end:?}");
    let cursor = json!({ "at": 1 });
    let code = s
        .control(&spec, PipelineControlAction::Rewind, (&all, Some(&cursor)))
        .await
        .expect("rewind");
    assert_eq!(code, "rewound");
    let row = s.same_epoch_both_sides(&pref, "after rewind").await;
    assert_eq!(row.epoch, 2);
    assert_eq!(row.cursor("events"), Some(cursor));
    assert!(row.schema.is_some(), "a rewind keeps the schema");
    assert_eq!(s.count("events").await, 2, "a rewind keeps the rows");
}

/// The app writer's own credential (`mint_for_app`): a Writer on the dataset
/// alone, with no `_raw` sibling.
struct AppWriterDsn {
    workspace_id: Uuid,
    app_slug: String,
    schema: String,
}

#[async_trait]
impl agentic_airway::CredentialProvider for AppWriterDsn {
    async fn connection_string(&self) -> Result<String, String> {
        let endpoint = airhouse::wire_endpoint().ok_or("no wire endpoint")?;
        let cred = airhouse::token_broker()
            .ok_or("no broker")?
            .mint_for_app(
                self.workspace_id,
                &self.app_slug,
                &self.schema,
                airhouse::UserRole::Writer,
                airhouse::DEFAULT_INTERNAL_TTL,
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(oxy_workspace_runtime::connector::pg_wire_dsn(
            &cred.username,
            &cred.password,
            &endpoint.host,
            endpoint.port,
            &cred.tenant,
        ))
    }
}

/// `with_metadata_in_dataset(true)` under a grant of one schema, the app
/// writer's (§6.1): what loads and what is refused. An `append` page needs
/// only the dataset (ledger, fence, tables). A `replacing` page and a reset's
/// drop also need the `_raw` sibling, which is why the loader's mint asks for
/// both schemas.
#[tokio::test]
#[ignore]
async fn smoke_the_metadata_option_under_a_one_schema_grant() {
    let s = Smoke::new("acme-one").await;
    let provider = Arc::new(AppWriterDsn {
        workspace_id: s.workspace_id,
        app_slug: "acme-one".into(),
        schema: s.dataset.clone(),
    });
    let cred = airhouse::token_broker()
        .unwrap()
        .mint_for_app(
            s.workspace_id,
            "acme-one",
            &s.dataset,
            airhouse::UserRole::Writer,
            airhouse::DEFAULT_INTERNAL_TTL,
        )
        .await
        .unwrap();
    eprintln!("app writer write_schemas = {:?}", cred.write_schemas);
    assert_eq!(cred.write_schemas, Some(vec![s.dataset.clone()]));
    let dsn = provider.connection_string().await.unwrap();
    let loader = Recording {
        inner: AirhouseLoader::new(&dsn, &s.dataset, provider.clone()),
        last: Mutex::default(),
    };
    let spec = spec(json!({
        "events": { "disposition": "append" },
        "people": { "disposition": "replacing", "primaryKey": ["id"] }
    }));
    let source = Source::default();
    source.push("events", rows(0..3), json!({ "at": 3 }), false);
    source.push("people", rows(0..2), json!({ "at": 2 }), false);
    let runs = Runs::new("events", 1, 0);
    let run_id = Uuid::new_v4();
    let end = s
        .run(
            &spec,
            (&source, &loader, &runs),
            &s.task("acme", "events", run_id, 1, 0),
        )
        .await;
    eprintln!("append page, one-schema grant: {end:?}");
    assert!(matches!(end, PageEnd::Committed { .. }), "{end:?}");
    assert_eq!(s.count("events").await, 3);
    let end = s
        .run(
            &spec,
            (&source, &loader, &runs),
            &s.task("acme", "people", run_id, 1, 0),
        )
        .await;
    eprintln!("replacing page, one-schema grant: {end:?}");
    for table in ["_aw_compaction_manifest", "_aw_table_watermarks"] {
        let there = s.table_exists(&s.dataset, table).await;
        eprintln!("{table} in the dataset: {there}");
        assert!(
            !there,
            "only a replacing page writes it, and that page needs `_raw` first"
        );
    }
    assert!(
        !matches!(end, PageEnd::RunSucceeded { .. }),
        "a replacing page needs `_raw`, outside a one-schema grant: {end:?}"
    );
    let fence = AirhouseFence::new(&s.dataset, provider);
    let raised = fence
        .raise(
            "acme",
            &[FenceRaise {
                resource: "events".into(),
                epoch: 1,
            }],
            true,
        )
        .await;
    eprintln!("fence raise, one-schema grant: {raised:?}");
    assert!(raised.is_ok(), "the raise needs only the dataset");
    let dropped = fence.drop_tables(&["events".into()]).await;
    eprintln!("drop_tables, one-schema grant: {dropped:?}");
    assert!(
        dropped.as_ref().is_err_and(|e| e.contains("_raw")),
        "Airway's drop reaches into `_raw` too, so a reset needs the loader's two-schema \
         grant: {dropped:?}"
    );
}
