//! A property: a mutation that makes a query read one more table never yields
//! a `Sure` answer missing that table, or missing a table it read before.
//!
//! `proptest` is not in the workspace, so the cases come from a seeded
//! SplitMix64 generator: deterministic (the same cases every run, so never
//! flaky), and a failure names the seed and the SQL to replay.

use super::*;

/// A table the mutations add: how the SQL names it, the CTE name that spells
/// its last part, and the [`TableName`] it must be listed as. Last parts are
/// distinct, so a CTE named after one can only hide that same table.
struct Pooled {
    sql: &'static str,
    last: &'static str,
    name: (Option<&'static str>, Option<&'static str>, &'static str),
}

const POOL: &[Pooled] = &[
    Pooled {
        sql: "orders",
        last: "orders",
        name: (None, None, "orders"),
    },
    Pooled {
        sql: "public.customers",
        last: "customers",
        name: (None, Some("public"), "customers"),
    },
    Pooled {
        sql: "\"Sales\".\"Q1\"",
        last: "\"Q1\"",
        name: (None, Some("Sales"), "Q1"),
    },
    Pooled {
        sql: "Wh.Raw.Items",
        last: "items",
        name: (Some("wh"), Some("raw"), "items"),
    },
    Pooled {
        sql: "events",
        last: "events",
        name: (None, None, "events"),
    },
];

/// Starting queries, each `Sure`.
const BASES: &[&str] = &[
    "SELECT * FROM orders",
    "SELECT 1 AS one",
    "SELECT a FROM public.customers WHERE b > 1",
    "WITH x AS (SELECT * FROM events) SELECT * FROM x",
    "SELECT * FROM base_a JOIN base_b ON true",
];

/// `{q}` is the query so far, `{t}` the added table, `{c}` its CTE spelling,
/// `{n}` a counter that keeps aliases and CTE names unique.
const MUTATIONS: &[&str] = &[
    "SELECT * FROM ({q}) AS w{n} JOIN {t} AS j{n} ON true",
    "WITH c{n} AS (SELECT * FROM {t}) SELECT * FROM ({q}) AS w{n}, c{n}",
    "WITH c{n} AS (SELECT * FROM {t}) SELECT * FROM ({q}) AS w{n}",
    "SELECT * FROM ({q}) AS w{n} WHERE EXISTS (SELECT 1 FROM {t})",
    "SELECT * FROM ({q}) AS w{n} WHERE 1 IN (SELECT 1 FROM {t})",
    "SELECT (SELECT count(*) FROM {t}) AS s{n}, w{n}.* FROM ({q}) AS w{n}",
    "SELECT * FROM {t} UNION ALL SELECT * FROM ({q}) AS w{n}",
    "SELECT * FROM ({q}) AS w{n} UNION SELECT * FROM {t}",
    "SELECT * FROM ({q}) AS w{n} CROSS JOIN LATERAL (SELECT * FROM {t}) AS l{n}",
    "WITH {c} AS (SELECT * FROM {t}) SELECT * FROM ({q}) AS w{n}, {c}",
    "SELECT * FROM (WITH {c} AS (SELECT 1 AS one) SELECT * FROM {c}) AS a{n}, ({q}) AS w{n}, {t}",
    "WITH RECURSIVE r{n} AS (SELECT 1 AS k UNION ALL SELECT k + 1 FROM r{n} JOIN {t} AS z{n} ON true WHERE k < 3) SELECT * FROM ({q}) AS w{n}, r{n}",
    "SELECT * FROM ({q}) AS w{n} ORDER BY (SELECT 1 FROM {t} LIMIT 1)",
    "SELECT coalesce((SELECT 1 FROM {t} LIMIT 1), 0) AS f{n} FROM ({q}) AS w{n}",
    "SELECT * FROM (({q}) AS w{n} JOIN {t} AS j{n} ON true)",
    "SELECT count(*) FROM ({q}) AS w{n} HAVING count(*) > (SELECT count(*) FROM {t})",
];

const DIALECTS: &[ParseDialect] = &[
    ParseDialect::Postgres,
    ParseDialect::Generic,
    ParseDialect::DuckDb,
];

const SEEDS: u64 = 120;
const DEPTH: usize = 4;

/// SplitMix64: a fixed, dependency-free stream of numbers from a seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[(self.next() % from.len() as u64) as usize]
    }
}

fn expected(pooled: &Pooled) -> TableName {
    let (catalog, schema, table) = pooled.name;
    TableName {
        catalog: catalog.map(str::to_string),
        schema: schema.map(str::to_string),
        table: table.to_string(),
    }
}

/// The mutated SQL, the table it adds, and which mutation it applied.
fn mutate(rng: &mut Rng, query: &str, n: usize) -> (String, TableName, usize) {
    let pooled = rng.pick(POOL);
    let which = (rng.next() % MUTATIONS.len() as u64) as usize;
    let sql = MUTATIONS[which]
        .replace("{q}", query)
        .replace("{t}", pooled.sql)
        .replace("{c}", pooled.last)
        .replace("{n}", &n.to_string());
    (sql, expected(pooled), which)
}

fn tables_of(answer: &ReadTables) -> Option<&[TableName]> {
    match answer {
        ReadTables::Sure { tables, .. } => Some(tables),
        ReadTables::Unsure(_) => None,
    }
}

/// One seed: a base query mutated `DEPTH` times, checked after each step.
/// Marks each mutation it applies in `used`; returns how many answers were
/// `Sure`.
fn run_seed(seed: u64, dialect: ParseDialect, used: &mut [bool]) -> usize {
    let mut rng = Rng(seed);
    let mut query = rng.pick(BASES).to_string();
    let mut before = read_tables(dialect, &query);
    let mut sure = usize::from(tables_of(&before).is_some());
    for n in 0..DEPTH {
        let (next, added, which) = mutate(&mut rng, &query, n);
        used[which] = true;
        let after = read_tables(dialect, &next);
        if let Some(tables) = tables_of(&after) {
            sure += 1;
            assert!(
                tables.contains(&added),
                "seed {seed} {dialect:?}: Sure without the added {added:?}\n{next}\n{tables:?}"
            );
            for kept in tables_of(&before).unwrap_or_default() {
                assert!(
                    tables.contains(kept),
                    "seed {seed} {dialect:?}: Sure without {kept:?}, read before\n{next}\n{tables:?}"
                );
            }
        }
        (query, before) = (next, after);
    }
    sure
}

#[test]
fn adding_a_relation_never_yields_sure_without_it() {
    let mut used = vec![false; MUTATIONS.len()];
    for &dialect in DIALECTS {
        let mut sure = 0;
        for seed in 0..SEEDS {
            sure += run_seed(seed, dialect, &mut used);
        }
        // Every mutation is a shape the walker reads, so the property must be
        // checked against real answers, not passed by answering Unsure.
        let total = SEEDS as usize * (DEPTH + 1);
        assert_eq!(sure, total, "{dialect:?}: only {sure} of {total} were Sure");
    }
    let unused: Vec<&str> = MUTATIONS
        .iter()
        .zip(&used)
        .filter(|(_, used)| !**used)
        .map(|(m, _)| *m)
        .collect();
    assert!(unused.is_empty(), "mutations never applied: {unused:?}");
}
