//! Reads a semantic model from a directory: the file access `oxy-semantic`
//! (a kernel crate, no I/O) hands to its callers. The parsing, validation and
//! variable collection stay in [`oxy_semantic::SemanticLayerParser`]; this
//! module discovers the `.view`/`.topic` files, reads them and feeds each to
//! the parser as it goes, so the order of `parsed_files` and which error wins
//! are as they were when the parser walked the directory itself.
//!
//! The lister here is the working-copy one (skips hidden, `target`,
//! `node_modules`, `dist`, `build` directories; does not follow symlinked
//! directories unless the config says so). It is not [`crate::walker`]: the
//! two differ, and `product-context.md` ("Workspace file discovery") says why
//! that matters.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use oxy_semantic::models::{Topic, View};
use oxy_semantic::{ParseResult, ParserConfig, SemanticLayerError, SemanticLayerParser};
use tracing::warn;

/// Parses the semantic model under the parser's base path. Recursively scans
/// for `.view.yml`/`.view.yaml` and `.topic.yml`/`.topic.yaml` files, so they
/// can live anywhere under the base path (flat, nested, etc.).
pub fn parse_dir(parser: &SemanticLayerParser) -> Result<ParseResult, SemanticLayerError> {
    let config = parser.config();
    if !config.base_path.exists() {
        return Err(SemanticLayerError::IOError(format!(
            "Base path not found: {}",
            config.base_path.display()
        )));
    }

    let mut found = Found::default();
    // Track visited canonical paths to avoid symlink cycles
    let mut visited = HashSet::new();

    // Recursively discover all view and topic files under the base path
    let mut dirs_to_scan = vec![config.base_path.clone()];
    while let Some(dir) = dirs_to_scan.pop() {
        if !first_visit(&dir, &mut visited) {
            continue;
        }
        for entry in read_dir(&dir)? {
            visit(parser, entry_path(entry)?, &mut found, &mut dirs_to_scan)?;
        }
    }

    parser.assemble(found.views, found.topics, found.parsed_files)
}

/// What the walk has parsed so far.
#[derive(Default)]
struct Found {
    views: Vec<View>,
    topics: Vec<Topic>,
    parsed_files: Vec<PathBuf>,
}

/// One directory entry: queue a directory to scan, or parse a view/topic file.
fn visit(
    parser: &SemanticLayerParser,
    path: PathBuf,
    found: &mut Found,
    dirs_to_scan: &mut Vec<PathBuf>,
) -> Result<(), SemanticLayerError> {
    if path.is_dir() {
        if should_descend(&path, parser.config()) {
            dirs_to_scan.push(path);
        }
    } else if path.is_file() {
        if parser.is_view_file(&path) {
            found.views.push(parse_view_file(parser, &path)?);
            found.parsed_files.push(path);
        } else if parser.is_topic_file(&path) {
            found.topics.push(parse_topic_file(parser, &path)?);
            found.parsed_files.push(path);
        }
    }
    Ok(())
}

/// Resolve the canonical path to detect cycles. If canonicalization fails
/// (e.g. permission error), fall back to the unresolved path. Cycle detection
/// is best-effort in that case.
fn first_visit(dir: &Path, visited: &mut HashSet<PathBuf>) -> bool {
    let canonical = dir.canonicalize().unwrap_or_else(|e| {
        warn!(
            path = %dir.display(),
            error = %e,
            "canonicalize failed; symlink cycle detection may be incomplete"
        );
        dir.to_path_buf()
    });
    visited.insert(canonical)
}

fn read_dir(dir: &Path) -> Result<fs::ReadDir, SemanticLayerError> {
    fs::read_dir(dir).map_err(|e| {
        SemanticLayerError::IOError(format!("Failed to read directory {}: {}", dir.display(), e))
    })
}

fn entry_path(entry: std::io::Result<fs::DirEntry>) -> Result<PathBuf, SemanticLayerError> {
    entry
        .map(|e| e.path())
        .map_err(|e| SemanticLayerError::IOError(format!("Failed to read directory entry: {}", e)))
}

/// Skip symlinked directories unless `follow_symlinks` is enabled, and hidden
/// directories and common non-project directories.
fn should_descend(path: &Path, config: &ParserConfig) -> bool {
    if path.is_symlink() && !config.follow_symlinks {
        return false;
    }
    match path.file_name().and_then(|n| n.to_str()) {
        Some(name) => {
            !(name.starts_with('.')
                || name == "target"
                || name == "node_modules"
                || name == "dist"
                || name == "build")
        }
        None => true,
    }
}

/// Reads and parses one view file.
pub fn parse_view_file(
    parser: &SemanticLayerParser,
    path: &Path,
) -> Result<View, SemanticLayerError> {
    parser.parse_view_str(&read_file(path)?, path)
}

/// Reads and parses one topic file.
pub fn parse_topic_file(
    parser: &SemanticLayerParser,
    path: &Path,
) -> Result<Topic, SemanticLayerError> {
    parser.parse_topic_str(&read_file(path)?, path)
}

fn read_file(path: &Path) -> Result<String, SemanticLayerError> {
    fs::read_to_string(path).map_err(|e| {
        SemanticLayerError::IOError(format!("Failed to read file {}: {}", path.display(), e))
    })
}

/// [`parse_dir`] with the default [`ParserConfig`] for `path`.
pub fn parse_semantic_layer_from_dir<P: AsRef<Path>>(
    path: P,
) -> Result<ParseResult, SemanticLayerError> {
    parse_dir(&SemanticLayerParser::new(ParserConfig::new(path)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_test_fixture() -> TempDir {
        TempDir::new().unwrap()
    }

    fn minimal_view_yaml(name: &str) -> String {
        format!(
            r#"name: {name}
description: Test view for {name}
table: test_table
entities: []
dimensions:
  - name: id
    expr: id
    type: number
"#,
            name = name
        )
    }

    /// A model whose files are text already in memory parses to the same layer
    /// the directory walk builds from the same documents.
    #[test]
    fn parse_sources_matches_parsing_the_same_files_from_a_directory() {
        let dir = create_test_fixture();
        std::fs::write(
            dir.path().join("orders.view.yml"),
            minimal_view_yaml("orders"),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("items.view.yml"),
            minimal_view_yaml("items"),
        )
        .unwrap();
        let from_dir = parse_semantic_layer_from_dir(dir.path()).unwrap();
        let mut from_dir_names: Vec<String> = from_dir
            .semantic_layer
            .views
            .iter()
            .map(|v| v.name.clone())
            .collect();
        from_dir_names.sort();

        let views = vec![
            (
                PathBuf::from("views/orders.view.yml"),
                minimal_view_yaml("orders"),
            ),
            (
                PathBuf::from("views/items.view.yml"),
                minimal_view_yaml("items"),
            ),
        ];
        let parser = SemanticLayerParser::new(ParserConfig::new("semantics"));
        let from_text = parser.parse_sources(&views, &[]).unwrap();
        let mut from_text_names: Vec<String> = from_text
            .semantic_layer
            .views
            .iter()
            .map(|v| v.name.clone())
            .collect();
        from_text_names.sort();

        assert_eq!(from_text_names, from_dir_names);
        assert_eq!(from_text.parsed_files.len(), 2);
        assert_eq!(from_text.variables_found, from_dir.variables_found);
        assert!(from_text.validation.is_some(), "validation still runs");
    }

    mod parse_tests {
        use super::*;

        #[test]
        fn test_parse_missing_base_dir_fails() {
            let config = ParserConfig::new("/nonexistent/semantics");
            let parser = SemanticLayerParser::new(config);

            let result = parse_dir(&parser);
            assert!(result.is_err());
            let err = result.unwrap_err();
            assert!(matches!(err, SemanticLayerError::IOError(_)));
        }

        #[test]
        fn test_parse_no_view_files_with_validation_fails() {
            let temp_dir = create_test_fixture();
            let config = ParserConfig::new(temp_dir.path()).with_validation(true);
            let parser = SemanticLayerParser::new(config);

            let result = parse_dir(&parser);
            assert!(result.is_err());
            let err = result.unwrap_err();
            assert!(matches!(err, SemanticLayerError::IOError(_)));
        }

        #[test]
        fn test_parse_no_view_files_without_validation_returns_empty() {
            let temp_dir = create_test_fixture();
            let config = ParserConfig::new(temp_dir.path()).with_validation(false);
            let parser = SemanticLayerParser::new(config);

            let result = parse_dir(&parser);
            assert!(result.is_ok());
            let parse_result = result.unwrap();
            assert!(parse_result.semantic_layer.views.is_empty());
        }

        #[test]
        fn test_parse_single_view_file_flat() {
            let temp_dir = create_test_fixture();
            std::fs::write(
                temp_dir.path().join("orders.view.yaml"),
                minimal_view_yaml("orders"),
            )
            .unwrap();

            let config = ParserConfig::new(temp_dir.path()).with_validation(false);
            let parser = SemanticLayerParser::new(config);

            let result = parse_dir(&parser);
            assert!(result.is_ok());
            let parse_result = result.unwrap();
            assert_eq!(parse_result.semantic_layer.views.len(), 1);
            assert_eq!(parse_result.semantic_layer.views[0].name, "orders");
            assert_eq!(parse_result.parsed_files.len(), 1);
        }

        #[test]
        fn test_parse_single_view_file_in_subdirectory() {
            let temp_dir = create_test_fixture();
            let views_dir = temp_dir.path().join("views");
            std::fs::create_dir(&views_dir).unwrap();
            std::fs::write(
                views_dir.join("orders.view.yaml"),
                minimal_view_yaml("orders"),
            )
            .unwrap();

            let config = ParserConfig::new(temp_dir.path()).with_validation(false);
            let parser = SemanticLayerParser::new(config);

            let result = parse_dir(&parser);
            assert!(result.is_ok());
            let parse_result = result.unwrap();
            assert_eq!(parse_result.semantic_layer.views.len(), 1);
            assert_eq!(parse_result.semantic_layer.views[0].name, "orders");
            assert_eq!(parse_result.parsed_files.len(), 1);
        }

        #[test]
        fn test_parse_deeply_nested_view_file() {
            let temp_dir = create_test_fixture();
            let nested_dir = temp_dir.path().join("semantics/domain/subdomain");
            std::fs::create_dir_all(&nested_dir).unwrap();
            std::fs::write(
                nested_dir.join("orders.view.yaml"),
                minimal_view_yaml("orders"),
            )
            .unwrap();

            let config = ParserConfig::new(temp_dir.path()).with_validation(false);
            let parser = SemanticLayerParser::new(config);

            let result = parse_dir(&parser);
            assert!(result.is_ok());
            let parse_result = result.unwrap();
            assert_eq!(parse_result.semantic_layer.views.len(), 1);
            assert_eq!(parse_result.semantic_layer.views[0].name, "orders");
        }

        #[test]
        fn test_parse_multiple_view_files() {
            let temp_dir = create_test_fixture();

            std::fs::write(
                temp_dir.path().join("orders.view.yaml"),
                minimal_view_yaml("orders"),
            )
            .unwrap();
            std::fs::write(
                temp_dir.path().join("users.view.yaml"),
                minimal_view_yaml("users"),
            )
            .unwrap();

            let config = ParserConfig::new(temp_dir.path()).with_validation(false);
            let parser = SemanticLayerParser::new(config);

            let result = parse_dir(&parser);
            assert!(result.is_ok());
            let parse_result = result.unwrap();
            assert_eq!(parse_result.semantic_layer.views.len(), 2);
            assert_eq!(parse_result.parsed_files.len(), 2);
        }

        #[test]
        fn test_parse_ignores_non_view_files() {
            let temp_dir = create_test_fixture();

            std::fs::write(
                temp_dir.path().join("orders.view.yaml"),
                minimal_view_yaml("orders"),
            )
            .unwrap();
            std::fs::write(temp_dir.path().join("readme.txt"), "This is not a view").unwrap();
            std::fs::write(temp_dir.path().join("data.json"), "{}").unwrap();

            let config = ParserConfig::new(temp_dir.path()).with_validation(false);
            let parser = SemanticLayerParser::new(config);

            let result = parse_dir(&parser);
            assert!(result.is_ok());
            let parse_result = result.unwrap();
            // Should only parse the .view.yaml file
            assert_eq!(parse_result.semantic_layer.views.len(), 1);
        }
    }

    mod parse_view_file_tests {
        use super::*;

        #[test]
        fn test_parse_valid_view_file() {
            let temp_dir = create_test_fixture();
            let view_path = temp_dir.path().join("test.view.yaml");
            std::fs::write(&view_path, minimal_view_yaml("test")).unwrap();

            let config = ParserConfig::new(temp_dir.path());
            let parser = SemanticLayerParser::new(config);

            let result = parse_view_file(&parser, &view_path);
            assert!(result.is_ok());
            let view = result.unwrap();
            assert_eq!(view.name, "test");
        }

        #[test]
        fn test_parse_view_file_not_found_fails() {
            let temp_dir = create_test_fixture();
            let config = ParserConfig::new(temp_dir.path());
            let parser = SemanticLayerParser::new(config);

            let result = parse_view_file(&parser, &PathBuf::from("/nonexistent/path.yaml"));
            assert!(result.is_err());
            assert!(matches!(
                result.unwrap_err(),
                SemanticLayerError::IOError(_)
            ));
        }
    }
}
