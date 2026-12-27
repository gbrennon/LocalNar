use std::path::{Path, PathBuf};

use futures::{StreamExt, TryStreamExt, stream};
use localnar_application::{errors::LibraryError, ports::outbound::ModelLibraryPort};
use localnar_domain::{
    ByteLength, Checksum, InstalledModel, ModelArtifact, ModelSpec, ModelState, ModelTag,
    SettingKey, Settings,
};
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;

/// Filesystem-backed storage for locally installed models.
///
/// Stores files in an `<owner>/<name>/<revision>/<filename>` hierarchy
/// under a configurable root directory.
#[derive(Debug, Clone)]
pub struct DiskModelLibrary {
    root: PathBuf,
}

impl DiskModelLibrary {
    const DOWNLOAD_DIRECTORY_KEY: &'static str = "library.download_directory";

    /// Builds a library rooted at the given directory path.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Resolves the default model cache directory from the environment or user cache.
    pub fn from_env() -> Self {
        let path = std::env::var("LOCALNAR_MODELS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| Self::default_root());
        Self::new(path)
    }

    /// Resolves the download directory from persisted settings, falling back to
    /// the environment and built-in default when it is unset.
    pub fn from_settings(settings: &Settings) -> Self {
        let configured = settings
            .get(&Self::download_directory_key())
            .map(|value| value.as_str().to_owned())
            .filter(|value| !value.trim().is_empty());
        let path = configured
            .map(PathBuf::from)
            .or_else(|| std::env::var("LOCALNAR_MODELS_DIR").ok().map(PathBuf::from))
            .unwrap_or_else(Self::default_root);
        Self::new(path)
    }

    /// The domain key under which the model download directory is stored.
    pub fn download_directory_key() -> SettingKey {
        SettingKey::new(Self::DOWNLOAD_DIRECTORY_KEY)
            .expect("a static library setting key is non-blank")
    }

    /// Returns the root directory path where models are stored.
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn default_root() -> PathBuf {
        dirs_path().join(".cache").join("localnar").join("models")
    }

    /// Builds the path at which the replica of `model` lives.
    ///
    /// Sibling adapters that manage the library read the very hierarchy this
    /// builds, so the layout is decided here alone and never restated
    /// elsewhere.
    pub(super) fn model_file_path(&self, model: &ModelSpec) -> PathBuf {
        self.root
            .join(model.repository().identifier().owner())
            .join(model.repository().identifier().name())
            .join(model.repository().revision().as_str())
            .join(model.file().as_str())
    }

    /// Builds the path of the note recording the proven digest of `model`.
    pub(super) fn checksum_file_path(&self, model: &ModelSpec) -> PathBuf {
        Self::sidecar_of(&self.model_file_path(model))
    }

    /// The suffix that turns a replica's path into the path of its digest note.
    pub(super) const CHECKSUM_SIDECAR_SUFFIX: &'static str = ".sha256";

    /// The suffix that turns a replica's path into the path of its tags note.
    pub(super) const TAGS_SIDECAR_SUFFIX: &'static str = ".tags";
    pub(super) const SIZE_SIDECAR_SUFFIX: &'static str = ".size";

    /// Builds the path of the note recording the proven digest of `replica`.
    pub(super) fn sidecar_of(replica: &Path) -> PathBuf {
        let mut sidecar = replica.as_os_str().to_owned();
        sidecar.push(Self::CHECKSUM_SIDECAR_SUFFIX);
        PathBuf::from(sidecar)
    }

    /// Builds the path of the note recording the capability tags of `replica`.
    pub(super) fn tags_sidecar_of(replica: &Path) -> PathBuf {
        let mut sidecar = replica.as_os_str().to_owned();
        sidecar.push(Self::TAGS_SIDECAR_SUFFIX);
        PathBuf::from(sidecar)
    }

    /// Builds the path of the note recording the capability tags of `model`.
    pub(super) fn tags_file_path(&self, model: &ModelSpec) -> PathBuf {
        Self::tags_sidecar_of(&self.model_file_path(model))
    }

    pub(super) fn size_file_path(&self, model: &ModelSpec) -> PathBuf {
        let mut sidecar = self.model_file_path(model).as_os_str().to_owned();
        sidecar.push(Self::SIZE_SIDECAR_SUFFIX);
        PathBuf::from(sidecar)
    }

    /// Names the replica a digest or tag note belongs to, or nothing when `path` is no
    /// such note.
    pub(super) fn companion_of(path: &Path) -> Option<PathBuf> {
        let path_str = path.to_str()?;
        if let Some(stripped) = path_str.strip_suffix(Self::CHECKSUM_SIDECAR_SUFFIX) {
            return Some(PathBuf::from(stripped));
        }
        if let Some(stripped) = path_str.strip_suffix(Self::TAGS_SIDECAR_SUFFIX) {
            return Some(PathBuf::from(stripped));
        }
        if let Some(stripped) = path_str.strip_suffix(Self::SIZE_SIDECAR_SUFFIX) {
            return Some(PathBuf::from(stripped));
        }
        None
    }

    /// Reads the digest the library recorded at `sidecar_path`, if it recorded
    /// one.
    pub(super) async fn recorded_digest(sidecar_path: &Path) -> Option<Checksum> {
        let recorded = tokio::fs::read_to_string(sidecar_path).await.ok()?;
        Checksum::parse(recorded.trim()).ok()
    }

    /// Reads the tags recorded at `tags_path`, if any were recorded.
    pub(super) async fn recorded_tags(tags_path: &Path) -> Vec<ModelTag> {
        let Ok(recorded) = tokio::fs::read_to_string(tags_path).await else {
            return Vec::new();
        };
        recorded
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .filter_map(|tag| ModelTag::new(tag).ok())
            .collect()
    }

    async fn recorded_size(size_path: &Path) -> Option<ByteLength> {
        let recorded = tokio::fs::read_to_string(size_path).await.ok()?;
        recorded.trim().parse().ok().map(ByteLength::new)
    }

    /// Frees `path` of whatever entry occupies it, so the library alone decides
    /// what lives there.
    ///
    /// An entry left by an earlier install is discarded rather than written
    /// through. A symlink is the case that matters: downloaders stage their
    /// files as links into their own cache, so an install that once moved such
    /// a link into the library leaves a relative target that no longer resolves
    /// from here. Writing through that link would either fail against the
    /// vanished target or push the model bytes outside the library and overwrite
    /// whatever the link pointed at, and in both cases the model stays
    /// unreachable at the path the library reads. An absent path is already
    /// vacant and reports success.
    async fn vacate(path: &Path, model: &ModelSpec) -> Result<(), LibraryError> {
        let occupant = match tokio::fs::symlink_metadata(path).await {
            Ok(occupant) => occupant,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => {
                return Err(LibraryError::Unwritable {
                    model: model.to_string(),
                    cause: err.to_string(),
                });
            }
        };

        let removal = if occupant.is_dir() {
            tokio::fs::remove_dir_all(path).await
        } else {
            tokio::fs::remove_file(path).await
        };

        removal.map_err(|err| LibraryError::Unwritable {
            model: model.to_string(),
            cause: err.to_string(),
        })
    }

    /// Proves that `path` now holds a readable file of its own.
    ///
    /// A commit that answers `Downloaded` promises the bytes are installed, and
    /// callers act on that promise by asking the library to verify or serve
    /// them. Reporting the promise without evidence turns a storage fault into a
    /// verdict about upstream, so a destination that resolves to nothing is
    /// reported as the write failure it is.
    async fn confirm_committed(path: &Path, model: &ModelSpec) -> Result<(), LibraryError> {
        let committed =
            tokio::fs::metadata(path)
                .await
                .map_err(|err| LibraryError::Unwritable {
                    model: model.to_string(),
                    cause: err.to_string(),
                })?;

        if committed.is_file() {
            return Ok(());
        }

        Err(LibraryError::Unwritable {
            model: model.to_string(),
            cause: format!("`{}` is not a regular file", path.display()),
        })
    }

    async fn compute_sha256(
        &self,
        path: &Path,
        model: &ModelSpec,
    ) -> Result<Checksum, LibraryError> {
        let mut file =
            tokio::fs::File::open(path)
                .await
                .map_err(|err| LibraryError::Unverifiable {
                    model: model.to_string(),
                    cause: err.to_string(),
                })?;

        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 65536];

        loop {
            let bytes_read =
                file.read(&mut buffer)
                    .await
                    .map_err(|err| LibraryError::Unverifiable {
                        model: model.to_string(),
                        cause: err.to_string(),
                    })?;
            if bytes_read == 0 {
                break;
            }
            hasher.update(&buffer[..bytes_read]);
        }

        let digest: [u8; 32] = hasher.finalize().into();
        Ok(Checksum::from_bytes(digest))
    }

    /// Creates the parent directory of `path`, treating a path without one as
    /// already in place.
    async fn ensure_parent_dir(path: &Path, model: &ModelSpec) -> Result<(), LibraryError> {
        let Some(parent) = path.parent() else {
            return Ok(());
        };

        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| LibraryError::Unwritable {
                model: model.to_string(),
                cause: err.to_string(),
            })
    }

    /// Moves the staged artifact into `destination`, freeing whatever occupies
    /// it first and clearing the staging copy after.
    async fn place_staged_artifact(
        staged: &Path,
        destination: &Path,
        model: &ModelSpec,
    ) -> Result<(), LibraryError> {
        Self::vacate(destination, model).await?;
        tokio::fs::copy(staged, destination)
            .await
            .map_err(|err| LibraryError::Unwritable {
                model: model.to_string(),
                cause: err.to_string(),
            })?;
        let _ = tokio::fs::remove_file(staged).await;

        Ok(())
    }

    async fn place_companions(
        artifact: &ModelArtifact,
        primary_destination: &Path,
        model: &ModelSpec,
    ) -> Result<(), LibraryError> {
        let Some(directory) = primary_destination.parent() else {
            return Ok(());
        };

        stream::iter(artifact.companions())
            .then(|staged| async move {
                let Some(file_name) = staged.file_name() else {
                    return Err(LibraryError::Unwritable {
                        model: model.to_string(),
                        cause: format!("companion path `{}` has no file name", staged.display()),
                    });
                };
                let destination = directory.join(file_name);
                Self::place_staged_artifact(staged, &destination, model).await
            })
            .try_collect::<Vec<_>>()
            .await
            .map(|_| ())
    }

    /// Answers whether the filesystem holds a replica for `model`.
    async fn file_present(&self, path: &Path, model: &ModelSpec) -> Result<bool, LibraryError> {
        tokio::fs::try_exists(path)
            .await
            .map_err(|err| LibraryError::Unverifiable {
                model: model.to_string(),
                cause: err.to_string(),
            })
    }

    /// Hashes the replica and records the verdict, proving or refusing `model`.
    async fn verify_against(
        &self,
        path: &Path,
        model: &ModelSpec,
        expected: Checksum,
    ) -> Result<ModelState, LibraryError> {
        let actual = self.compute_sha256(path, model).await?;
        if actual == expected {
            self.record_verified(model, actual).await
        } else {
            Ok(self.record_mismatch(model, expected, actual).await)
        }
    }

    /// Persists the proven digest beside the replica and reports it verified.
    async fn record_verified(
        &self,
        model: &ModelSpec,
        checksum: Checksum,
    ) -> Result<ModelState, LibraryError> {
        let checksum_path = self.checksum_file_path(model);
        Self::ensure_parent_dir(&checksum_path, model).await?;
        tokio::fs::write(&checksum_path, checksum.to_hex())
            .await
            .map_err(|err| LibraryError::Unwritable {
                model: model.to_string(),
                cause: err.to_string(),
            })?;

        Ok(ModelState::Verified)
    }

    /// Clears any stale digest note and reports the mismatch.
    async fn record_mismatch(
        &self,
        model: &ModelSpec,
        expected: Checksum,
        actual: Checksum,
    ) -> ModelState {
        let checksum_path = self.checksum_file_path(model);
        let _ = tokio::fs::remove_file(&checksum_path).await;

        ModelState::IntegrityMismatch { expected, actual }
    }
}

impl Default for DiskModelLibrary {
    fn default() -> Self {
        Self::from_env()
    }
}

impl ModelLibraryPort for DiskModelLibrary {
    async fn installed_state(&self, model: &ModelSpec) -> Result<ModelState, LibraryError> {
        let path = self.model_file_path(model);
        let file_exists =
            tokio::fs::try_exists(&path)
                .await
                .map_err(|err| LibraryError::Unreadable {
                    model: model.to_string(),
                    cause: err.to_string(),
                })?;

        if !file_exists {
            return Ok(ModelState::Missing);
        }

        if Self::recorded_digest(&self.checksum_file_path(model))
            .await
            .is_some()
        {
            return Ok(ModelState::Verified);
        }

        Ok(ModelState::Downloaded)
    }

    async fn commit_artifact(
        &self,
        model: &ModelSpec,
        artifact: &ModelArtifact,
    ) -> Result<ModelState, LibraryError> {
        let destination = self.model_file_path(model);
        Self::ensure_parent_dir(&destination, model).await?;

        let checksum_path = self.checksum_file_path(model);
        let _ = tokio::fs::remove_file(&checksum_path).await;

        let tags_path = self.tags_file_path(model);
        if model.tags().is_empty() {
            let _ = tokio::fs::remove_file(&tags_path).await;
        } else {
            let tags_payload = model
                .tags()
                .iter()
                .map(|tag| tag.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let _ = tokio::fs::write(&tags_path, tags_payload).await;
        }

        let staged = artifact.staged_at();
        if staged != destination {
            Self::place_staged_artifact(staged, &destination, model).await?;
        }

        Self::confirm_committed(&destination, model).await?;
        Self::place_companions(artifact, &destination, model).await?;

        let size_path = self.size_file_path(model);
        tokio::fs::write(&size_path, artifact.size().bytes().to_string())
            .await
            .map_err(|err| LibraryError::Unwritable {
                model: model.to_string(),
                cause: err.to_string(),
            })?;

        Ok(ModelState::Downloaded)
    }

    async fn verify_integrity(
        &self,
        model: &ModelSpec,
        expected: Option<Checksum>,
    ) -> Result<ModelState, LibraryError> {
        let path = self.model_file_path(model);
        if !self.file_present(&path, model).await? {
            return Ok(ModelState::Missing);
        }

        match expected {
            Some(expected_checksum) => self.verify_against(&path, model, expected_checksum).await,
            None => Ok(ModelState::Downloaded),
        }
    }

    async fn locate(&self, model: &ModelSpec) -> Result<InstalledModel, LibraryError> {
        let path = self.model_file_path(model);
        let metadata =
            tokio::fs::metadata(&path)
                .await
                .map_err(|err| LibraryError::Unreadable {
                    model: model.to_string(),
                    cause: err.to_string(),
                })?;

        let size = Self::recorded_size(&self.size_file_path(model))
            .await
            .unwrap_or_else(|| ByteLength::new(metadata.len()));
        let digest = Self::recorded_digest(&self.checksum_file_path(model)).await;

        let spec = if model.tags().is_empty() {
            let tags = Self::recorded_tags(&self.tags_file_path(model)).await;
            if tags.is_empty() {
                model.clone()
            } else {
                ModelSpec::new(model.repository().clone(), model.file().clone(), tags)
            }
        } else {
            model.clone()
        };

        Ok(InstalledModel::new(spec, path, size, digest))
    }
}

fn dirs_path() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
}

#[cfg(test)]
mod tests {
    use localnar_domain::{ModelFileName, ModelRepository, ModelRepositoryId};
    use tempfile::TempDir;

    use super::*;

    fn test_spec() -> ModelSpec {
        let identifier = ModelRepositoryId::parse("unsloth/Qwen3-8B-GGUF").expect("valid id");
        ModelSpec::new(
            ModelRepository::at_default_revision(identifier),
            ModelFileName::new("Qwen3-8B-Q4_K_M.gguf").expect("valid file name"),
            vec![],
        )
    }

    #[tokio::test]
    async fn missing_model_returns_missing_state() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let state = library.installed_state(&spec).await.expect("state query");
        assert_eq!(state, ModelState::Missing);
    }

    #[tokio::test]
    async fn commit_artifact_places_file_in_hierarchy() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let staged_dir = TempDir::new().expect("staged dir");
        let staged_file = staged_dir.path().join("downloaded.bin");
        tokio::fs::write(&staged_file, b"sample model payload")
            .await
            .expect("write staged");

        let artifact = ModelArtifact::new(&staged_file, ByteLength::new(20));
        let state = library
            .commit_artifact(&spec, &artifact)
            .await
            .expect("commit");
        assert_eq!(state, ModelState::Downloaded);

        let installed_state = library
            .installed_state(&spec)
            .await
            .expect("installed state");
        assert_eq!(installed_state, ModelState::Downloaded);
    }

    #[tokio::test]
    async fn commit_artifact_places_companion_files_alongside_primary() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();
        let staged_dir = TempDir::new().expect("staged dir");
        let primary = staged_dir.path().join("part-00001.gguf");
        let companion = staged_dir.path().join("part-00002.gguf");
        tokio::fs::write(&primary, b"primary")
            .await
            .expect("write primary");
        tokio::fs::write(&companion, b"companion")
            .await
            .expect("write companion");

        let artifact =
            ModelArtifact::new(&primary, ByteLength::new(15)).with_companions(vec![companion]);
        library
            .commit_artifact(&spec, &artifact)
            .await
            .expect("commit");

        let model_path = library.model_file_path(&spec);
        let directory = model_path.parent().expect("model directory");
        assert_eq!(
            tokio::fs::read(directory.join("part-00002.gguf"))
                .await
                .unwrap(),
            b"companion"
        );
    }

    /// Regression: a downloader (hf-hub) stages its artifact as a symlink into
    /// its own cache. Moving that link into the library would leave a dangling
    /// reference whose relative target no longer resolves, making the committed
    /// model read as `Missing`. Commit must materialize real bytes instead.
    #[tokio::test]
    async fn commit_of_symlink_artifact_materializes_real_file() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let staged_dir = TempDir::new().expect("staged dir");
        // A relative symlink, like hf-hub creates between its snapshot and blob.
        let blob = staged_dir.path().join("blob.bin");
        tokio::fs::write(&blob, b"hf model weights bytes")
            .await
            .expect("write blob");
        let staged_symlink = staged_dir.path().join("downloaded.gguf");
        std::os::unix::fs::symlink("blob.bin", &staged_symlink).expect("symlink");

        let artifact = ModelArtifact::new(
            &staged_symlink,
            ByteLength::new(b"hf model weights bytes".len() as u64),
        );
        let state = library
            .commit_artifact(&spec, &artifact)
            .await
            .expect("commit");
        assert_eq!(state, ModelState::Downloaded);

        // The committed model must be discoverable (not a dangling link).
        let installed_state = library
            .installed_state(&spec)
            .await
            .expect("installed state");
        assert_eq!(installed_state, ModelState::Downloaded);

        // And must hold the real bytes under the library root.
        let located = library.locate(&spec).await.expect("locate");
        let bytes = tokio::fs::read(located.path()).await.expect("read model");
        assert_eq!(bytes, b"hf model weights bytes");
    }

    #[tokio::test]
    async fn verify_integrity_with_matching_checksum_marks_verified() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let payload = b"correct model content bytes";
        let staged_dir = TempDir::new().expect("staged dir");
        let staged_file = staged_dir.path().join("staged.bin");
        tokio::fs::write(&staged_file, payload)
            .await
            .expect("write");

        let mut hasher = Sha256::new();
        hasher.update(payload);
        let expected_digest = Checksum::from_bytes(hasher.finalize().into());

        let artifact = ModelArtifact::new(&staged_file, ByteLength::new(payload.len() as u64));
        library
            .commit_artifact(&spec, &artifact)
            .await
            .expect("commit");

        let verify_result = library
            .verify_integrity(&spec, Some(expected_digest))
            .await
            .expect("verify");
        assert_eq!(verify_result, ModelState::Verified);

        let state_after = library.installed_state(&spec).await.expect("state");
        assert_eq!(state_after, ModelState::Verified);

        let located = library.locate(&spec).await.expect("locate");
        assert_eq!(located.digest(), Some(expected_digest));
        assert_eq!(located.size(), ByteLength::new(payload.len() as u64));
    }

    #[tokio::test]
    async fn verify_integrity_with_mismatching_checksum_reports_mismatch() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let payload = b"corrupted payload";
        let staged_dir = TempDir::new().expect("staged dir");
        let staged_file = staged_dir.path().join("staged.bin");
        tokio::fs::write(&staged_file, payload)
            .await
            .expect("write");

        let expected_digest = Checksum::from_bytes([0x99; 32]);
        let artifact = ModelArtifact::new(&staged_file, ByteLength::new(payload.len() as u64));
        library
            .commit_artifact(&spec, &artifact)
            .await
            .expect("commit");

        let verify_result = library
            .verify_integrity(&spec, Some(expected_digest))
            .await
            .expect("verify");

        let mut hasher = Sha256::new();
        hasher.update(payload);
        let actual_digest = Checksum::from_bytes(hasher.finalize().into());

        assert_eq!(
            verify_result,
            ModelState::IntegrityMismatch {
                expected: expected_digest,
                actual: actual_digest,
            }
        );
    }

    #[tokio::test]
    async fn verify_integrity_without_expected_digest_keeps_downloaded_state() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let staged_dir = TempDir::new().expect("staged dir");
        let staged_file = staged_dir.path().join("staged.bin");
        tokio::fs::write(&staged_file, b"payload")
            .await
            .expect("write");

        let artifact = ModelArtifact::new(&staged_file, ByteLength::new(7));
        library
            .commit_artifact(&spec, &artifact)
            .await
            .expect("commit");

        let verify_result = library.verify_integrity(&spec, None).await.expect("verify");
        assert_eq!(verify_result, ModelState::Downloaded);

        let located = library.locate(&spec).await.expect("locate");
        assert_eq!(located.digest(), None);
    }

    #[tokio::test]
    async fn locate_on_missing_model_returns_unreadable_error() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let result = library.locate(&spec).await;
        assert!(matches!(result, Err(LibraryError::Unreadable { .. })));
    }

    /// Regression: an install interrupted by an earlier defect can leave a
    /// symlink at the destination whose relative target does not resolve from
    /// the library. A later commit must take the destination over and install
    /// real bytes rather than fail against the stale link.
    #[tokio::test]
    async fn commit_over_a_dangling_destination_symlink_installs_real_bytes() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let destination = library.model_file_path(&spec);
        tokio::fs::create_dir_all(destination.parent().expect("parent"))
            .await
            .expect("create parent");
        std::os::unix::fs::symlink("../../blobs/vanished", &destination).expect("stale symlink");

        let staged_dir = TempDir::new().expect("staged dir");
        let staged_file = staged_dir.path().join("downloaded.gguf");
        tokio::fs::write(&staged_file, b"freshly downloaded weights")
            .await
            .expect("write staged");

        let artifact = ModelArtifact::new(
            &staged_file,
            ByteLength::new(b"freshly downloaded weights".len() as u64),
        );

        let state = library
            .commit_artifact(&spec, &artifact)
            .await
            .expect("commit over stale link");
        assert_eq!(state, ModelState::Downloaded);

        let installed_state = library
            .installed_state(&spec)
            .await
            .expect("installed state");
        assert_eq!(installed_state, ModelState::Downloaded);

        let bytes = tokio::fs::read(&destination).await.expect("read model");
        assert_eq!(bytes, b"freshly downloaded weights");
    }

    /// Regression: a symlink at the destination must never redirect the commit.
    /// Following it would write the model bytes outside the library root and
    /// clobber whatever the link happened to point at.
    #[tokio::test]
    async fn commit_never_writes_through_a_destination_symlink() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let outside_dir = TempDir::new().expect("outside dir");
        let bystander = outside_dir.path().join("unrelated.bin");
        tokio::fs::write(&bystander, b"unrelated file contents")
            .await
            .expect("write bystander");

        let destination = library.model_file_path(&spec);
        tokio::fs::create_dir_all(destination.parent().expect("parent"))
            .await
            .expect("create parent");
        std::os::unix::fs::symlink(&bystander, &destination).expect("escaping symlink");

        let staged_dir = TempDir::new().expect("staged dir");
        let staged_file = staged_dir.path().join("downloaded.gguf");
        tokio::fs::write(&staged_file, b"model weights")
            .await
            .expect("write staged");

        let artifact = ModelArtifact::new(&staged_file, ByteLength::new(13));
        library
            .commit_artifact(&spec, &artifact)
            .await
            .expect("commit over escaping link");

        let bystander_bytes = tokio::fs::read(&bystander).await.expect("read bystander");
        assert_eq!(bystander_bytes, b"unrelated file contents");

        let installed_bytes = tokio::fs::read(&destination).await.expect("read model");
        assert_eq!(installed_bytes, b"model weights");
    }

    /// Regression: reporting `Downloaded` for a destination that holds nothing
    /// makes the caller blame upstream for bytes the library lost.
    #[tokio::test]
    async fn commit_of_an_artifact_already_at_the_destination_keeps_it() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let destination = library.model_file_path(&spec);
        tokio::fs::create_dir_all(destination.parent().expect("parent"))
            .await
            .expect("create parent");
        tokio::fs::write(&destination, b"already in place")
            .await
            .expect("write destination");

        let artifact = ModelArtifact::new(&destination, ByteLength::new(16));
        let state = library
            .commit_artifact(&spec, &artifact)
            .await
            .expect("commit in place");
        assert_eq!(state, ModelState::Downloaded);

        let bytes = tokio::fs::read(&destination).await.expect("read model");
        assert_eq!(bytes, b"already in place");
    }

    #[tokio::test]
    async fn commit_of_an_absent_artifact_at_the_destination_reports_unwritable() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let destination = library.model_file_path(&spec);
        let artifact = ModelArtifact::new(&destination, ByteLength::new(16));

        let result = library.commit_artifact(&spec, &artifact).await;
        assert!(matches!(result, Err(LibraryError::Unwritable { .. })));

        let state = library.installed_state(&spec).await.expect("state");
        assert_eq!(state, ModelState::Missing);
    }

    #[tokio::test]
    async fn commit_of_an_absent_staged_artifact_reports_unwritable() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let staged_dir = TempDir::new().expect("staged dir");
        let artifact = ModelArtifact::new(
            staged_dir.path().join("never-downloaded.gguf"),
            ByteLength::new(10),
        );

        let result = library.commit_artifact(&spec, &artifact).await;
        assert!(matches!(result, Err(LibraryError::Unwritable { .. })));

        let state = library.installed_state(&spec).await.expect("state");
        assert_eq!(state, ModelState::Missing);
    }

    #[tokio::test]
    async fn commit_replaces_an_already_verified_model_and_clears_its_digest() {
        let temp_dir = TempDir::new().expect("temp dir");
        let library = DiskModelLibrary::new(temp_dir.path());
        let spec = test_spec();

        let first_payload = b"first installed payload";
        let staged_dir = TempDir::new().expect("staged dir");
        let first_staged = staged_dir.path().join("first.bin");
        tokio::fs::write(&first_staged, first_payload)
            .await
            .expect("write first");

        let mut hasher = Sha256::new();
        hasher.update(first_payload);
        let first_digest = Checksum::from_bytes(hasher.finalize().into());

        library
            .commit_artifact(
                &spec,
                &ModelArtifact::new(&first_staged, ByteLength::new(first_payload.len() as u64)),
            )
            .await
            .expect("first commit");
        library
            .verify_integrity(&spec, Some(first_digest))
            .await
            .expect("first verify");
        assert_eq!(
            library.installed_state(&spec).await.expect("state"),
            ModelState::Verified
        );

        let second_payload = b"second installed payload";
        let second_staged = staged_dir.path().join("second.bin");
        tokio::fs::write(&second_staged, second_payload)
            .await
            .expect("write second");

        let state = library
            .commit_artifact(
                &spec,
                &ModelArtifact::new(&second_staged, ByteLength::new(second_payload.len() as u64)),
            )
            .await
            .expect("second commit");
        assert_eq!(state, ModelState::Downloaded);
        assert_eq!(
            library.installed_state(&spec).await.expect("state"),
            ModelState::Downloaded
        );

        let bytes = tokio::fs::read(library.model_file_path(&spec))
            .await
            .expect("read model");
        assert_eq!(bytes, second_payload);

        let located = library.locate(&spec).await.expect("locate");
        assert_eq!(located.digest(), None);
    }
}
