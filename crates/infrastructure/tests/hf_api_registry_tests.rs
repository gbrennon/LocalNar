use std::sync::{Arc, Mutex};

use localnar_application::{errors::RegistryReadError, ports::outbound::RemoteModelRegistryPort};
use localnar_domain::{
    ByteLength, Checksum, ContextLength, ModelFileName, ModelRepository, ModelRepositoryId,
    ModelRevision, ParameterCount, SearchQuery,
};
use localnar_infrastructure::{HfApiRegistry, HubTransport, ReqwestHubTransport};
use serde::de::DeserializeOwned;

const SEARCH_PATH: &str = "api/models?search=qwen3 gguf&limit=10&expand%5B%5D=gguf";
const EMPTY_SEARCH_PATH: &str = "api/models?search=&limit=10&expand%5B%5D=gguf";
const QWEN_REVISION_PATH: &str = "api/models/Qwen/Qwen3-8B-GGUF/revision/main?blobs=true";
const UNSLOTH_REVISION_PATH: &str = "api/models/unsloth/Qwen3-8B-GGUF/revision/main?blobs=true";
const QWEN_REPO_INFO_PATH: &str = "api/models/Qwen/Qwen3-8B-GGUF";
const UNSLOTH_REPO_INFO_PATH: &str = "api/models/unsloth/Qwen3-8B-GGUF";
const QWEN_REPO_INFO_JSON: &str = r#"{ "tags": ["text-generation", "conversational"] }"#;
const UNSLOTH_REPO_INFO_JSON: &str = r#"{ "tags": ["tools", "roleplay"] }"#;
const NEMO_REPO_INFO_JSON: &str = r#"{ "tags": ["image-text-to-text", "vllm"] }"#;
const NEMO_SEARCH_PATH: &str =
    "api/models?search=mistralai/NemoChonk-Nano-95B-A7B-Preview&limit=10&expand%5B%5D=gguf";
const NEMO_REVISION_PATH: &str =
    "api/models/mistralai/NemoChonk-Nano-95B-A7B-Preview/revision/main?blobs=true";
const NEMO_REPO_INFO_PATH: &str = "api/models/mistralai/NemoChonk-Nano-95B-A7B-Preview";
const NEMO_CATALOG_JSON: &str = r#"[
    { "id": "mistralai/NemoChonk-Nano-95B-A7B-Preview" }
]"#;
const NEMO_REVISION_JSON: &str = r#"{
    "id": "mistralai/NemoChonk-Nano-95B-A7B-Preview",
    "siblings": [
        {
            "rfilename": "consolidated-00001-of-00004.safetensors",
            "size": 19998636842,
            "lfs": { "size": 19998636842, "sha256": "f7a6ffbcbe96242076b318ede8d13e9e38564722a32408d8518a8120ba25ba3e" }
        },
        {
            "rfilename": "consolidated-00002-of-00004.safetensors",
            "size": 19978548978,
            "lfs": { "size": 19978548978, "sha256": "6b7d762f3d42c0814af95b8072eeb80cf6fdf84bce5a11872cc76d8d7b5f156e" }
        },
        {
            "rfilename": "consolidated-00003-of-00004.safetensors",
            "size": 19998712196
        },
        {
            "rfilename": "consolidated-00004-of-00004.safetensors",
            "size": 3314684526
        }
    ]
}"#;

const INCOMPLETE_SEARCH_PATH: &str =
    "api/models?search=ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF&limit=10&expand%5B%5D=gguf";
const INCOMPLETE_REVISION_PATH: &str =
    "api/models/ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF/revision/main?blobs=true";
const INCOMPLETE_REPO_INFO_PATH: &str = "api/models/ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF";
const INCOMPLETE_CATALOG_JSON: &str = r#"[{ "id": "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF" }]"#;
const INCOMPLETE_REVISION_JSON: &str = r#"{
    "id": "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
    "siblings": [{
        "rfilename": "Qwen4-35B-A3B-GSQ-RCO-Q4_K_S-00001-of-00002.gguf",
        "size": 20480458752
    }]
}"#;
const INCOMPLETE_WITH_ALTERNATE_REVISION_JSON: &str = r#"{
    "id": "ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF",
    "siblings": [
        {
            "rfilename": "Qwen4-35B-A3B-GSQ-RCO-Q4_K_S-00001-of-00002.gguf",
            "size": 20480458752
        },
        {
            "rfilename": "Qwen4-35B-A3B-GSQ-RCO-Q4_K_M.gguf",
            "size": 5027784064
        }
    ]
}"#;

const CATALOG_JSON: &str = r#"[
    {
        "id": "Qwen/Qwen3-8B-GGUF",
        "gguf": { "total": 8190735360, "architecture": "qwen3", "context_length": 40960 }
    },
    {
        "id": "unsloth/Qwen3-8B-GGUF",
        "gguf": { "total": 8190735360, "architecture": "qwen3", "context_length": 40960 }
    }
]"#;

const QWEN_REVISION_JSON: &str = r#"{
    "id": "Qwen/Qwen3-8B-GGUF",
    "siblings": [
        { "rfilename": ".gitattributes", "size": 3083 },
        { "rfilename": "README.md", "size": 12000 },
        { "rfilename": "LICENSE", "size": 11343 },
        {
            "rfilename": "Qwen3-8B-Q8_0.gguf",
            "size": 8710000000,
            "lfs": { "size": 8710000000, "sha256": "b94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8" }
        },
        {
            "rfilename": "Qwen3-8B-Q4_K_M.gguf",
            "size": 5027784064,
            "lfs": { "size": 5027784064, "sha256": "a94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8" }
        }
    ]
}"#;

const UNSLOTH_REVISION_JSON: &str = r#"{
    "id": "unsloth/Qwen3-8B-GGUF",
    "siblings": [
        { "rfilename": ".gitattributes", "size": 3083 },
        {
            "rfilename": "Qwen3-8B-BF16.gguf",
            "size": 16388044384,
            "lfs": { "size": 16388044384, "sha256": "c94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8" }
        },
        {
            "rfilename": "Qwen3-8B-Q2_K.gguf",
            "size": 3281733440,
            "lfs": { "size": 3281733440, "sha256": "d94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8" }
        }
    ]
}"#;

/// A catalog that answers exactly the paths it was given and nothing else.
///
/// A path left out stands for an entry whose revision cannot be read, which is
/// how the adapter's tolerance of partial catalogs is exercised.
struct FakeCatalogTransport {
    answers: Vec<(String, String)>,
}

impl FakeCatalogTransport {
    fn answering(answers: &[(&str, &str)]) -> Self {
        Self {
            answers: answers
                .iter()
                .map(|(path, body)| ((*path).to_string(), (*body).to_string()))
                .collect(),
        }
    }
}

impl HubTransport for FakeCatalogTransport {
    async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, RegistryReadError> {
        let body = self
            .answers
            .iter()
            .find(|(known, _)| known == path)
            .map(|(_, body)| body)
            .ok_or_else(|| RegistryReadError::FileNotFound {
                repository: path.to_string(),
                file: String::new(),
            })?;

        serde_json::from_str(body).map_err(|_| RegistryReadError::Malformed {
            repository: path.to_string(),
        })
    }
}

/// A catalog whose host never answers.
struct FakeUnreachableTransport;

impl FakeUnreachableTransport {
    fn error() -> RegistryReadError {
        RegistryReadError::Unreachable {
            repository: "unsloth/Qwen3-8B-GGUF".to_string(),
            cause: "connection refused".to_string(),
        }
    }
}

impl HubTransport for FakeUnreachableTransport {
    async fn get_json<T: DeserializeOwned>(&self, _path: &str) -> Result<T, RegistryReadError> {
        Err(Self::error())
    }
}

fn query() -> SearchQuery {
    SearchQuery::new("qwen3 gguf").expect("the phrase carries text")
}

fn unsloth_repository() -> ModelRepository {
    ModelRepository::new(
        ModelRepositoryId::parse("unsloth/Qwen3-8B-GGUF").expect("valid id"),
        ModelRevision::new("main").expect("valid revision"),
    )
}

fn readable_catalog() -> FakeCatalogTransport {
    FakeCatalogTransport::answering(&[
        (SEARCH_PATH, CATALOG_JSON),
        (QWEN_REVISION_PATH, QWEN_REVISION_JSON),
        (UNSLOTH_REVISION_PATH, UNSLOTH_REVISION_JSON),
    ])
}

#[tokio::test]
async fn search_preserves_an_incomplete_multipart_model_as_unavailable() {
    let transport = FakeCatalogTransport::answering(&[
        (INCOMPLETE_SEARCH_PATH, INCOMPLETE_CATALOG_JSON),
        (INCOMPLETE_REVISION_PATH, INCOMPLETE_REVISION_JSON),
        (INCOMPLETE_REPO_INFO_PATH, r#"{ "tags": [] }"#),
    ]);
    let registry = HfApiRegistry::new(transport);

    let rows = registry
        .search_models(
            &SearchQuery::new("ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF").expect("valid query"),
        )
        .await
        .expect("search");

    assert_eq!(rows.len(), 1);
    assert!(!rows[0].availability().is_available());
    assert_eq!(
        rows[0].availability().reason(),
        Some("repository is missing shard `Qwen4-35B-A3B-GSQ-RCO-Q4_K_S-00002-of-00002.gguf`")
    );
}

#[tokio::test]
async fn search_uses_a_complete_alternate_weight_when_the_preferred_split_is_incomplete() {
    let transport = FakeCatalogTransport::answering(&[
        (INCOMPLETE_SEARCH_PATH, INCOMPLETE_CATALOG_JSON),
        (
            INCOMPLETE_REVISION_PATH,
            INCOMPLETE_WITH_ALTERNATE_REVISION_JSON,
        ),
        (INCOMPLETE_REPO_INFO_PATH, r#"{ "tags": [] }"#),
    ]);
    let registry = HfApiRegistry::new(transport);

    let rows = registry
        .search_models(
            &SearchQuery::new("ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF").expect("valid query"),
        )
        .await
        .expect("search");

    assert_eq!(
        rows[0].spec().file().as_str(),
        "Qwen4-35B-A3B-GSQ-RCO-Q4_K_M.gguf"
    );
}

#[tokio::test]
async fn search_describes_each_catalog_entry_as_a_single_row() {
    let registry = HfApiRegistry::new(readable_catalog());

    let rows = registry.search_models(&query()).await.expect("search");

    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter()
            .map(|row| row.name().to_string())
            .collect::<Vec<_>>(),
        vec!["Qwen/Qwen3-8B-GGUF", "unsloth/Qwen3-8B-GGUF"]
    );
}

#[tokio::test]
async fn search_rows_stand_for_the_weight_the_domain_chooses() {
    let registry = HfApiRegistry::new(readable_catalog());

    let rows = registry.search_models(&query()).await.expect("search");

    assert_eq!(
        rows.iter()
            .map(|row| row.spec().file().to_string())
            .collect::<Vec<_>>(),
        vec!["Qwen3-8B-Q4_K_M.gguf", "Qwen3-8B-Q2_K.gguf"]
    );
}

#[tokio::test]
async fn search_rows_carry_the_size_of_the_chosen_weight() {
    let registry = HfApiRegistry::new(readable_catalog());

    let rows = registry.search_models(&query()).await.expect("search");

    assert_eq!(
        rows.iter().map(|row| row.size()).collect::<Vec<_>>(),
        vec![
            ByteLength::new(5_027_784_064),
            ByteLength::new(3_281_733_440)
        ]
    );
}

#[tokio::test]
async fn search_rows_carry_the_precision_of_the_chosen_weight() {
    let registry = HfApiRegistry::new(readable_catalog());

    let rows = registry.search_models(&query()).await.expect("search");

    assert_eq!(
        rows.iter()
            .map(|row| row.quantization().map(|value| value.label().to_owned()))
            .collect::<Vec<_>>(),
        vec![Some("Q4_K_M".to_owned()), Some("Q2_K".to_owned())]
    );
}

#[tokio::test]
async fn search_rows_carry_the_serving_profile_the_catalog_disclosed() {
    let registry = HfApiRegistry::new(readable_catalog());

    let rows = registry.search_models(&query()).await.expect("search");
    let profile = rows
        .first()
        .expect("the catalog matched two models")
        .profile();

    assert_eq!(
        profile.parameters(),
        Some(ParameterCount::new(8_190_735_360))
    );
    assert_eq!(profile.context_length(), Some(ContextLength::new(40_960)));
}

#[tokio::test]
async fn search_leaves_out_an_entry_whose_revision_cannot_be_read() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[
        (SEARCH_PATH, CATALOG_JSON),
        (UNSLOTH_REVISION_PATH, UNSLOTH_REVISION_JSON),
    ]));

    let rows = registry.search_models(&query()).await.expect("search");

    assert_eq!(
        rows.iter()
            .map(|row| row.name().to_string())
            .collect::<Vec<_>>(),
        vec!["unsloth/Qwen3-8B-GGUF"]
    );
}

#[tokio::test]
async fn search_leaves_out_an_entry_that_publishes_no_installable_weight() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[
        (SEARCH_PATH, CATALOG_JSON),
        (
            QWEN_REVISION_PATH,
            r#"{ "siblings": [ { "rfilename": "README.md", "size": 12000 } ] }"#,
        ),
        (UNSLOTH_REVISION_PATH, UNSLOTH_REVISION_JSON),
    ]));

    let rows = registry.search_models(&query()).await.expect("search");

    assert_eq!(
        rows.iter()
            .map(|row| row.name().to_string())
            .collect::<Vec<_>>(),
        vec!["unsloth/Qwen3-8B-GGUF"]
    );
}

#[tokio::test]
async fn search_leaves_out_an_entry_whose_identifier_is_malformed() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[(
        SEARCH_PATH,
        r#"[ { "id": "no-owner-segment" } ]"#,
    )]));

    let rows = registry.search_models(&query()).await.expect("search");

    assert!(rows.is_empty());
}

#[tokio::test]
async fn search_when_a_catalog_entry_discloses_no_gguf_metadata_then_no_profile_is_invented() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[
        (SEARCH_PATH, r#"[ { "id": "unsloth/Qwen3-8B-GGUF" } ]"#),
        (UNSLOTH_REVISION_PATH, UNSLOTH_REVISION_JSON),
    ]));

    let rows = registry.search_models(&query()).await.expect("search");
    let profile = rows
        .first()
        .expect("the catalog matched one model")
        .profile();

    assert_eq!(profile.parameters(), None);
    assert_eq!(profile.context_length(), None);
}

#[tokio::test]
async fn search_propagates_a_transport_failure() {
    let registry = HfApiRegistry::new(FakeUnreachableTransport);

    let failure = registry
        .search_models(&query())
        .await
        .expect_err("an unreachable host must fail the search");

    assert_eq!(failure, FakeUnreachableTransport::error());
}

#[tokio::test]
async fn resolve_model_file_reads_the_size_and_digest_of_the_named_file() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[(
        UNSLOTH_REVISION_PATH,
        UNSLOTH_REVISION_JSON,
    )]));
    let repository = unsloth_repository();
    let file = ModelFileName::new("Qwen3-8B-Q2_K.gguf").expect("valid file name");

    let remote_file = registry
        .resolve_model_file(&repository, &file)
        .await
        .expect("resolve");

    assert_eq!(remote_file.repository(), &repository);
    assert_eq!(remote_file.file(), &file);
    assert_eq!(remote_file.size(), ByteLength::new(3_281_733_440));
    assert_eq!(
        remote_file.checksum(),
        Some(
            Checksum::parse("d94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8")
                .expect("valid digest")
        )
    );
}

const COMPLETE_MULTIPART_REVISION_JSON: &str = r#"{
    "id": "unsloth/Qwen3-8B-GGUF",
    "siblings": [
        {
            "rfilename": "Qwen3-8B-Q4_K_M-1-of-2.gguf",
            "size": 5027784064,
            "lfs": { "size": 5027784064, "sha256": "a94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8" }
        },
        {
            "rfilename": "Qwen3-8B-Q4_K_M-02-of-2.gguf",
            "size": 100,
            "lfs": { "size": 100, "sha256": "b94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8" }
        }
    ]
}"#;

const INCOMPLETE_MULTIPART_REVISION_JSON: &str = r#"{
    "id": "unsloth/Qwen3-8B-GGUF",
    "siblings": [
        {
            "rfilename": "Qwen3-8B-Q4_K_M-00001-of-00002.gguf",
            "size": 5027784064,
            "lfs": { "size": 5027784064, "sha256": "a94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8" }
        }
    ]
}"#;

#[tokio::test]
async fn resolve_model_file_preserves_the_actual_multipart_siblings() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[(
        UNSLOTH_REVISION_PATH,
        COMPLETE_MULTIPART_REVISION_JSON,
    )]));
    let file = ModelFileName::new("Qwen3-8B-Q4_K_M-1-of-2.gguf").expect("valid file name");

    let remote_file = registry
        .resolve_model_file(&unsloth_repository(), &file)
        .await
        .expect("resolve");

    let parts = remote_file
        .parts()
        .iter()
        .map(ModelFileName::as_str)
        .collect::<Vec<_>>();
    assert_eq!(
        parts,
        vec![
            "Qwen3-8B-Q4_K_M-1-of-2.gguf",
            "Qwen3-8B-Q4_K_M-02-of-2.gguf",
        ]
    );
}

#[tokio::test]
async fn resolve_model_file_rejects_a_missing_multipart_sibling() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[(
        UNSLOTH_REVISION_PATH,
        INCOMPLETE_MULTIPART_REVISION_JSON,
    )]));
    let file = ModelFileName::new("Qwen3-8B-Q4_K_M-00001-of-00002.gguf").expect("valid file name");

    let failure = registry
        .resolve_model_file(&unsloth_repository(), &file)
        .await
        .expect_err("a missing multipart sibling must be reported");

    assert_eq!(
        failure,
        RegistryReadError::FileNotFound {
            repository: unsloth_repository().to_string(),
            file: "Qwen3-8B-Q4_K_M-00002-of-00002.gguf".to_string(),
        }
    );
}

#[tokio::test]
async fn resolve_model_file_attaches_capability_tags_from_repo_info() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[
        (UNSLOTH_REVISION_PATH, UNSLOTH_REVISION_JSON),
        (UNSLOTH_REPO_INFO_PATH, UNSLOTH_REPO_INFO_JSON),
    ]));
    let repository = unsloth_repository();
    let file = ModelFileName::new("Qwen3-8B-Q2_K.gguf").expect("valid file name");

    let remote_file = registry
        .resolve_model_file(&repository, &file)
        .await
        .expect("resolve");

    let tags = remote_file
        .tags()
        .iter()
        .map(|tag| tag.as_str())
        .collect::<Vec<_>>();
    assert_eq!(tags, vec!["tools", "roleplay"]);
}

#[tokio::test]
async fn resolve_model_file_reports_the_file_as_missing_when_the_revision_omits_it() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[(
        UNSLOTH_REVISION_PATH,
        UNSLOTH_REVISION_JSON,
    )]));
    let file = ModelFileName::new("Qwen3-8B-Q4_K_M.gguf").expect("valid file name");

    let failure = registry
        .resolve_model_file(&unsloth_repository(), &file)
        .await
        .expect_err("an absent file must be reported");

    assert_eq!(
        failure,
        RegistryReadError::FileNotFound {
            repository: unsloth_repository().to_string(),
            file: file.to_string(),
        }
    );
}

#[tokio::test]
async fn resolve_model_file_propagates_a_transport_failure() {
    let registry = HfApiRegistry::new(FakeUnreachableTransport);
    let file = ModelFileName::new("Qwen3-8B-Q4_K_M.gguf").expect("valid file name");

    let failure = registry
        .resolve_model_file(&unsloth_repository(), &file)
        .await
        .expect_err("an unreachable host must fail the resolution");

    assert_eq!(failure, FakeUnreachableTransport::error());
}

const MIXED_REVISION_JSON: &str = r#"{
    "id": "unsloth/Qwen3-8B-GGUF",
    "siblings": [
        { "rfilename": "README.md", "size": 12000 },
        { "rfilename": "config.json", "size": 900 },
        { "rfilename": "Qwen3-8B-Q4_K_M.gguf", "size": 5027784064, "lfs": { "size": 5027784064, "sha256": "a94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8" } }
    ]
}"#;

const MIXED_REVISION_PATH: &str = "api/models/unsloth/Qwen3-8B-GGUF/revision/main?blobs=true";

#[tokio::test]
async fn non_installable_formats_are_filtered_out_before_the_domain_sees_them() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[(
        MIXED_REVISION_PATH,
        MIXED_REVISION_JSON,
    )]));
    let repository = unsloth_repository();
    let readme = ModelFileName::new("README.md").expect("valid file name");

    let failure = registry
        .resolve_model_file(&repository, &readme)
        .await
        .expect_err("README.md must be filtered before the domain");

    assert_eq!(
        failure,
        RegistryReadError::FileNotFound {
            repository: repository.to_string(),
            file: readme.to_string(),
        }
    );
}

const MMPROJ_REVISION_JSON: &str = r#"{
    "id": "unsloth/Qwen3-8B-GGUF",
    "siblings": [
        { "rfilename": "README.md", "size": 12000 },
        { "rfilename": "mmproj-F16.gguf", "size": 904000000, "lfs": { "size": 904000000, "sha256": "b94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8" } },
        { "rfilename": "Qwen3-8B-Q4_K_M.gguf", "size": 5027784064, "lfs": { "size": 5027784064, "sha256": "a94a8fe5ccb19ba61c4c0873d391e987982fbbd3fdf96d1b0f6a55a0f9f0f7e8" } }
    ]
}"#;

#[tokio::test]
async fn mmproj_projectors_are_filtered_out_before_the_domain_sees_them() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[(
        MIXED_REVISION_PATH,
        MMPROJ_REVISION_JSON,
    )]));
    let repository = unsloth_repository();
    let mmproj = ModelFileName::new("mmproj-F16.gguf").expect("valid file name");

    let failure = registry
        .resolve_model_file(&repository, &mmproj)
        .await
        .expect_err("mmproj-F16.gguf must be filtered before the domain");

    assert_eq!(
        failure,
        RegistryReadError::FileNotFound {
            repository: repository.to_string(),
            file: mmproj.to_string(),
        }
    );
}

#[tokio::test]
async fn search_finds_a_safetensors_repository_without_a_gguf_filter() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[
        (NEMO_SEARCH_PATH, NEMO_CATALOG_JSON),
        (NEMO_REVISION_PATH, NEMO_REVISION_JSON),
        (NEMO_REPO_INFO_PATH, NEMO_REPO_INFO_JSON),
    ]));
    let query = SearchQuery::new("mistralai/NemoChonk-Nano-95B-A7B-Preview").expect("query");

    let rows = registry.search_models(&query).await.expect("search");

    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].name().as_str(),
        "mistralai/NemoChonk-Nano-95B-A7B-Preview"
    );
    assert_eq!(
        rows[0].spec().file().as_str(),
        "consolidated-00001-of-00004.safetensors"
    );
}

#[tokio::test]
async fn multipart_search_row_reports_the_total_size_of_all_actual_parts() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[
        (NEMO_SEARCH_PATH, NEMO_CATALOG_JSON),
        (NEMO_REVISION_PATH, NEMO_REVISION_JSON),
        (NEMO_REPO_INFO_PATH, NEMO_REPO_INFO_JSON),
    ]));
    let query = SearchQuery::new("mistralai/NemoChonk-Nano-95B-A7B-Preview").expect("query");

    let rows = registry.search_models(&query).await.expect("search");

    assert_eq!(rows[0].size(), ByteLength::new(63_290_582_542));
}

#[tokio::test]
async fn search_rows_carry_the_capabilities_from_model_repo_info() {
    let registry = HfApiRegistry::new(FakeCatalogTransport::answering(&[
        (SEARCH_PATH, CATALOG_JSON),
        (QWEN_REVISION_PATH, QWEN_REVISION_JSON),
        (UNSLOTH_REVISION_PATH, UNSLOTH_REVISION_JSON),
        (QWEN_REPO_INFO_PATH, QWEN_REPO_INFO_JSON),
        (UNSLOTH_REPO_INFO_PATH, UNSLOTH_REPO_INFO_JSON),
    ]));

    let rows = registry.search_models(&query()).await.expect("search");
    let qwen_tags = rows
        .first()
        .expect("qwen row")
        .tags()
        .iter()
        .map(|tag| tag.as_str())
        .collect::<Vec<_>>();
    let unsloth_tags = rows
        .get(1)
        .expect("unsloth row")
        .tags()
        .iter()
        .map(|tag| tag.as_str())
        .collect::<Vec<_>>();

    assert_eq!(qwen_tags, vec!["text-generation", "conversational"]);
    assert_eq!(unsloth_tags, vec!["tools", "roleplay"]);
}

struct RecordingTransport {
    catalog: FakeCatalogTransport,
    recorded_paths: Arc<Mutex<Vec<String>>>,
}

impl RecordingTransport {
    fn new(catalog: FakeCatalogTransport, recorded_paths: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            catalog,
            recorded_paths,
        }
    }
}

impl HubTransport for RecordingTransport {
    async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, RegistryReadError> {
        self.recorded_paths
            .lock()
            .expect("lock recorded paths")
            .push(path.to_string());
        self.catalog.get_json(path).await
    }
}

#[tokio::test]
async fn search_requests_paths_with_api_models_prefix_without_nesting() {
    let paths = Arc::new(Mutex::new(Vec::<String>::new()));
    let recording = RecordingTransport::new(
        FakeCatalogTransport::answering(&[
            (SEARCH_PATH, CATALOG_JSON),
            (QWEN_REVISION_PATH, QWEN_REVISION_JSON),
            (UNSLOTH_REVISION_PATH, UNSLOTH_REVISION_JSON),
            (QWEN_REPO_INFO_PATH, QWEN_REPO_INFO_JSON),
            (UNSLOTH_REPO_INFO_PATH, UNSLOTH_REPO_INFO_JSON),
        ]),
        Arc::clone(&paths),
    );
    let registry = HfApiRegistry::new(recording);

    let _ = registry.search_models(&query()).await.expect("search");

    let captured = paths.lock().expect("lock paths").clone();
    assert!(!captured.is_empty());
    for requested_path in &captured {
        assert!(
            requested_path.starts_with("api/models"),
            "expected path to start with api/models, got: {requested_path}"
        );
        assert!(
            !requested_path.contains("api/api"),
            "expected path to not contain duplicate api segment, got: {requested_path}"
        );
    }
}

#[tokio::test]
async fn empty_search_requests_the_default_catalog_path() {
    let paths = Arc::new(Mutex::new(Vec::<String>::new()));
    let recording = RecordingTransport::new(
        FakeCatalogTransport::answering(&[
            (EMPTY_SEARCH_PATH, CATALOG_JSON),
            (QWEN_REVISION_PATH, QWEN_REVISION_JSON),
            (UNSLOTH_REVISION_PATH, UNSLOTH_REVISION_JSON),
            (QWEN_REPO_INFO_PATH, QWEN_REPO_INFO_JSON),
            (UNSLOTH_REPO_INFO_PATH, UNSLOTH_REPO_INFO_JSON),
        ]),
        Arc::clone(&paths),
    );
    let registry = HfApiRegistry::new(recording);
    let empty_query = SearchQuery::new("").expect("empty catalog query");

    let _ = registry.search_models(&empty_query).await.expect("search");

    assert_eq!(
        paths.lock().expect("lock paths").first(),
        Some(&EMPTY_SEARCH_PATH.to_string())
    );
}

#[test]
fn reqwest_hub_transport_formats_api_paths_without_duplicate_api_prefix() {
    let transport =
        ReqwestHubTransport::new("https://huggingface.co", None).expect("transport construction");

    assert_eq!(transport.endpoint(), "https://huggingface.co");
    assert_eq!(
        transport.url_for("api/models?search=qwen3&limit=10&expand%5B%5D=gguf"),
        "https://huggingface.co/api/models?search=qwen3&limit=10&expand%5B%5D=gguf"
    );
    assert_eq!(
        transport.url_for("api/models/unsloth/Qwen3-8B-GGUF"),
        "https://huggingface.co/api/models/unsloth/Qwen3-8B-GGUF"
    );
}
