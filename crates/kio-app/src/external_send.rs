//! Device-wide permission for new content and explicit scope/recipient secret consent.
use crate::object_persistence::adapter_to_kio;
use crate::private_state::{self, PrivateState};
use crate::response::adapter::*;
use crate::response::{CommandResponse, Completion, ResponseBody};
use kio_adapter::authority::{RuntimeExecutionIdentityRequest, runtime_execution_identity};
use kio_adapter::catalog::GENERIC_LOCAL_EMBEDDING_TOOL_ID;
use kio_adapter::tool_lock::AdapterRuntimeSettings;
use kio_core::cas::{canonical_json_bytes, hash_bytes};
use kio_core::control::ControlHandle;
use kio_core::management::validate_live_chain;
use kio_core::scope::Repository;
use kio_core::store_dir::{Publication, StoreDirectory};
use kio_core::{ExitCode, KioError, Result};
use kio_pipeline::policy::CurrentPolicyEvaluator;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdapterRole {
    Markdown,
    Embedding,
}

impl AdapterRole {
    fn as_str(self) -> &'static str {
        match self {
            Self::Markdown => "markdown",
            Self::Embedding => "embedding",
        }
    }
}

fn tool_role(tool: &str) -> Option<AdapterRole> {
    match tool {
        "gemini_embedding_2" | GENERIC_LOCAL_EMBEDDING_TOOL_ID => Some(AdapterRole::Embedding),
        "mistral_ocr_markdownize" | "paddleocr_vl_local" => Some(AdapterRole::Markdown),
        _ => None,
    }
}

fn configured_profile(
    adapter_settings: &Arc<AdapterRuntimeSettings>,
    repo: &Repository,
    role: AdapterRole,
) -> Result<Option<(String, String)>> {
    adapter_settings
        .role_configuration_ready(role.as_str())
        .map_err(crate::object_persistence::adapter_to_kio)?;
    // Validate the declared role before its optional execution resolver: an
    // invalid declaration must remain an error, not look like an absent lane.
    if let Some(declared) = adapter_settings.declared_adapter(role.as_str()) {
        kio_adapter::tool_lock::validate_declared_runtime_target(role.as_str(), &declared)
            .map_err(crate::object_persistence::adapter_to_kio)?;
    }
    let (tool_id, profile) = match role {
        AdapterRole::Markdown => {
            let profile = match kio_adapter::catalog::active_local_ocr_execution_with_control(
                adapter_settings,
                repo.control(),
            ) {
                Some(execution) => kio_adapter::local_ocr_markdownize::profile_for(execution),
                // Existing tasks still select the built-in recipient without a
                // credential declaration. Dispatch reports the auth hold.
                None => crate::index::pipeline::online_markdownize_profile(),
            };
            (profile.adapter_id, profile.tool_profile_hash)
        }
        AdapterRole::Embedding => {
            let Some(execution) =
                crate::embedding::admission::embedding_execution(adapter_settings, repo.control())
            else {
                return Ok(None);
            };
            // A library has no external recipient to approve.
            if !execution.uses_endpoint() {
                return Ok(None);
            }
            let profile = crate::embedding::admission::declared_embedding_profile(
                adapter_settings,
                execution,
            )?;
            (profile.tool_id, profile.profile_hash)
        }
    };
    Ok(Some((tool_id, profile)))
}

pub(crate) fn online_markdown_configured(
    settings: &AdapterRuntimeSettings,
    control: &ControlHandle,
) -> bool {
    #[cfg(debug_assertions)]
    if control.debug().adapters.mistral_ocr.known().is_some()
        || control.debug().adapters.mistral_batch.known().is_some()
    {
        return true;
    }
    let _ = control;
    settings
        .declared_adapter("markdown")
        .is_some_and(|adapter| adapter.auth.is_some())
}

fn optional_trust_readiness(error: &KioError) -> bool {
    error.error_code() == "KIO-E-LOCAL-PEER-TRUST-BINDING-001"
        || error
            .context()
            .get("dependency")
            .and_then(Value::as_str)
            .is_some_and(|dependency| {
                matches!(dependency, "managed_https_trust" | "adapter_configuration")
            })
}

const LOCK: &[u8] = b"kio-external-send-v1\n";
const STATE: &str = "state";

fn read(directory: &StoreDirectory) -> Result<bool> {
    match kio_core::private_fs::read_private_file_at(directory, STATE, 16)?.as_slice() {
        b"on\n" => Ok(true),
        b"off\n" => Ok(false),
        _ => Err(KioError::schema("invalid external-send state")),
    }
}

pub(crate) fn enabled(control: &ControlHandle) -> Result<bool> {
    let base = crate::settings::data_home(control);
    let state =
        private_state::open_existing_shared(&base.join("kio/external-send"), &base, LOCK, control)?;
    state
        .as_ref()
        .map_or(Ok(false), |state| read(state.directory()))
}

pub(crate) fn set(control: &ControlHandle, on: bool) -> Result<CommandResponse> {
    let base = crate::settings::data_home(control);
    let path = base.join("kio/external-send");
    let bytes: &[u8] = if on { b"on\n" } else { b"off\n" };
    if let Some(state) = private_state::open_existing(&path, &base, LOCK, control)? {
        read(state.directory())?;
        state
            .directory()
            .write_atomic(Path::new(STATE), bytes, Publication::Replace)?;
    } else {
        private_state::create_initialized(
            &path,
            &base,
            LOCK,
            |directory| directory.write_atomic(Path::new(STATE), bytes, Publication::CreateOnly),
            control,
        )?;
    }
    Ok(response(AdapterResponse::ExternalSend(
        ExternalSendResponse {
            external_send: state_name(on),
        },
    )))
}

pub(crate) fn dispatch_lease(control: &ControlHandle) -> Result<PrivateState> {
    let base = crate::settings::data_home(control);
    let lease =
        private_state::open_existing_shared(&base.join("kio/external-send"), &base, LOCK, control)?
            .ok_or_else(|| denied("external_send_off"))?;
    if !read(lease.directory())? {
        return Err(denied("external_send_off"));
    }
    Ok(lease)
}

fn identity(
    settings: &Arc<AdapterRuntimeSettings>,
    repo: &Repository,
    role: AdapterRole,
    tool: &str,
    profile: &str,
) -> Result<Option<kio_adapter::authority::RuntimeExecutionIdentity>> {
    if configured_profile(settings, repo, role)?.as_ref()
        != Some(&(tool.to_owned(), profile.to_owned()))
    {
        return Ok(None);
    }
    runtime_execution_identity(
        settings,
        RuntimeExecutionIdentityRequest {
            role: role.as_str(),
            tool_id: tool,
        },
    )
    .map(Some)
    .map_err(crate::object_persistence::adapter_to_kio)
}

fn validate_scope(repo: &Repository) -> Result<()> {
    let retained = crate::management::binding_for_repo(repo)?;
    let chain = validate_live_chain(&retained)?;
    let policy = CurrentPolicyEvaluator::load(&retained, chain.scopes[0].record.case_insensitive)
        .map_err(crate::object_persistence::pipeline_to_kio)?;
    if !policy
        .allows_scope()
        .map_err(crate::object_persistence::pipeline_to_kio)?
    {
        return Err(denied("scope is excluded by its current management policy"));
    }
    policy
        .revalidate()
        .map_err(crate::object_persistence::pipeline_to_kio)
}

fn exempt(role: AdapterRole, destination: &str) -> bool {
    role == AdapterRole::Embedding && destination.starts_with("http://")
}

pub(crate) fn allowed(
    settings: &Arc<AdapterRuntimeSettings>,
    repo: &Repository,
    role: AdapterRole,
    tool: &str,
    profile: &str,
) -> Result<bool> {
    match identity(settings, repo, role, tool, profile) {
        Ok(Some(identity)) => {
            validate_scope(repo)?;
            Ok(exempt(role, &identity.canonical_destination) || enabled(repo.control())?)
        }
        Ok(None) => Ok(false),
        Err(error) if optional_trust_readiness(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

pub(crate) fn endpoint_dispatch_lease(
    settings: &Arc<AdapterRuntimeSettings>,
    repo: &Repository,
    role: AdapterRole,
    tool: &str,
    profile: &str,
    requires_secret: bool,
) -> Result<Option<PrivateState>> {
    let Some(identity) = identity(settings, repo, role, tool, profile)? else {
        return Err(denied("selected recipient changed"));
    };
    validate_scope(repo)?;
    if requires_secret && !secrets_allowed(settings, repo, role, tool, profile)? {
        return Err(denied(
            "secret-send confirmation required for this recipient",
        ));
    }
    if exempt(role, &identity.canonical_destination) {
        Ok(None)
    } else {
        dispatch_lease(repo.control()).map(Some)
    }
}

fn secret_key(
    repo: &Repository,
    identity: &kio_adapter::authority::RuntimeExecutionIdentity,
) -> Result<String> {
    let retained = crate::management::binding_for_repo(repo)?;
    let chain = validate_live_chain(&retained)?;
    let membership = chain
        .scopes
        .iter()
        .map(|scope| {
            let record = &scope.record;
            json!([
                record.scope_id,
                record.registration_generation,
                record.canonical_root,
                record.directory_identity,
                record.case_insensitive,
                record.authority
            ])
        })
        .collect::<Vec<_>>();
    let bytes = canonical_json_bytes(&json!([
        membership,
        identity.role,
        identity.tool_id,
        identity.execution_mode,
        identity.canonical_destination,
        identity.credential_binding,
        identity.trust_binding
    ]))?;
    Ok(hash_bytes(&bytes).replace(':', "-"))
}

pub(crate) fn secrets_allowed(
    settings: &Arc<AdapterRuntimeSettings>,
    repo: &Repository,
    role: AdapterRole,
    tool: &str,
    profile: &str,
) -> Result<bool> {
    let base = crate::settings::data_home(repo.control());
    let Some(directory) =
        private_state::open_readonly(&base.join("kio/secret-sends"), &base, repo.control())?
    else {
        return Ok(false);
    };
    let Some(identity) = identity(settings, repo, role, tool, profile)? else {
        return Ok(false);
    };
    let key = secret_key(repo, &identity)?;
    if !directory.contains_entry(Path::new(&key))? {
        return Ok(false);
    }
    Ok(kio_core::private_fs::read_private_file_at(&directory, &key, 16)? == b"confirmed\n")
}

pub(crate) fn confirm_secrets(
    ctx: &crate::invocation::Invocation<'_>,
    tool: &str,
) -> Result<CommandResponse> {
    let role = tool_role(tool)
        .ok_or_else(|| KioError::invalid_usage("select a configured recipient tool"))?;
    let repo = ctx.open_recovery_repository()?;
    let _lock = repo.lock_store_in_session(repo.lock_session())?;
    validate_scope(&repo)?;
    let Some((configured, profile)) = configured_profile(ctx.settings, &repo, role)? else {
        return Err(denied("recipient is not configured"));
    };
    if configured != tool
        || (tool == "mistral_ocr_markdownize"
            && !online_markdown_configured(ctx.settings, repo.control()))
    {
        return Err(denied("recipient is not configured"));
    }
    let Some(recipient) = identity(ctx.settings, &repo, role, tool, &profile)? else {
        return Err(denied("recipient changed"));
    };
    let key = secret_key(&repo, &recipient)?;
    if !ctx.interaction.confirm(&format!(
        "Allow candidate-secret files in {} to be sent to {} ({})? [y/N]",
        repo.canonical_root().display(),
        tool,
        recipient.canonical_destination
    ))? {
        return Err(denied("secret-send confirmation required"));
    }
    validate_scope(&repo)?;
    if identity(ctx.settings, &repo, role, tool, &profile)?.as_ref() != Some(&recipient)
        || secret_key(&repo, &recipient)? != key
    {
        return Err(denied("recipient changed"));
    }
    let base = crate::settings::data_home(ctx.control);
    let directory = private_state::ensure_private_directory(
        &base.join("kio/secret-sends"),
        &base,
        ctx.control,
    )?;
    if !directory.contains_entry(Path::new(&key))? {
        directory.write_atomic(Path::new(&key), b"confirmed\n", Publication::CreateOnly)?;
    }
    Ok(response(AdapterResponse::SecretsConfirmed(
        SecretsConfirmedResponse {
            scope_id: repo.scope_identity()?.scope_id,
            tool_id: tool.to_owned(),
        },
    )))
}

pub(crate) fn status(ctx: &crate::invocation::Invocation<'_>) -> Result<CommandResponse> {
    let on = enabled(ctx.control)?;
    let mut adapters = Vec::new();
    for role in [AdapterRole::Markdown, AdapterRole::Embedding] {
        let ready = ctx.settings.role_credentials_ready(role.as_str());
        let Some(declared) = ctx.settings.declared_adapter(role.as_str()) else {
            if let Err(error) = ready {
                adapters.push(ConfiguredAdapterStatus {
                    role: role.as_str(),
                    tool_id: None,
                    peer_authenticated: None,
                    hold_reason: Some(adapter_to_kio(error).error_code().to_owned()),
                });
            }
            continue;
        };
        let endpoint = declared
            .url
            .as_deref()
            .map(kio_adapter::local_peer::validate_local_url)
            .transpose();
        let peer_authenticated = endpoint
            .as_ref()
            .ok()
            .map(|url| url.as_deref().is_none_or(|url| url.starts_with("https://")));
        let tool_id = declared.tool_id.or_else(|| {
            Some(
                match (role, declared.url.is_some()) {
                    (AdapterRole::Markdown, true) => "paddleocr_vl_local",
                    (AdapterRole::Markdown, false) => "mistral_ocr_markdownize",
                    (AdapterRole::Embedding, true) => GENERIC_LOCAL_EMBEDDING_TOOL_ID,
                    (AdapterRole::Embedding, false) => "gemini_embedding_2",
                }
                .to_owned(),
            )
        });
        let reason = match (ready, endpoint) {
            (Err(error), _) | (_, Err(error)) => {
                Some(adapter_to_kio(error).error_code().to_owned())
            }
            (Ok(()), Ok(endpoint))
                if !on && !endpoint.as_deref().is_some_and(|url| exempt(role, url)) =>
            {
                Some("external_send_off".to_owned())
            }
            (Ok(()), Ok(Some(url))) => ctx
                .settings
                .local_peer_trust_binding_for_url(&url)
                .err()
                .map(|error| adapter_to_kio(error).error_code().to_owned()),
            (Ok(()), Ok(None)) => match ctx.settings.resolve_role_api_key(role.as_str()) {
                Ok(Some(key)) if !key.is_empty() => None,
                Ok(_) => Some("missing_credentials".to_owned()),
                Err(error) => Some(adapter_to_kio(error).error_code().to_owned()),
            },
        };
        adapters.push(ConfiguredAdapterStatus {
            role: role.as_str(),
            tool_id,
            peer_authenticated,
            hold_reason: reason,
        });
    }
    let hold_reason = adapters
        .is_empty()
        .then_some("no_external_adapter_configured");
    Ok(response(AdapterResponse::Status(AdapterStatusResponse {
        external_send: state_name(on),
        adapters,
        hold_reason,
    })))
}

fn state_name(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn response(body: AdapterResponse) -> CommandResponse {
    CommandResponse {
        body: ResponseBody::Adapter(body),
        completion: Completion::Complete,
    }
}

fn denied(reason: &str) -> KioError {
    KioError::new(
        "KIO-E-EXTERNAL-SEND-HELD-001",
        reason,
        json!({}),
        ExitCode::AuthError,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{AdapterArgs, AdapterCommand, CommandRequest, InitArgs};
    use crate::context::AppContext;
    use crate::test_support::{DiagnosticInteraction, PrivateTempDir};
    use kio_core::test_control::{TestEnvGuard, test_env_lock};

    #[test]
    fn off_cannot_publish_while_dispatch_is_leased() {
        let _env = test_env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let device = PrivateTempDir::new();
        let _data = TestEnvGuard::set("XDG_DATA_HOME", device.path());
        let control = ControlHandle::default();
        assert!(dispatch_lease(&control).is_err());
        set(&control, true).unwrap();
        let lease = dispatch_lease(&control).unwrap();
        assert_eq!(
            set(&control, false).unwrap_err().error_code(),
            "KIO-E-PRIVATE-STATE-LOCKED-001"
        );
        drop(lease);
        set(&control, false).unwrap();
        assert!(dispatch_lease(&control).is_err());
        assert!(!enabled(&control).unwrap());
    }

    #[test]
    fn device_permission_covers_later_scopes_but_secret_confirmation_is_scoped() {
        let _env = test_env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let device = PrivateTempDir::new();
        let _device = TestEnvGuard::isolated_home(device.path());
        let settings_root = crate::settings::user_config_toml_path(&ControlHandle::default());
        let parent = settings_root.parent().unwrap();
        if !parent.exists() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(
            parent.join("tools.toml"),
            "[markdown.mistral_ocr_markdownize]\nkind = 'online_api'\nauth = 'env:KIO_POST_EXTSEND_TEST_CREDENTIAL'\n",
        )
        .unwrap();
        let scope_a = PrivateTempDir::new();
        let scope_b = PrivateTempDir::new();
        let interaction = Arc::new(DiagnosticInteraction::new(None, false));
        let context = |scope: &PrivateTempDir| AppContext {
            working_directory: scope.path().to_path_buf(),
            interaction: Arc::clone(&interaction) as _,
        };
        let control = ControlHandle::default();
        let init = |scope| {
            crate::execute(
                &context(scope),
                CommandRequest::Init(InitArgs {
                    path: None,
                    independent: true,
                    yes: true,
                }),
            )
            .unwrap();
            Repository::open_with_control(scope.path(), control.clone()).unwrap()
        };
        let a = init(&scope_a);
        let settings = Arc::new(
            crate::settings::adapter_runtime_settings_for_roles(&control, &["markdown"]).unwrap(),
        );
        let (tool, profile) = configured_profile(&settings, &a, AdapterRole::Markdown)
            .unwrap()
            .unwrap();
        let can_send =
            |repo| allowed(&settings, repo, AdapterRole::Markdown, &tool, &profile).unwrap();
        let can_send_secrets = |repo| {
            secrets_allowed(&settings, repo, AdapterRole::Markdown, &tool, &profile).unwrap()
        };
        assert!(!can_send(&a));
        set(&control, true).unwrap();
        let b = init(&scope_b);
        assert!(can_send(&a));
        assert!(can_send(&b));
        // Queued built-in OCR must reach credential admission even when its
        // device credential declaration has disappeared.
        let without_declaration = Arc::new(AdapterRuntimeSettings::with_control(control.clone()));
        assert!(
            allowed(
                &without_declaration,
                &a,
                AdapterRole::Markdown,
                &tool,
                &profile
            )
            .unwrap()
        );
        assert!(!can_send_secrets(&a));
        assert!(!can_send_secrets(&b));
        crate::execute(
            &context(&scope_a),
            CommandRequest::Adapter(AdapterArgs {
                command: Some(AdapterCommand::Secrets(tool.clone())),
            }),
        )
        .unwrap();
        assert!(can_send_secrets(&a));
        assert!(!can_send_secrets(&b));
        assert!(interaction.calls().iter().any(|call| {
            matches!(call, crate::test_support::DiagnosticCall::Confirm(summary)
                if summary.contains(&tool) && summary.contains(&a.canonical_root().display().to_string()))
        }));
    }
}
