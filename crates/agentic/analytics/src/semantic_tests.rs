use super::*;

fn catalog(view_yamls: &[&str]) -> SemanticCatalog {
    let views = view_yamls
        .iter()
        .map(|yaml| airlayer_compat::parse_view_yaml(yaml).unwrap())
        .collect();
    let layer = oxy_airlayer_compat::SemanticLayer::new(views, None);
    let engine = oxy_airlayer_compat::SemanticEngine::from_semantic_layer(layer, duckdb()).unwrap();
    SemanticCatalog::from_engine(engine)
}

fn duckdb() -> oxy_airlayer_compat::DatasourceDialectMap {
    oxy_airlayer_compat::DatasourceDialectMap::with_default(oxy_airlayer_compat::Dialect::DuckDB)
}

/// A view named `name` over `source` (its `table:` or `sql:` line), with
/// `meta` lines under `meta:`.
fn view(name: &str, source: &str, meta: &str) -> String {
    format!(
        "name: {name}\ndescription: d\n{source}\ndatasource: warehouse\n{meta}\
         dimensions:\n  - name: business_date\n    type: date\n    expr: toDate(business_date)\n"
    )
}

const DECLARED: &str = "meta:\n  freshness_watermark_column: [\"business_date\"]\n  \
                        freshness_expected_cadence: [\"several times daily\"]\n";

#[test]
fn a_declared_watermark_is_read_through_its_dimension() {
    let cat = catalog(&[&view("sales_daily", "table: shop.sales", DECLARED)]);
    assert_eq!(
        cat.freshness_targets(),
        [FreshnessTarget {
            view: "sales_daily".into(),
            table: "shop.sales".into(),
            datasource: Some("warehouse".into()),
            watermark_expr: "toDate(business_date)".into(),
            expected_cadence: Some("several times daily".into()),
        }]
    );
}

#[test]
fn a_declared_column_no_dimension_names_is_read_as_written() {
    let meta = "meta:\n  freshness_watermark_column: [\"loaded_at\"]\n";
    let targets = catalog(&[&view("sales", "table: sales", meta)]).freshness_targets();
    assert_eq!(targets[0].watermark_expr, "loaded_at");
    assert_eq!(targets[0].expected_cadence, None);
}

/// The hint is opt-in: a date dimension alone declares nothing.
#[test]
fn a_view_that_declares_nothing_is_left_out() {
    let blank = "meta:\n  freshness_watermark_column: [\" \"]\n";
    for meta in ["", blank] {
        let cat = catalog(&[&view("sales", "table: sales", meta)]);
        assert_eq!(cat.freshness_targets(), [], "{meta:?}");
    }
}

#[test]
fn a_view_defined_by_sql_is_left_out() {
    let cat = catalog(&[&view("sales", "sql: SELECT * FROM t", DECLARED)]);
    assert_eq!(cat.freshness_targets(), []);
}

#[test]
fn targets_are_one_per_table_in_view_order() {
    let cat = catalog(&[
        &view("zeta", "table: a", DECLARED),
        &view("alpha", "table: b", DECLARED),
        &view("zeta_again", "table: a", DECLARED),
    ]);
    let names: Vec<String> = cat
        .freshness_targets()
        .into_iter()
        .map(|t| t.view)
        .collect();
    assert_eq!(names, ["alpha", "zeta"]);
}

/// The demo project's model loads through the path a run loads it by, and a
/// measure in it compiles.
#[test]
fn the_demo_projects_model_loads_and_compiles() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../examples/semantics");
    let paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", dir.display()))
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "yml"))
        .collect();
    let cat = SemanticCatalog::load_files(&paths, duckdb()).expect("the demo model loads");

    let view = cat
        .engine()
        .views()
        .iter()
        .find(|v| v.measures_list().iter().any(|m| m.name == "set_count"))
        .expect("a view defines set_count");
    let request = oxy_airlayer_compat::engine::query::QueryRequest {
        measures: vec![format!("{}.set_count", view.name)],
        dimensions: vec![format!("{}.exercise", view.name)],
        ..Default::default()
    };
    let sql = cat.engine().compile_query(&request).unwrap().sql;
    assert!(sql.to_uppercase().contains("GROUP BY"), "{sql}");
}
