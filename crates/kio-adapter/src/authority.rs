//! Non-secret recipient identities derived from device adapter configuration.
//! Destinations, credential references, and managed HTTPS trust identify secret recipients.

use serde::{Deserialize, Serialize};

use crate::local_embedding::GENERIC_LOCAL_EMBEDDING_TOOL_ID;
use crate::tool_lock::{self, AdapterRuntimeSettings, DeclaredAdapter};
use crate::{AdapterError, Result};

const MISTRAL_OCR_AND_BATCH_DESTINATIONS: &str = "https://api.mistral.ai/v1/batch/jobs|https://api.mistral.ai/v1/files|https://api.mistral.ai/v1/ocr";
const GEMINI_API_ORIGIN: &str = "https://generativelanguage.googleapis.com";
const ONLINE_TRANSPORT_BINDING: &str = "web-pki:https-only:no-proxy:no-redirect";

/// The selected runtime role and adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeExecutionIdentityRequest<'a> {
    pub role: &'a str,
    pub tool_id: &'a str,
}

/// Stable, non-secret identity used for secret confirmation and send-time
/// matching.  Credential references never contain credential material; local
/// trust binds the read-only managed CA lifecycle identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeExecutionIdentity {
    pub role: String,
    pub tool_id: String,
    pub execution_mode: String,
    /// Pipe-delimited, lexically sorted production request destinations.
    /// Each entry is a route that can receive user content; polling and
    /// provider inventory routes are not egress destinations.
    pub canonical_destination: String,
    /// `env:<variable-name>`, an opaque `plain:tools.toml:<role>` slot, or
    /// `unconfigured` when the current client has no credential source.
    pub credential_binding: String,
    pub trust_binding: String,
}

/// Build an identity for the runtime declaration owned by the composition
/// root. Built-in online targets retain their fixed destination identity when a
/// declaration is absent, but expose their missing credential as
/// `unconfigured`; unsupported and declared-invalid targets fail closed.
pub fn runtime_execution_identity(
    settings: &AdapterRuntimeSettings,
    request: RuntimeExecutionIdentityRequest<'_>,
) -> Result<RuntimeExecutionIdentity> {
    settings.role_credentials_ready(request.role)?;
    let declared = settings.declared_adapter(request.role);
    if let Some(declared) = declared.as_ref() {
        tool_lock::validate_declared_runtime_target(request.role, declared)?;
    }

    match request.role {
        "markdown" => markdown_identity(settings, request, declared.as_ref()),
        "embedding" => embedding_identity(settings, request, declared.as_ref()),
        // `tool_lock` currently reserves this role, so it cannot supply a
        // registered, validated local reranker.  There is also no online
        // rerank implementation to describe.  Do not mint an approval for
        // either imagined target.
        "rerank" => Err(schema("rerank has no registered supported runtime")),
        role => Err(schema(format!("unsupported adapter role `{role}`"))),
    }
}

fn markdown_identity(
    settings: &AdapterRuntimeSettings,
    request: RuntimeExecutionIdentityRequest<'_>,
    declared: Option<&DeclaredAdapter>,
) -> Result<RuntimeExecutionIdentity> {
    let tool_id = effective_tool_id(declared, "mistral_ocr_markdownize", "paddleocr_vl_local");
    require_requested_tool_id(request.tool_id, tool_id)?;
    match tool_id {
        "mistral_ocr_markdownize" => online_identity(
            request,
            tool_id,
            declared,
            MISTRAL_OCR_AND_BATCH_DESTINATIONS,
        ),
        "paddleocr_vl_local" => local_identity(settings, request, tool_id, declared),
        _ => Err(schema("declared markdown target is unsupported")),
    }
}

fn embedding_identity(
    settings: &AdapterRuntimeSettings,
    request: RuntimeExecutionIdentityRequest<'_>,
    declared: Option<&DeclaredAdapter>,
) -> Result<RuntimeExecutionIdentity> {
    let tool_id = declared
        .and_then(|declared| declared.tool_id.as_deref())
        .unwrap_or("gemini_embedding_2");
    require_requested_tool_id(request.tool_id, tool_id)?;
    match tool_id {
        "gemini_embedding_2" => {
            let model = declared
                .and_then(|declared| declared.model.as_deref())
                .unwrap_or("gemini-embedding-2");
            let destination = format!(
                "{GEMINI_API_ORIGIN}/v1beta/models/{model}:asyncBatchEmbedContent|{GEMINI_API_ORIGIN}/v1beta/models/{model}:batchEmbedContents"
            );
            online_identity(request, tool_id, declared, &destination)
        }
        GENERIC_LOCAL_EMBEDDING_TOOL_ID => local_identity(settings, request, tool_id, declared),
        _ => Err(schema("declared embedding target is unsupported")),
    }
}

fn effective_tool_id<'a>(
    declared: Option<&'a DeclaredAdapter>,
    online: &'static str,
    offline: &'static str,
) -> &'a str {
    declared
        .and_then(|declared| declared.tool_id.as_deref())
        .unwrap_or_else(|| {
            if declared.and_then(|declared| declared.kind.as_deref()) == Some("offline_api") {
                offline
            } else {
                online
            }
        })
}

fn online_identity(
    request: RuntimeExecutionIdentityRequest<'_>,
    tool_id: &str,
    declared: Option<&DeclaredAdapter>,
    canonical_destination: &str,
) -> Result<RuntimeExecutionIdentity> {
    let credential_binding = credential_binding(
        declared.and_then(|declared| declared.auth.as_deref()),
        request.role,
    )?;
    Ok(RuntimeExecutionIdentity {
        role: request.role.to_owned(),
        tool_id: tool_id.to_owned(),
        execution_mode: "online_api".to_owned(),
        canonical_destination: canonical_destination.to_owned(),
        credential_binding,
        trust_binding: ONLINE_TRANSPORT_BINDING.to_owned(),
    })
}

fn local_identity(
    settings: &AdapterRuntimeSettings,
    request: RuntimeExecutionIdentityRequest<'_>,
    tool_id: &str,
    declared: Option<&DeclaredAdapter>,
) -> Result<RuntimeExecutionIdentity> {
    let url = declared
        .ok_or_else(|| schema("offline_api adapter has no declaration"))?
        .url
        .as_deref()
        .ok_or_else(|| schema("offline_api adapter has no declared url"))?;
    let destination = crate::local_peer::validate_local_url(url)?;
    Ok(RuntimeExecutionIdentity {
        role: request.role.to_owned(),
        tool_id: tool_id.to_owned(),
        execution_mode: "offline_api".to_owned(),
        canonical_destination: destination,
        credential_binding: "none".to_owned(),
        // Identity lookup reads only non-secret lifecycle metadata. Actual
        // endpoint construction validates CA bytes and retains its lock. Secret confirmation binds the managed
        // lifecycle generation, preventing an A→B→A CA sequence from
        // reviving a confirmation recorded for the original A generation.
        trust_binding: settings.local_peer_trust_binding_for_url(url)?,
    })
}

fn credential_binding(auth: Option<&str>, role: &str) -> Result<String> {
    let Some(auth) = auth else {
        return Ok("unconfigured".to_owned());
    };
    if let Some(name) = auth.strip_prefix("env:") {
        if name.is_empty() {
            return Err(schema("credential environment variable name is empty"));
        }
        return Ok(format!("env:{name}"));
    }
    if auth.strip_prefix("plain:").is_some() {
        // `DeclaredAdapter.auth` contains the literal form.  It must never be
        // copied or hashed here; this role slot is the only persisted binding.
        return Ok(format!("plain:tools.toml:{role}"));
    }
    Err(schema(
        "adapter auth binding must start with env: or plain:",
    ))
}

fn require_requested_tool_id(requested: &str, effective: &str) -> Result<()> {
    if requested == effective {
        Ok(())
    } else {
        Err(schema(format!(
            "app supplied tool_id `{requested}` does not match effective runtime `{effective}`"
        )))
    }
}

fn schema(message: impl Into<String>) -> AdapterError {
    AdapterError::ConfigSchema(message.into())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    #[cfg(unix)]
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::tool_lock::AdapterRuntimeSettings;

    fn declared(tool_id: &str, kind: &str, auth: &str) -> DeclaredAdapter {
        DeclaredAdapter {
            tool_id: Some(tool_id.to_owned()),
            kind: Some(kind.to_owned()),
            auth: Some(auth.to_owned()),
            model: Some(
                if tool_id == "gemini_embedding_2" {
                    "gemini-embedding-2"
                } else {
                    "mistral-ocr-2505"
                }
                .to_owned(),
            ),
            ..DeclaredAdapter::default()
        }
    }

    fn with_declaration<T>(
        role: &str,
        declaration: DeclaredAdapter,
        operation: impl FnOnce(&AdapterRuntimeSettings) -> T,
    ) -> T {
        let mut declarations = HashMap::new();
        declarations.insert(role.to_owned(), declaration);
        operation(&AdapterRuntimeSettings {
            declarations,
            ..AdapterRuntimeSettings::default()
        })
    }

    #[test]
    fn undeclared_builtin_uses_the_catalog_default_without_reading_its_secret() {
        let settings = &AdapterRuntimeSettings::default();
        let identity = runtime_execution_identity(
            settings,
            RuntimeExecutionIdentityRequest {
                role: "embedding",
                tool_id: "gemini_embedding_2",
            },
        )
        .unwrap();
        assert_eq!(identity.credential_binding, "unconfigured");
        assert!(
            identity
                .canonical_destination
                .contains(":batchEmbedContents")
        );
    }

    #[test]
    fn mistral_identity_covers_sync_and_batch_send_routes_without_reading_secret() {
        with_declaration(
            "markdown",
            declared(
                "mistral_ocr_markdownize",
                "online_api",
                "env:MISTRAL_API_KEY",
            ),
            |settings| {
                let identity = runtime_execution_identity(
                    settings,
                    RuntimeExecutionIdentityRequest {
                        role: "markdown",
                        tool_id: "mistral_ocr_markdownize",
                    },
                )
                .unwrap();
                assert_eq!(identity.execution_mode, "online_api");
                assert_eq!(identity.credential_binding, "env:MISTRAL_API_KEY");
                assert_eq!(
                    identity.canonical_destination,
                    MISTRAL_OCR_AND_BATCH_DESTINATIONS
                );
            },
        );
    }

    #[test]
    fn gemini_identity_covers_sync_and_async_batch_send_routes() {
        crate::tool_lock::with_test_role_auth("embedding", |settings| {
            let mut settings = settings.clone();
            let source = "[embedding.gemini_embedding_2]\nkind = \"online_api\"\nmodel = \"gemini-embedding-2\"\nauth = \"plain:NEVER_PERSIST_THIS\"\n";
            std::fs::write(settings.tools_toml_path.as_ref().unwrap(), source).unwrap();
            let value = toml::from_str(source).unwrap();
            settings.declarations.insert(
                "embedding".into(),
                crate::tool_lock::declared_adapter_for_role(&value, "embedding").unwrap(),
            );
            let identity = runtime_execution_identity(
                &settings,
                RuntimeExecutionIdentityRequest {
                    role: "embedding",
                    tool_id: "gemini_embedding_2",
                },
            )
            .unwrap();
            assert_eq!(identity.credential_binding, "plain:tools.toml:embedding");
            assert!(!format!("{identity:?}").contains("NEVER_PERSIST_THIS"));
            assert!(
                identity
                    .canonical_destination
                    .contains(":batchEmbedContents")
            );
            assert!(
                identity
                    .canonical_destination
                    .contains(":asyncBatchEmbedContent")
            );
        });
    }

    #[test]
    fn supplied_tool_must_match_effective_runtime() {
        with_declaration(
            "markdown",
            declared(
                "mistral_ocr_markdownize",
                "online_api",
                "env:MISTRAL_API_KEY",
            ),
            |settings| {
                assert!(
                    runtime_execution_identity(
                        settings,
                        RuntimeExecutionIdentityRequest {
                            role: "markdown",
                            tool_id: "paddleocr_vl_local",
                        }
                    )
                    .is_err()
                );
            },
        );
    }

    #[test]
    fn declared_online_target_without_auth_exposes_an_unconfigured_binding() {
        let mut declaration = declared("gemini_embedding_2", "online_api", "env:unused");
        declaration.auth = None;
        with_declaration("embedding", declaration, |settings| {
            let identity = runtime_execution_identity(
                settings,
                RuntimeExecutionIdentityRequest {
                    role: "embedding",
                    tool_id: "gemini_embedding_2",
                },
            )
            .unwrap();
            assert_eq!(identity.credential_binding, "unconfigured");
        });
    }

    #[test]
    fn declared_credential_reference_changes_the_identity_from_unconfigured() {
        let settings = &AdapterRuntimeSettings::default();
        let unconfigured = runtime_execution_identity(
            settings,
            RuntimeExecutionIdentityRequest {
                role: "markdown",
                tool_id: "mistral_ocr_markdownize",
            },
        )
        .unwrap();
        with_declaration(
            "markdown",
            declared(
                "mistral_ocr_markdownize",
                "online_api",
                "env:MISTRAL_API_KEY",
            ),
            |settings| {
                let configured = runtime_execution_identity(
                    settings,
                    RuntimeExecutionIdentityRequest {
                        role: "markdown",
                        tool_id: "mistral_ocr_markdownize",
                    },
                )
                .unwrap();
                assert_ne!(configured, unconfigured);
                assert_eq!(configured.credential_binding, "env:MISTRAL_API_KEY");
            },
        );
    }

    #[cfg(unix)]
    #[test]
    fn local_identity_binds_exact_endpoint_and_managed_lifecycle() {
        let directory = tempfile::Builder::new()
            .prefix("kio-authority-local-")
            .tempdir_in(std::env::current_dir().unwrap())
            .unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let rcgen::CertifiedKey { cert, .. } =
            rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
        let ca_path = directory.path().join("peer-ca.pem");
        fs::write(&ca_path, cert.pem()).unwrap();
        fs::set_permissions(&ca_path, fs::Permissions::from_mode(0o600)).unwrap();
        let trust_digest = crate::local_peer::capture_private_local_trust(&ca_path).unwrap();

        let declaration = DeclaredAdapter {
            tool_id: Some(GENERIC_LOCAL_EMBEDDING_TOOL_ID.to_owned()),
            kind: Some("offline_api".to_owned()),
            url: Some("https://127.0.0.1:8443/".to_owned()),
            model: Some("test-embedding".to_owned()),
            local_embedding: Some(crate::tool_lock::test_local_embedding_options()),
            ..DeclaredAdapter::default()
        };
        let mut declarations = HashMap::new();
        declarations.insert("embedding".to_owned(), declaration);
        {
            let settings = &AdapterRuntimeSettings {
                declarations,
                local_peer_ca_path: Some(ca_path),
                local_peer_trust_digest: Some(trust_digest),
                local_peer_trust_binding: Some("local-ca:v1:g1:sha256:test".to_owned()),
                ..AdapterRuntimeSettings::default()
            };
            let identity = runtime_execution_identity(
                settings,
                RuntimeExecutionIdentityRequest {
                    role: "embedding",
                    tool_id: GENERIC_LOCAL_EMBEDDING_TOOL_ID,
                },
            )
            .unwrap();
            assert_eq!(identity.canonical_destination, "https://127.0.0.1:8443/");
            assert_eq!(identity.trust_binding, "local-ca:v1:g1:sha256:test");
            assert_eq!(identity.credential_binding, "none");
        };
    }

    #[test]
    fn local_http_identity_is_exact_and_requires_no_ca_or_auth() {
        let declaration = DeclaredAdapter {
            tool_id: Some(GENERIC_LOCAL_EMBEDDING_TOOL_ID.to_owned()),
            kind: Some("offline_api".to_owned()),
            url: Some("http://127.0.0.1:8443/model/".to_owned()),
            model: Some("test-embedding".to_owned()),
            local_embedding: Some(crate::tool_lock::test_local_embedding_options()),
            ..DeclaredAdapter::default()
        };
        with_declaration("embedding", declaration, |settings| {
            let identity = runtime_execution_identity(
                settings,
                RuntimeExecutionIdentityRequest {
                    role: "embedding",
                    tool_id: GENERIC_LOCAL_EMBEDDING_TOOL_ID,
                },
            )
            .expect("unauthenticated local HTTP identity has no CA prerequisite");
            assert_eq!(
                identity.canonical_destination,
                "http://127.0.0.1:8443/model/"
            );
            assert_eq!(identity.credential_binding, "none");
            assert_eq!(
                identity.trust_binding,
                crate::local_peer::HTTP_UNAUTHENTICATED_TRUST_BINDING
            );
        });
    }
}
