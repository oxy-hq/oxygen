//! The file and batch helpers the run-output types use. `load_result` came
//! from `oxy::connector::utils`, the rest from `oxy::utils`, in domain S7.

use std::{fs::File, path::Path};

use arrow::{array::RecordBatch, datatypes::SchemaRef, error::ArrowError, ipc::reader::FileReader};

/// How many rows a result table shows before it is truncated.
pub const MAX_DISPLAY_ROWS: usize = 100;

pub fn truncate_datasets(
    batches: &Vec<RecordBatch>,
    max_display_rows: Option<usize>,
) -> (Vec<RecordBatch>, bool) {
    let max_rows = max_display_rows.unwrap_or(MAX_DISPLAY_ROWS);
    if !batches.is_empty() && batches[0].num_rows() > max_rows {
        return (vec![batches[0].slice(0, max_rows)], true);
    }
    (batches.to_vec(), false)
}

pub fn create_parent_dirs<P: AsRef<Path>>(path: P) -> std::io::Result<()> {
    if let Some(parent) = path.as_ref().parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

pub fn get_file_stem<P: AsRef<Path>>(path: P) -> String {
    path.as_ref()
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or(path.as_ref().to_string_lossy().to_string())
}

/// Read back an Arrow IPC result file a query wrote.
pub fn load_result(file_path: &str) -> anyhow::Result<(Vec<RecordBatch>, SchemaRef)> {
    let file = File::open(file_path).map_err(|_| {
      anyhow::Error::msg("Executed query did not generate a valid output file. If you are using an agent to generate the query, consider giving it a shorter prompt.".to_string())
  })?;
    let reader = FileReader::try_new(file, None)?;
    let schema = reader.schema();
    // Collect results and handle potential errors
    let batches: Result<Vec<RecordBatch>, ArrowError> = reader.collect();
    let batches = batches?;

    Ok((batches, schema))
}
