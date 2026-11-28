use crate::batch_recovery_key;
use crate::cursor_key;
use crate::object_persistence::adapter_to_kio;
use kio_adapter::catalog::declared_deterministic_embedding_profile;
use kio_adapter::tool_lock::load_tool_lock;
use kio_adapter::tool_lock::parse_tools_toml_for_roles;
use kio_adapter::tool_lock::{MAX_TOOLS_TOML_BYTES, ToolLock};
use kio_adapter::types::ExecutionMode;
use kio_core::KioError;
use kio_core::Result;
use kio_core::cas::read_bounded_regular_file;
use kio_core::control::ControlHandle;
use kio_core::schema::SchemaKind;
use kio_core::schema::validate_json_schema;
use kio_core::scope::Repository;
use kio_index::embedding_store;
use kio_pipeline::ledger::LedgerDb;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

/// Documented default for `adapter.policy.max_input_bytes` (07 §7): 100 MB.
const DEFAULT_MAX_INPUT_BYTES: u64 = 104_857_600;

/// R12-2: effective `adapter.policy.max_input_bytes` — scope config wins over user
/// config, default 100 MiB (07 §7). Applied to prepared input before an adapter send.
pub(crate) fn effective_max_input_bytes(repo: &Repository) -> Result<u64> {
    if let Some(limit) = read_max_input_bytes_config(&repo.kio_dir().join("config.toml")) {
        return Ok(limit);
    }
    let user = user_config_toml_path(repo.control());
    validate_device_config_path(&user, DeviceConfigUse::Input)?;
    Ok(read_max_input_bytes_config(&user).unwrap_or(DEFAULT_MAX_INPUT_BYTES))
}

fn read_max_input_bytes_config(path: &Path) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    let value: toml::Value = toml::from_str(&text).ok()?;
    value
        .get("adapter")
        .and_then(|adapter| adapter.get("policy"))
        .and_then(|policy| policy.get("max_input_bytes"))
        .and_then(toml::Value::as_integer)
        .and_then(|bytes| u64::try_from(bytes).ok())
}

/// R13-3: the observability logs (metrics device-global, access scope-local) go
/// through the shared rotating writer so they get the documented daily rotation +
/// retention prune (docs/06 §12 / docs/10 §11.6), same as events/errors. Rotation
/// is best-effort; only the final append can fail (R12-5).
pub(crate) fn append_jsonl_cli(
    session: &kio_core::scope::LockSession,
    path: &Path,
    value: &Value,
    retention_days: u32,
    control: &ControlHandle,
) -> Result<()> {
    control.append_jsonl_rotating_in_session(session, path, value, retention_days)
}

/// `[observability] retention_days` for the device-global logs (metrics), read from
/// the user config, default 30.
pub(crate) fn device_logs_retention_days(control: &ControlHandle) -> u32 {
    kio_core::scope::read_logs_retention_days(&user_config_toml_path(control))
        .unwrap_or(kio_core::scope::DEFAULT_LOG_RETENTION_DAYS)
}

/// `[observability] retention_days` for the scope-local `access.jsonl` — the scope
/// config wins over the user config (the log lives in `.kio/`), then the 30-day
/// default.
pub(crate) fn scope_logs_retention_days(repo: &Repository) -> u32 {
    kio_core::scope::read_logs_retention_days(&repo.kio_dir().join("config.toml"))
        .or_else(|| {
            kio_core::scope::read_logs_retention_days(&user_config_toml_path(repo.control()))
        })
        .unwrap_or(kio_core::scope::DEFAULT_LOG_RETENTION_DAYS)
}

/// Test convenience for inspecting all current device declaration metadata.
#[cfg(test)]
pub(crate) fn adapter_runtime_settings_from_user_config(
    control: &ControlHandle,
) -> Result<kio_adapter::tool_lock::AdapterRuntimeSettings> {
    adapter_runtime_settings_for_roles(control, &["prepare", "markdown", "embedding"])
}

/// Load metadata without consuming credentials or acquiring CA authority.
/// Unavailable roles retain their original errors for work-specific checks.
pub(crate) fn adapter_runtime_settings_for_roles(
    control: &ControlHandle,
    roles: &[&str],
) -> Result<kio_adapter::tool_lock::AdapterRuntimeSettings> {
    use kio_adapter::tool_lock::{
        AdapterRuntimeSettings, declared_adapter_for_role, declared_pricing_for_role,
    };
    let mut settings = AdapterRuntimeSettings::with_control(control.clone());
    if roles.is_empty() {
        return Ok(settings);
    }
    let source = if let Some(path) = user_tools_toml_path(control) {
        settings.tools_toml_path = Some(path.clone());
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            _ => Some(read_bounded_regular_file(&path, MAX_TOOLS_TOML_BYTES).map_err(Arc::new)),
        }
    } else {
        None
    };
    for &role in roles {
        let result = (|| {
            if let Some(source) = &source {
                let bytes = match source {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        settings
                            .unavailable_roles
                            .insert(role.to_owned(), error.clone());
                        return Ok(());
                    }
                };
                let value = parse_tools_toml_for_roles(bytes, &[role]).map_err(adapter_to_kio)?;
                // Auth is an unconsumed declaration here. Any credential-derived
                // binding or key must re-read the exact role privately at use.
                if let Some(declared) = declared_adapter_for_role(&value, role) {
                    settings.declarations.insert(role.to_owned(), declared);
                }
                let pricing = declared_pricing_for_role(&value, role);
                if !pricing.is_empty() {
                    settings.pricing.insert(role.to_owned(), pricing);
                }
            }
            let mode = settings
                .declarations
                .get(role)
                .and_then(|declared| declared.kind.as_deref())
                .unwrap_or("online_api");
            validate_device_config_path(
                &user_config_toml_path(control),
                DeviceConfigUse::Transport(mode),
            )?;
            if mode == "offline_api" {
                let path = user_config_toml_path(control);
                if path
                    .try_exists()
                    .map_err(|error| KioError::io(error.to_string(), path.display().to_string()))?
                {
                    let bytes = read_bounded_regular_file(&path, 1024 * 1024)?;
                    let value: toml::Value = toml::from_str(
                        std::str::from_utf8(&bytes)
                            .map_err(|error| KioError::schema(error.to_string()))?,
                    )
                    .map_err(|error| KioError::schema(error.to_string()))?;
                    let policy = value
                        .get("adapter")
                        .and_then(|adapter| adapter.get("policy"))
                        .and_then(|policy| policy.get("offline_api"));
                    if let Some(seconds) = policy
                        .and_then(|policy| policy.get("timeout_seconds"))
                        .and_then(toml::Value::as_integer)
                        .and_then(|seconds| u64::try_from(seconds).ok())
                    {
                        settings
                            .execution_timeouts
                            .insert("offline_api".to_owned(), seconds);
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            settings
                .unavailable_roles
                .insert(role.to_owned(), Arc::new(error));
        }
    }
    Ok(settings)
}

/// Device policy is a prerequisite only where this invocation consumes it.
/// Repository validation continues to enforce the complete scope policy.
pub(crate) fn validate_user_config_for_command(
    control: &ControlHandle,
    command: &crate::commands::CommandRequest,
) -> Result<()> {
    use crate::commands::CommandRequest as Command;
    let usage = match command {
        Command::Search(_) => DeviceConfigUse::Search,
        Command::Status => DeviceConfigUse::Budget,
        _ => return Ok(()),
    };
    validate_device_config_path(&user_config_toml_path(control), usage)
}

#[derive(Clone, Copy)]
enum DeviceConfigUse<'a> {
    Search,
    Budget,
    Input,
    Transport(&'a str),
}

fn validate_device_config_path(path: &Path, usage: DeviceConfigUse<'_>) -> Result<()> {
    let text = if matches!(usage, DeviceConfigUse::Search) {
        match fs::symlink_metadata(path) {
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(KioError::io(err.to_string(), path.display().to_string())),
        }
        const MAX_SEARCH_CONFIG_BYTES: u64 = 1024 * 1024;
        String::from_utf8(read_bounded_regular_file(path, MAX_SEARCH_CONFIG_BYTES)?)
            .map_err(|err| KioError::schema(err.to_string()))?
    } else {
        if !path.is_file() {
            return Ok(());
        }
        fs::read_to_string(path)
            .map_err(|err| KioError::io(err.to_string(), path.display().to_string()))?
    };
    let toml_value: toml::Value =
        toml::from_str(&text).map_err(|err| KioError::schema(err.to_string()))?;
    let value =
        serde_json::to_value(&toml_value).map_err(|err| KioError::schema(err.to_string()))?;
    let selected: &[&str] = match usage {
        DeviceConfigUse::Search => &["observability"],
        DeviceConfigUse::Budget => &["budget"],
        _ => &["adapter"],
    };
    let mut value = kio_core::schema::project_config_sections(&value, selected)?;
    if let Some(policy) = value
        .pointer_mut("/adapter/policy")
        .and_then(Value::as_object_mut)
    {
        // Keep unknown keys visible to the closed schema.
        match usage {
            DeviceConfigUse::Input => policy.remove("offline_api"),
            DeviceConfigUse::Transport("offline_api") => policy.remove("max_input_bytes"),
            DeviceConfigUse::Transport(_) => {
                policy.remove("offline_api");
                policy.remove("max_input_bytes")
            }
            _ => None,
        };
    }
    validate_json_schema(SchemaKind::Config, &value)?;
    kio_core::scope::enforce_config_semantics(&value)
}

pub(crate) fn validate_repo_tool_lock(repo: &Repository) -> Result<()> {
    load_working_tool_lock(repo.kio_dir()).map(|_| ())
}

fn load_working_tool_lock(kio_dir: &Path) -> Result<Option<ToolLock>> {
    const MAX_TOOL_LOCK_BYTES: u64 = 1024 * 1024;
    let path = kio_dir.join("tool-lock.json");
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return Err(KioError::schema("tool-lock must be a regular file")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(KioError::io(error.to_string(), path.display().to_string())),
    }
    let bytes = read_bounded_regular_file(&path, MAX_TOOL_LOCK_BYTES)?;
    load_tool_lock(&bytes).map(Some).map_err(adapter_to_kio)
}

/// The persisted current embedding profile that selects the one vector space a
/// `repair rebuild-db` may replay. This intentionally does not consult the
/// active adapter. A missing lock or a lock without embedding means text-only replay.
pub(crate) fn rebuild_embedding_entry_from_tool_lock(
    kio_dir: &Path,
) -> Result<Option<kio_adapter::tool_lock::EmbeddingToolLockEntry>> {
    Ok(load_working_tool_lock(kio_dir)?.and_then(|lock| lock.embedding))
}

pub(crate) fn embedding_profile_summary(
    entry: &kio_adapter::tool_lock::EmbeddingToolLockEntry,
) -> embedding_store::EmbeddingProfileSummary {
    embedding_store::EmbeddingProfileSummary {
        dimensions: u64::from(entry.dimensions),
        distance: entry.distance.clone(),
        modality: entry.modality.clone(),
        profile_hash: entry.profile_hash.clone(),
    }
}

/// Both the execution mode and exact built-in profile must match before
/// reprojection can proceed without a secret-send grant.
pub(crate) fn persisted_embedding_is_local_library(
    entry: &kio_adapter::tool_lock::EmbeddingToolLockEntry,
) -> bool {
    let builtin = match entry.kind {
        Some(ExecutionMode::DeterministicLibrary) => declared_deterministic_embedding_profile(),
        Some(ExecutionMode::NativeLibrary) => {
            kio_adapter::catalog::declared_native_embedding_profile()
        }
        _ => return false,
    };
    entry.tool_id == builtin.tool_id
        && entry.profile_hash == builtin.profile_hash
        && u64::from(entry.dimensions) == builtin.dimensions
        && entry.distance == builtin.distance
        && entry.modality == builtin.modality
}

pub(crate) fn rebuild_embedding_profile_from_tool_lock(
    kio_dir: &Path,
) -> Result<Option<embedding_store::EmbeddingProfileSummary>> {
    Ok(rebuild_embedding_entry_from_tool_lock(kio_dir)?
        .as_ref()
        .map(embedding_profile_summary))
}

pub(crate) fn require_repo_tool_lock(repo: &Repository) -> Result<()> {
    load_working_tool_lock(repo.kio_dir())?
        .map(|_| ())
        .ok_or_else(|| {
            KioError::schema(
                "tool-lock is required for the selected batch work; run `kio index` in this scope to regenerate .kio/tool-lock.json",
            )
        })
}

fn user_tools_toml_path(control: &ControlHandle) -> Option<PathBuf> {
    // R12-6 / R13-6: empty/relative `XDG_CONFIG_HOME` or `HOME` are invalid.
    if let Some(path) = kio_core::xdg::xdg_dir("XDG_CONFIG_HOME") {
        return Some(path.join("kio/tools.toml"));
    }
    kio_core::xdg::home_dir_with_control(control).map(|home| home.join(".config/kio/tools.toml"))
}

pub(crate) fn user_config_toml_path(control: &ControlHandle) -> PathBuf {
    // R12-6 / R13-6: empty/relative `XDG_CONFIG_HOME` or `HOME` are invalid. The
    // `ensure_device_dirs_resolvable` startup guard rejects the no-absolute-base
    // case loudly, so the relative last resort is never reached in practice.
    if let Some(path) = kio_core::xdg::xdg_dir("XDG_CONFIG_HOME") {
        return path.join("kio/config.toml");
    }
    kio_core::xdg::home_dir_with_control(control)
        .map(|home| home.join(".config/kio/config.toml"))
        .unwrap_or_else(|| PathBuf::from(".config/kio/config.toml"))
}

pub(crate) fn data_home(control: &ControlHandle) -> PathBuf {
    // R12-6 / R13-6: empty/relative `XDG_DATA_HOME` or `HOME` are invalid — the
    // device data dir (registry, cost ledger, logs, 0600 cursor-key) must never
    // resolve to a CWD-relative `kio/` that the next index could archive. The
    // startup guard rejects the no-absolute-base case before the `"."` last resort.
    if let Some(path) = kio_core::xdg::xdg_dir("XDG_DATA_HOME") {
        return path;
    }
    if let Some(home) = kio_core::xdg::home_dir_with_control(control) {
        return home.join(".local/share");
    }
    PathBuf::from(".")
}

/// `$XDG_CACHE_HOME`, else `$HOME/.cache` (06 §1.1). The device cache root for
/// disposable, regenerable data such as the open/view read-only expansion of CAS
/// objects — deliberately separate from the durable `$XDG_DATA_HOME` (P9).
pub(crate) fn cache_home(control: &ControlHandle) -> PathBuf {
    // R12-6 / R13-6: empty/relative `XDG_CACHE_HOME` or `HOME` are invalid.
    if let Some(path) = kio_core::xdg::xdg_dir("XDG_CACHE_HOME") {
        return path;
    }
    if let Some(home) = kio_core::xdg::home_dir_with_control(control) {
        return home.join(".cache");
    }
    PathBuf::from(".")
}

/// R13-6: fail loudly at startup when neither `XDG_*` nor an absolute `HOME` can
/// anchor the device-global directories, instead of silently scattering
/// device-global state (registry, cost ledger, logs, the 0600 cursor-key) and the
/// device budget cap into a CWD-relative `kio/`. R12-6 fixed the `XDG_*` side; the
/// `HOME` fallback still degraded to `PathBuf::from(".")`. Checked once per command
/// (every command touches at least logs/registry), so `env -u HOME` with no XDG
/// override errors rather than writing under the working directory.
pub(crate) fn ensure_device_dirs_resolvable(control: &ControlHandle) -> Result<()> {
    if kio_core::xdg::home_dir_with_control(control).is_some() {
        return Ok(());
    }
    for var in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"] {
        if kio_core::xdg::xdg_dir(var).is_none() {
            return Err(KioError::invalid_usage(format!(
                "cannot resolve an absolute base directory for device-global state: \
                 set $HOME to an absolute path or export an absolute ${var} \
                 (Kio refuses to write device-global state under the working directory)"
            )));
        }
    }
    Ok(())
}

/// Device-local HMAC key that signs search cursors (O1(b)). Stored at
/// `$XDG_DATA_HOME/kio/cursor-key` (0600), generated from the operating system's
/// cryptographically secure random source on first use. Signing binds a cursor
/// to this device so a caller cannot forge or tamper a token to jump scope or
/// page — `query_hash` alone covers only public inputs.
pub(crate) fn cursor_signing_key(control: &ControlHandle) -> Result<Vec<u8>> {
    let external_base = data_home(control);
    cursor_key::load_or_create(&external_base.join("kio"), &external_base, control)
}

/// Invoked lazily only after a real batch credential is resolved. An absent
/// key cannot be replaced while any bound in-flight or residual-cleanup row
/// still relies on it. Legacy constant scopes never match the new clients.
pub(crate) fn batch_recovery_context(
    ledger: &LedgerDb,
) -> kio_adapter::Result<kio_adapter::batch_recovery::BatchRecoveryContext> {
    let rows = kio_pipeline::ledger::ops::recovery_candidates(ledger).map_err(|_| {
        kio_adapter::AdapterError::ConfigSchema(
            "cannot inspect pending batch recovery authority".into(),
        )
    })?;
    let pending = rows.iter().any(|row| {
        row.provider_scope_id
            .as_deref()
            .is_some_and(kio_adapter::batch_recovery::is_bound_recovery_scope)
    });
    let external_base = data_home(ledger.control());
    batch_recovery_key::load_or_create(
        &external_base.join("kio"),
        &external_base,
        pending,
        ledger.control(),
    )
    .map_err(|error| kio_adapter::AdapterError::ConfigSchema(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_device_config_rejects_oversized_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::File::create(&path)
            .unwrap()
            .set_len(1024 * 1024 + 1)
            .unwrap();
        let error = validate_device_config_path(&path, DeviceConfigUse::Search).unwrap_err();
        assert_eq!(error.error_code(), "KIO-E-STORE-OBJECT-OVERSIZED-001");
    }

    #[cfg(unix)]
    #[test]
    fn search_device_config_rejects_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.toml");
        let path = dir.path().join("config.toml");
        fs::write(&target, "[observability]\nretention_days = 7\n").unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        let error = validate_device_config_path(&path, DeviceConfigUse::Search).unwrap_err();
        assert_eq!(error.error_code(), "KIO-E-STORE-CORRUPT-001");
    }
}
