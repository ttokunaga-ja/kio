use super::*;

pub(super) fn validate_scope_json_value(value: &Value) -> Result<()> {
    let version = match value.get("kio_format_version") {
        Some(Value::String(version)) => version.as_str(),
        Some(_) => return Err(KioError::incompatible_format("<non-string>")),
        None => return Err(KioError::incompatible_format("<missing>")),
    };
    validate_format_version(version)?;
    validate_json_schema(SchemaKind::Scope, value)
}

pub(super) fn validate_stable_store_gate(directory: &StoreDirectory) -> Result<()> {
    crate::platform::validate_store_gate(directory)
}

pub(super) fn validate_store_lock_authority(directory: &StoreDirectory) -> Result<()> {
    // Format must reject old binaries/stores before checking a new required
    // leaf, and before creating or reclaiming any transient lock.
    read_bound_scope_json_value(directory)?;
    validate_stable_store_gate(directory)
}

pub(crate) fn validate_bound_store_lock_authority(
    kio: &File,
    control: &crate::control::ControlHandle,
) -> Result<()> {
    let directory = StoreDirectory::from_retained_with_control(
        kio.try_clone()
            .map_err(|e| KioError::io(e.to_string(), ".kio"))?,
        PathBuf::from(".kio"),
        control.clone(),
    )?;
    validate_store_lock_authority(&directory)
}

pub(super) fn read_private_metadata(
    directory: &StoreDirectory,
    leaf: &str,
    max: u64,
) -> Result<Vec<u8>> {
    let unsafe_store = |error: KioError| {
        crate::management::controlled_root_err(directory.path(), error.to_string())
    };
    crate::private_fs::verify_private_directory_handle(directory).map_err(unsafe_store)?;
    if !directory.contains_entry(Path::new(leaf))? {
        return Err(KioError::schema(format!("{leaf} is missing")));
    }
    crate::private_fs::read_private_file_at(directory, leaf, max).map_err(unsafe_store)
}

pub(super) fn read_bound_config_document(directory: &StoreDirectory) -> Result<String> {
    let bytes = read_private_metadata(directory, "config.toml", MAX_BOUND_CONFIG_BYTES)?;
    let text =
        String::from_utf8(bytes).map_err(|_| KioError::schema("config.toml must be UTF-8"))?;
    validate_scope_config_document(&text)?;
    Ok(text)
}

pub(super) fn validate_scope_config_document(text: &str) -> Result<()> {
    if text.len() as u64 > MAX_BOUND_CONFIG_BYTES {
        return Err(KioError::schema("config.toml exceeds the byte limit"));
    }
    let toml: toml::Value =
        toml::from_str(text).map_err(|error| KioError::schema(error.to_string()))?;
    let value = serde_json::to_value(&toml).map_err(|error| KioError::schema(error.to_string()))?;
    validate_json_schema(SchemaKind::Config, &value)?;
    enforce_scope_config_semantics(&value)
}

pub(super) fn read_bound_scope_json_value(directory: &StoreDirectory) -> Result<Value> {
    let bytes = read_private_metadata(directory, "scope.json", MAX_BOUND_CONFIG_BYTES)?;
    let value = serde_json::from_slice(&bytes).map_err(|err| KioError::schema(err.to_string()))?;
    validate_scope_json_value(&value)?;
    Ok(value)
}
