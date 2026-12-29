//! The page limits the host enforces on what a source returned (pipelines
//! design §5.3, §5.2 step 4, §11.4).
//!
//! The source's SDK helper keeps a page inside them, but the host checks
//! anyway: a page over a limit is refused before normalization, with the
//! limit and the size, and is **not retried**, because the same cursor gives
//! the same page. The fix is in the source, or in the pipeline's `limits`, up
//! to the ceiling (`agentic_core::pipeline_manifest::CEILING_LIMITS`).

use agentic_core::pipeline_manifest::{MAX_TABLES_PER_PAGE, PageLimits};

/// Why a page was refused. `code` is the stable name the run record keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRefused {
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for PageRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

/// The page as the source returned it, measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSize {
    pub records: u64,
    /// The serialized `records`, in bytes.
    pub page_bytes: u64,
    /// The serialized `cursor`, in bytes.
    pub cursor_bytes: u64,
}

impl PageSize {
    /// Measure `records` and `cursor` as JSON.
    pub fn of(records: &[serde_json::Value], cursor: &serde_json::Value) -> Self {
        let page_bytes =
            records.iter().map(json_len).sum::<u64>() + records.len().saturating_sub(1) as u64 + 2;
        Self {
            records: records.len() as u64,
            page_bytes,
            cursor_bytes: json_len(cursor),
        }
    }
}

fn json_len(v: &serde_json::Value) -> u64 {
    serde_json::to_vec(v).map_or(u64::MAX, |b| b.len() as u64)
}

/// Refuse a page over `limits`: the records first (`page_too_large`), then
/// the bytes, then the cursor (`cursor_too_large`).
pub fn check_page(resource: &str, size: PageSize, limits: PageLimits) -> Result<(), PageRefused> {
    if size.records > limits.records_per_page {
        return Err(PageRefused {
            code: "page_too_large",
            message: format!(
                "resource `{resource}` returned {} records in one page; the pipeline's limit is \
                 {} (limits.recordsPerPage). Return fewer records per page with hasMore: true",
                size.records, limits.records_per_page
            ),
        });
    }
    if size.page_bytes > limits.page_bytes {
        return Err(PageRefused {
            code: "page_too_large",
            message: format!(
                "resource `{resource}` returned a {} byte page; the pipeline's limit is {} bytes \
                 (limits.pageBytes). Return fewer records per page with hasMore: true",
                size.page_bytes, limits.page_bytes
            ),
        });
    }
    if size.cursor_bytes > limits.cursor_bytes {
        return Err(PageRefused {
            code: "cursor_too_large",
            message: format!(
                "resource `{resource}` returned a {} byte cursor; the pipeline's limit is {} bytes \
                 (limits.cursorBytes). A cursor is a position, never data",
                size.cursor_bytes, limits.cursor_bytes
            ),
        });
    }
    Ok(())
}

/// Refuse a page that normalized into more than [`MAX_TABLES_PER_PAGE`]
/// tables (`too_many_tables`).
pub fn check_tables(resource: &str, tables: usize) -> Result<(), PageRefused> {
    if tables > MAX_TABLES_PER_PAGE {
        return Err(PageRefused {
            code: "too_many_tables",
            message: format!(
                "resource `{resource}` normalized into {tables} tables in one page; at most \
                 {MAX_TABLES_PER_PAGE} are loaded in one transaction"
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use agentic_core::pipeline_manifest::{CEILING_LIMITS, DEFAULT_LIMITS};
    use serde_json::json;

    use super::*;

    #[test]
    fn the_size_is_the_serialized_array_and_cursor() {
        let records = vec![json!({"a": 1}), json!({"b": 2})];
        let cursor = json!({"since": "x"});
        let size = PageSize::of(&records, &cursor);
        assert_eq!(size.records, 2);
        assert_eq!(
            size.page_bytes,
            serde_json::to_vec(&json!([{"a": 1}, {"b": 2}]))
                .unwrap()
                .len() as u64
        );
        assert_eq!(size.cursor_bytes, 13);
        assert_eq!(PageSize::of(&[], &json!(null)).page_bytes, 2);
    }

    #[test]
    fn a_page_at_the_limit_passes_and_one_over_is_refused() {
        let at = PageSize {
            records: DEFAULT_LIMITS.records_per_page,
            page_bytes: DEFAULT_LIMITS.page_bytes,
            cursor_bytes: DEFAULT_LIMITS.cursor_bytes,
        };
        check_page("issues", at, DEFAULT_LIMITS).unwrap();
        let over = |f: fn(&mut PageSize)| {
            let mut s = at;
            f(&mut s);
            check_page("issues", s, DEFAULT_LIMITS).unwrap_err().code
        };
        assert_eq!(over(|s| s.records += 1), "page_too_large");
        assert_eq!(over(|s| s.page_bytes += 1), "page_too_large");
        assert_eq!(over(|s| s.cursor_bytes += 1), "cursor_too_large");
    }

    #[test]
    fn a_raised_limit_lets_a_bigger_page_through() {
        let size = PageSize {
            records: 20_000,
            page_bytes: 12 * 1024 * 1024,
            cursor_bytes: 10 * 1024,
        };
        assert!(check_page("issues", size, DEFAULT_LIMITS).is_err());
        check_page("issues", size, CEILING_LIMITS).unwrap();
    }

    #[test]
    fn the_refusal_names_the_resource_the_size_and_the_limit() {
        let e = check_page(
            "issues",
            PageSize {
                records: 6000,
                page_bytes: 0,
                cursor_bytes: 0,
            },
            DEFAULT_LIMITS,
        )
        .unwrap_err();
        assert!(e.message.contains("issues") && e.message.contains("6000"));
        assert!(e.message.contains("5000"), "{}", e.message);
    }

    #[test]
    fn more_than_32_tables_is_refused() {
        check_tables("issues", MAX_TABLES_PER_PAGE).unwrap();
        assert_eq!(
            check_tables("issues", MAX_TABLES_PER_PAGE + 1)
                .unwrap_err()
                .code,
            "too_many_tables"
        );
    }
}
