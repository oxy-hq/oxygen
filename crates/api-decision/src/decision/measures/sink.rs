//! One batch's simulated rows in an in-memory DuckDB, and the measures run over them.

use duckdb::types::Value;
use duckdb::{Connection, appender_params_from_iter};
use oxy_airlayer_compat::executor::duckdb::execute_on_connection;
use oxy_decision::frame::BatchShape;
use oxy_decision::metrics::MetricStep;
use oxy_decision::rows::{CellTotals, RowSink};

use super::{CANDIDATE, Compiled, MeasureRows, SCENARIO, Table};

pub struct DuckDbSink {
    conn: Connection,
    shape: BatchShape,
    tables: Vec<Table>,
    metrics: Vec<Compiled>,
}

impl DuckDbSink {
    /// A fresh in-memory database with one empty table per view.
    pub fn open(rows: &MeasureRows, shape: BatchShape) -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| format!("opening DuckDB: {e}"))?;
        if let Some(bytes) = rows.memory_limit {
            // Held to the run's share; what does not fit goes to a directory of its own,
            // which DuckDB removes when the batch's database closes. In a run's own
            // process the temp directory is the supervisor's scratch for that child, which
            // it removes however the child ends (`isolation::ScratchDir`).
            let mib = (bytes / (1024 * 1024)).max(1);
            let dir = std::env::temp_dir().join(format!("oxy-decision-{}", uuid::Uuid::new_v4()));
            let set = format!(
                "SET memory_limit = '{mib}MiB'; SET temp_directory = '{}';",
                dir.display().to_string().replace('\'', "''")
            );
            (conn.execute_batch(&set)).map_err(|e| format!("limiting DuckDB: {e}"))?;
        }
        for t in &rows.tables {
            let cols = (t.columns.iter()).map(|(c, _)| format!(", {} DOUBLE", quote(c)));
            let ddl = format!(
                "CREATE TABLE {} ({CANDIDATE} BIGINT, {SCENARIO} BIGINT{})",
                quote(&t.name),
                cols.collect::<String>()
            );
            (conn.execute_batch(&ddl)).map_err(|e| format!("creating `{}`: {e}", t.name))?;
        }
        Ok(Self {
            conn,
            shape,
            tables: rows.tables.clone(),
            metrics: rows.metrics.clone(),
        })
    }

    /// A DuckDB setting of this batch's database, as DuckDB reports it.
    #[cfg(test)]
    pub fn setting(&self, name: &str) -> String {
        self.conn
            .query_row(
                &format!("SELECT current_setting('{name}')::VARCHAR"),
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// One table's rows for this step.
    fn append(&self, t: &Table, step: &MetricStep<'_>) -> Result<(), String> {
        let cols = (t.columns.iter())
            .map(|(raw, src)| {
                column(step, src).ok_or_else(|| {
                    format!(
                        "column `{raw}` is read from `{src}`, which no output, state, input, \
                         attribute, parameter or action of the simulation has (map it in \
                         the metric's `columns:`)"
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut app = (self.conn.appender(&t.name)).map_err(|e| e.to_string())?;
        for row in 0..self.shape.rows() {
            let (c, s, _) = self.shape.parts(row);
            let values = [Value::BigInt(c as i64), Value::BigInt(s as i64)]
                .into_iter()
                .chain(cols.iter().map(|col| Value::Double(col[row])));
            (app.append_row(appender_params_from_iter(values))).map_err(|e| e.to_string())?;
        }
        app.flush().map_err(|e| e.to_string())
    }

    /// One metric's total per cell; every cell of the batch is present.
    fn totals(&self, m: &Compiled, out: &mut CellTotals) -> Result<(), String> {
        let ran = execute_on_connection(&self.conn, &m.sql, &m.params)
            .map_err(|e| format!("metric `{}`: {e}", m.metric))?;
        let empty = if m.empty_is_zero { 0.0 } else { f64::NAN };
        for c in 0..self.shape.candidates {
            for s in 0..self.shape.scenarios {
                (out.entry((c, s)).or_default()).insert(m.metric.clone(), empty);
            }
        }
        let [cand, scen, value] = &m.aliases;
        for r in &ran.rows {
            let key = |a: &str| r.get(a).and_then(|v| v.as_u64()).map(|v| v as usize);
            let (Some(c), Some(s)) = (key(cand), key(scen)) else {
                continue;
            };
            let v = r.get(value).and_then(|v| v.as_f64()).unwrap_or(empty);
            (out.entry((c, s)).or_default()).insert(m.metric.clone(), v);
        }
        Ok(())
    }
}

impl RowSink for DuckDbSink {
    fn step(&mut self, step: &MetricStep<'_>) -> Result<(), String> {
        for t in &self.tables {
            self.append(t, step)?;
        }
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<CellTotals, String> {
        let mut out = CellTotals::new();
        for m in &self.metrics {
            self.totals(m, &mut out)?;
        }
        Ok(out)
    }
}

/// A simulated name's column this step: `scope.name`, or a bare name looked up in the
/// order a bare metric name is (outputs, state, inputs, attributes, parameters, actions).
fn column<'a>(step: &MetricStep<'a>, src: &str) -> Option<&'a [f64]> {
    match src.split_once('.') {
        Some((scope, name)) => match scope {
            "outputs" => step.outputs.get(name),
            "state" => step.state.get(name),
            "inputs" => step.inputs.get(name),
            "attributes" => step.attributes.get(name),
            "parameters" => step.parameters.get(name),
            "action" | "actions" => step.actions.get(name),
            "causal" => step.causal.get(name),
            _ => None,
        },
        None => [
            step.outputs,
            step.state,
            step.inputs,
            step.attributes,
            step.parameters,
            step.actions,
        ]
        .into_iter()
        .find_map(|f| f.get(src)),
    }
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
