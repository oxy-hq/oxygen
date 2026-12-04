//! [`LayerSource`]: where a workspace scan's semantic model is, in plain parts.
//!
//! Domain V3-c: oxy-config's `ScanDir` hands out plain parts
//! (`ScanDir::directory`, `ScanDir::compiled_yaml`) and this crate owns the
//! load, so oxy-config names nothing of airlayer's and its dependency on this
//! crate is gone.

use std::path::Path;

use crate::{LoadLayer, SemanticError, build_layer_from_yaml, load_layer_from_dir};

/// The working copy's directory, or a compiled revision's view and topic YAML
/// in reader order: what a `ScanDir` reads.
///
/// ```ignore
/// let layer = LayerSource::from_parts(scan.directory(), scan.compiled_yaml()).load_layer()?;
/// ```
pub struct LayerSource<'a>(Source<'a>);

enum Source<'a> {
    Dir(&'a Path),
    Yaml {
        views: Vec<&'a str>,
        topics: Vec<&'a str>,
    },
    /// Neither part. No scan builds one, so loading it is an error, not an
    /// empty model that would read as "this workspace models nothing".
    Missing,
}

impl<'a> LayerSource<'a> {
    /// The compiled YAML when there is some, else the directory.
    pub fn from_parts(
        directory: Option<&'a Path>,
        compiled_yaml: Option<(Vec<&'a str>, Vec<&'a str>)>,
    ) -> Self {
        match (compiled_yaml, directory) {
            (Some((views, topics)), _) => Self(Source::Yaml { views, topics }),
            (None, Some(dir)) => Self(Source::Dir(dir)),
            (None, None) => Self(Source::Missing),
        }
    }
}

impl LoadLayer for LayerSource<'_> {
    fn load_layer(&self) -> Result<airlayer::SemanticLayer, SemanticError> {
        match &self.0 {
            Source::Dir(root) => load_layer_from_dir(root),
            Source::Yaml { views, topics } => build_layer_from_yaml(views, topics),
            Source::Missing => Err(SemanticError::Engine(
                "the scan has neither a directory nor compiled semantic files".to_string(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: &str = "name: orders\ndata_source: warehouse\ntable: orders\n";
    const ABSENT: &str = "/nonexistent/domain-v3-c/semantics";

    #[test]
    fn compiled_yaml_wins_over_a_directory() {
        // The directory does not exist, so reading it would fail.
        let source = LayerSource::from_parts(Some(Path::new(ABSENT)), Some((vec![VIEW], vec![])));
        let layer = source.load_layer().expect("loads from the yaml");
        assert_eq!(layer.views.len(), 1);
    }

    #[test]
    fn a_directory_alone_reads_the_directory() {
        let err = LayerSource::from_parts(Some(Path::new(ABSENT)), None)
            .load_layer()
            .expect_err("an absent root names itself");
        assert!(matches!(err, SemanticError::Io { .. }), "{err}");
    }

    #[test]
    fn neither_part_is_an_error_not_an_empty_model() {
        let err = LayerSource::from_parts(None, None)
            .load_layer()
            .expect_err("no source");
        assert!(matches!(err, SemanticError::Engine(_)), "{err}");
    }
}
