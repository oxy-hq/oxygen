//! One read row's text cells, parsed back to the values the store wrote.
//!
//! Every cell came through `CAST(… AS VARCHAR)` (timestamps through `epoch_us`), so a float
//! parses back `to_bits`-equal and an instant is exact microseconds. A cell that will not
//! parse, or a `NULL` where the writer never writes one, is a fault in stored data: it is
//! refused, never guessed, since a retry reads the same row.

use oxy_airdynamic::ports::PortError;
use std::str::FromStr;
use uuid::Uuid;

/// One row of a read named `what`.
pub(in crate::store) struct Row<'a> {
    pub what: &'static str,
    pub cells: &'a [Option<String>],
}

/// A fault in stored data. The text names the read and the column only: the cell is the
/// org's, so it is logged at the site (`detail`) and never put in the error.
fn fault(what: &str, i: usize, why: &str) -> PortError {
    PortError::Refused(format!("airdynamic {what}: column {i} {why}"))
}

fn bad_cell(what: &str, i: usize, why: &str, detail: &dyn std::fmt::Debug) -> PortError {
    tracing::warn!(
        read = what,
        column = i,
        ?detail,
        "airdynamic stored cell: {why}"
    );
    fault(what, i, why)
}

impl<'a> Row<'a> {
    pub fn new(what: &'static str, cells: &'a [Option<String>]) -> Self {
        Self { what, cells }
    }

    /// The cell's text, or `None` for `NULL`.
    pub fn opt(&self, i: usize) -> Result<Option<&'a str>, PortError> {
        match self.cells.get(i) {
            Some(c) => Ok(c.as_deref()),
            None => Err(fault(self.what, i, "is missing")),
        }
    }

    /// The cell's text; `NULL` is a fault.
    pub fn text(&self, i: usize) -> Result<&'a str, PortError> {
        self.opt(i)?.ok_or_else(|| fault(self.what, i, "is NULL"))
    }

    fn parse<T: FromStr>(&self, i: usize, v: &str) -> Result<T, PortError> {
        v.parse()
            .map_err(|_| bad_cell(self.what, i, "does not parse", &v))
    }

    /// An optional number.
    pub fn opt_num<T: FromStr>(&self, i: usize) -> Result<Option<T>, PortError> {
        self.opt(i)?.map(|v| self.parse(i, v)).transpose()
    }

    /// A number; `NULL` is a fault.
    pub fn num<T: FromStr>(&self, i: usize) -> Result<T, PortError> {
        self.parse(i, self.text(i)?)
    }

    /// A `BOOLEAN` cast to text.
    pub fn bool(&self, i: usize) -> Result<bool, PortError> {
        match self.text(i)? {
            "true" => Ok(true),
            "false" => Ok(false),
            v => Err(bad_cell(self.what, i, "is not a boolean", &v)),
        }
    }

    /// A 128-bit id or hash, stored as 32 hex characters.
    pub fn id(&self, i: usize) -> Result<[u8; 16], PortError> {
        let mut out = [0u8; 16];
        hex::decode_to_slice(self.text(i)?, &mut out)
            .map_err(|_| fault(self.what, i, "is not a 32-character hex id"))?;
        Ok(out)
    }

    /// A model id, stored in its simple (unhyphenated) form.
    pub fn uuid(&self, i: usize) -> Result<Uuid, PortError> {
        Uuid::parse_str(self.text(i)?).map_err(|_| fault(self.what, i, "is not a uuid"))
    }

    /// A stored code name, read back with `from`.
    pub fn code<T>(&self, i: usize, from: impl Fn(&str) -> Option<T>) -> Result<T, PortError> {
        let v = self.text(i)?;
        from(v).ok_or_else(|| bad_cell(self.what, i, "is not a known code", &v))
    }

    /// A number narrowed to `T`, out of range a fault.
    pub fn narrow<T: TryFrom<i64>>(&self, i: usize) -> Result<T, PortError> {
        let v: i64 = self.num(i)?;
        T::try_from(v).map_err(|_| bad_cell(self.what, i, "is out of range", &v))
    }
}

/// `rows` as [`Row`]s of the read `what`, each parsed by `each`.
pub(in crate::store) fn parse_all<T>(
    what: &'static str,
    rows: &[Vec<Option<String>>],
    each: impl Fn(&Row<'_>) -> Result<T, PortError>,
) -> Result<Vec<T>, PortError> {
    rows.iter().map(|r| each(&Row::new(what, r))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(e: PortError) -> String {
        match e {
            PortError::Refused(m) => m,
            other => panic!("expected Refused, got {other:?}"),
        }
    }

    #[test]
    fn a_fault_never_carries_the_stored_cell() {
        let cells = [Some("secret-org-value".to_string())];
        let row = Row::new("series", &cells);
        let msgs = [
            refused(row.num::<f64>(0).unwrap_err()),
            refused(row.bool(0).unwrap_err()),
            refused(row.code(0, |_| None::<u8>).unwrap_err()),
            refused(row.narrow::<u8>(0).unwrap_err()),
        ];
        for m in msgs {
            assert!(!m.contains("secret"), "{m}");
            assert!(m.contains("column 0"), "{m}");
        }
    }
}
