//! What a workspace scan hands back: the semantic model's source
//! ([`ScanDir`]: the working copy's directory, or a compiled revision's files
//! in memory) and the materialised tempdirs an agent's `context:` globs and a
//! monitor scan read. Moved here from `oxy_config_loader::config::scan` in depth G4a (wave G)
//! so the workspace ports ([`crate::workspace_source::WorkspaceScan`]) can name
//! them; `oxy` re-exports them at their old paths.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::semantic_files::SemanticFile;

/// A compiled revision's semantic files, in the order the directory loader
/// reads them (sorted by path below `semantics/views/` and `semantics/topics/`),
/// so an engine built from either source is built in the same order.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CompiledSemanticFiles {
    views: Vec<SemanticFile>,
    topics: Vec<SemanticFile>,
}

impl CompiledSemanticFiles {
    pub fn views(&self) -> &[SemanticFile] {
        &self.views
    }

    pub fn topics(&self) -> &[SemanticFile] {
        &self.topics
    }

    /// Files already in reader order ([`crate::semantic_files::reader_order`]);
    /// the scan builds them that way, and tests build scans directly with it.
    pub fn new(views: Vec<SemanticFile>, topics: Vec<SemanticFile>) -> Self {
        Self { views, topics }
    }

    /// The file a compiled row came from, by its workspace-relative path.
    pub fn file(&self, entity: SemanticEntity, file_path: &str) -> Option<&SemanticFile> {
        let files = match entity {
            SemanticEntity::View => &self.views,
            SemanticEntity::Topic => &self.topics,
        };
        files.iter().find(|f| f.file_path == file_path)
    }
}

/// Where a request reads the semantic model from, whichever source the manager
/// reads.
///
/// On `Origin::Disk` this is the working copy's directory. On
/// `Origin::Compiled` it is the revision's files, in memory: nothing is written
/// anywhere, and a clone shares the one copy.
#[derive(Debug, Clone)]
pub enum ScanDir {
    Real(PathBuf),
    Compiled(Arc<CompiledSemanticFiles>),
}

impl ScanDir {
    /// The directory this scan reads, when it is the working copy. A compiled
    /// revision has none.
    pub fn directory(&self) -> Option<&Path> {
        match self {
            ScanDir::Real(p) => Some(p),
            ScanDir::Compiled(_) => None,
        }
    }

    /// Whether this scan read the compiled revision rather than the working
    /// copy.
    ///
    /// A node can hold a working copy AND be pinned to a revision, so
    /// `ConfigManager::revision_id()` cannot answer this — it reports the pin,
    /// not the source. Anything caching by layer identity has to ask here.
    pub fn is_compiled(&self) -> bool {
        matches!(self, ScanDir::Compiled(_))
    }

    /// The revision this scan actually READ, or `None` for the working copy:
    /// `workspace`'s revision when the scan is its compiled files. Not the
    /// pin (see [`Self::is_compiled`]), which is `Some` even on a node
    /// serving its own working copy; anything caching by layer identity keys
    /// on this.
    pub fn source_revision(
        &self,
        workspace: &dyn crate::workspace_source::WorkspaceIdentity,
    ) -> Option<uuid::Uuid> {
        if self.is_compiled() {
            workspace.revision_id()
        } else {
            None
        }
    }

    /// The compiled revision's view and topic YAML, in reader order
    /// ([`CompiledSemanticFiles`]), or `None` for the working copy, whose
    /// model is [`Self::directory`]. With `directory` these are the plain
    /// parts `oxy_airlayer_compat::layer_source::LayerSource::from_parts`
    /// loads the model from (domain V3-c: compat owns the load, so this crate
    /// names nothing of airlayer's).
    pub fn compiled_yaml(&self) -> Option<(Vec<&str>, Vec<&str>)> {
        match self {
            ScanDir::Real(_) => None,
            ScanDir::Compiled(files) => Some((
                files.views.iter().map(|f| f.yaml.as_str()).collect(),
                files.topics.iter().map(|f| f.yaml.as_str()).collect(),
            )),
        }
    }

    /// [`Self::compiled_yaml`] with each file's workspace path beside its text,
    /// for a check that names the file it refuses.
    pub fn compiled_named_yaml(&self) -> Option<NamedYaml<'_>> {
        match self {
            ScanDir::Real(_) => None,
            ScanDir::Compiled(files) => Some((
                files
                    .views
                    .iter()
                    .map(|f| (f.file_path.as_str(), f.yaml.as_str()))
                    .collect(),
                files
                    .topics
                    .iter()
                    .map(|f| (f.file_path.as_str(), f.yaml.as_str()))
                    .collect(),
            )),
        }
    }
}

/// `(path, yaml)` pairs of a compiled revision's views and topics.
pub type NamedYaml<'a> = (Vec<(&'a str, &'a str)>, Vec<(&'a str, &'a str)>);

/// Which semantic entity a single-read resolves.
#[derive(Clone, Copy)]
pub enum SemanticEntity {
    View,
    Topic,
}

/// One requested view or topic, in whichever form its source has it: what
/// [`crate::workspace_source::WorkspaceScan::read_semantic_entity`] hands back
/// beside its scan. Moved here from `oxy_config_loader::config::scan` in domain S7-3b(iii).
#[derive(Debug, Clone)]
pub enum SemanticTarget {
    /// The file in the working copy.
    File(PathBuf),
    /// The compiled revision's copy of the file, which has no path.
    Yaml { file_path: String, yaml: String },
}

/// A workspace's compiled context entities materialised at their
/// workspace-relative paths so an analytics agent's `context:` globs resolve.
/// The tempdir is `Arc`-held and cached per (workspace, revision): cloning a
/// `MaterialisedContext` shares the same dir, which survives until both the
/// cache entry and every in-flight clone have dropped (Arc refcount).
///
/// The guard is opaque (`dyn Send + Sync`): it only has to live, and its drop
/// removes the directory. The caller in `oxy` passes a `tempfile::TempDir`,
/// which keeps `tempfile` out of this crate's shipped dependencies.
#[derive(Clone)]
pub struct MaterialisedContext {
    _dir: Arc<dyn Send + Sync>,
    pub root: PathBuf,
}

impl MaterialisedContext {
    /// `root` inside `dir`, which lives as long as any clone does.
    pub fn new(dir: Arc<dyn Send + Sync>, root: PathBuf) -> Self {
        Self { _dir: dir, root }
    }
}

/// Tempdir + path to a materialised `.monitor.yml`. Drop the wrapper
/// to clean up. The guard is opaque, as for [`MaterialisedContext`].
pub struct MaterialisedMonitorConfig {
    _dir: Box<dyn Send + Sync>,
    pub config_path: PathBuf,
}

impl MaterialisedMonitorConfig {
    /// `config_path` inside `dir` (a tempdir guard), removed when this drops.
    pub fn new(dir: impl Send + Sync + 'static, config_path: PathBuf) -> Self {
        Self {
            _dir: Box::new(dir),
            config_path,
        }
    }
}
