//! [`LayerSource`]: where a workspace scan's semantic model is, in plain parts.
//!
//! Domain V3-c: oxy-config's `ScanDir` hands out plain parts
//! (`ScanDir::directory`, `ScanDir::compiled_yaml`) and this crate owns the
//! load, so oxy-config names nothing of airlayer's and its dependency on this
//! crate is gone.

use std::path::Path;

use crate::{
    LoadLayer, SemanticError, build_layer_from_yaml, check_topic_authoring, check_view_authoring,
    collect_semantic_paths, is_view_file, load_layer_from_dir,
};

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

impl LayerSource<'_> {
    /// Hold every file of the model to the authoring rules
    /// ([`crate::authoring`]), and require at least one view, as parsing the
    /// whole model with `oxy-semantic` did. The detail routes ask for it; the
    /// runtime load does not, so a model that runs today still loads.
    pub fn check_authoring(&self) -> Result<(), SemanticError> {
        match &self.0 {
            Source::Dir(root) => check_dir(root),
            Source::Yaml { views, topics } => {
                let named = |kind: &str, texts: &[&str]| -> Vec<(String, String)> {
                    texts
                        .iter()
                        .enumerate()
                        .map(|(i, y)| (format!("semantics {kind} {i}"), (*y).to_string()))
                        .collect()
                };
                let (views, topics) = (named("view", views), named("topic", topics));
                check_named_yaml(&as_refs(&views), &as_refs(&topics))
            }
            Source::Missing => Err(SemanticError::Engine(
                "the scan has neither a directory nor compiled semantic files".to_string(),
            )),
        }
    }
}

fn as_refs(v: &[(String, String)]) -> Vec<(&str, &str)> {
    v.iter().map(|(p, y)| (p.as_str(), y.as_str())).collect()
}

fn no_views(under: &str) -> SemanticError {
    SemanticError::Authoring(format!(
        "At least one .view.yml file is required; .topic.yml files alone are not \
         sufficient. No view files (*.view.yml or *.view.yaml) found under: {under}"
    ))
}

fn read_file(path: &Path) -> Result<String, SemanticError> {
    std::fs::read_to_string(path).map_err(|source| SemanticError::Io {
        path: path.display().to_string(),
        source,
    })
}

/// Check one file of a directory; whether it was a view.
fn check_file(path: &Path) -> Result<bool, SemanticError> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let yaml = read_file(path)?;
    let shown = path.display().to_string();
    let is_view = is_view_file(name);
    if is_view {
        check_view_authoring(&yaml, &shown)?;
    } else {
        check_topic_authoring(&yaml, &shown)?;
    }
    Ok(is_view)
}

fn check_dir(root: &Path) -> Result<(), SemanticError> {
    std::fs::read_dir(root).map_err(|source| SemanticError::Io {
        path: root.display().to_string(),
        source,
    })?;
    let mut paths = Vec::new();
    collect_semantic_paths(root, &mut paths);
    paths.sort();
    let mut views = 0;
    for path in &paths {
        views += usize::from(check_file(path)?);
    }
    if views == 0 {
        return Err(no_views(&root.display().to_string()));
    }
    Ok(())
}

/// Check a compiled revision's `(path, yaml)` pairs, naming each file by its
/// workspace path, and require at least one view.
pub fn check_named_yaml(
    views: &[(&str, &str)],
    topics: &[(&str, &str)],
) -> Result<(), SemanticError> {
    if views.is_empty() {
        return Err(no_views("semantics"));
    }
    for (path, yaml) in views {
        check_view_authoring(yaml, path)?;
    }
    for (path, yaml) in topics {
        check_topic_authoring(yaml, path)?;
    }
    Ok(())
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
    fn authoring_check_needs_a_view_and_holds_each_file_to_the_rules() {
        let ok = "name: v\nentities: []\ndimensions: []\n";
        LayerSource::from_parts(None, Some((vec![ok], vec![])))
            .check_authoring()
            .expect("a complete view");
        let none = LayerSource::from_parts(None, Some((vec![], vec![])));
        assert!(none.check_authoring().is_err(), "no views");
        let bad = LayerSource::from_parts(None, Some((vec![VIEW], vec![])));
        assert!(bad.check_authoring().is_err(), "VIEW has no entities");
    }

    #[test]
    fn a_refused_compiled_file_is_named_by_its_path() {
        let err = check_named_yaml(&[("semantics/views/orders.view.yml", VIEW)], &[])
            .expect_err("VIEW has no entities");
        assert!(
            err.to_string().contains("semantics/views/orders.view.yml"),
            "{err}"
        );
    }

    #[test]
    fn neither_part_is_an_error_not_an_empty_model() {
        let err = LayerSource::from_parts(None, None)
            .load_layer()
            .expect_err("no source");
        assert!(matches!(err, SemanticError::Engine(_)), "{err}");
    }
}
