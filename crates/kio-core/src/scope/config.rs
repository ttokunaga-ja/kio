use super::*;

impl Repository {
    /// Current scope policy for images sent outside this process. Local image
    /// computation remains eligible under either policy (03 §11).
    pub fn image_external_send_allowed(&self) -> Result<bool> {
        let value = self.validated_config_value()?;
        Ok(value
            .get("embedding")
            .and_then(|embedding| embedding.get("external_send"))
            .and_then(Value::as_str)
            .unwrap_or("text_and_images")
            == "text_and_images")
    }

    /// `kio_format_version` is a `.kio/scope.json`-only concept. A config file
    /// carrying that retired key is rejected by the strict config schema.
    pub(super) fn validate_config(&self) -> Result<()> {
        self.validated_config_value()?;
        Ok(())
    }

    fn validated_config_value(&self) -> Result<Value> {
        let text = self.metadata_text("config.toml", MAX_BOUND_CONFIG_BYTES)?;
        let toml: toml::Value =
            toml::from_str(&text).map_err(|error| KioError::schema(error.to_string()))?;
        let value =
            serde_json::to_value(&toml).map_err(|error| KioError::schema(error.to_string()))?;
        validate_json_schema(SchemaKind::Config, &value)?;
        enforce_scope_config_semantics(&value)?;
        Ok(value)
    }

    pub(super) fn effective_chunking_config_hash(&self) -> Result<String> {
        self.validate_config()?;
        crate::dag::default_chunking_config_hash()
    }

    pub(super) fn validate_scope(&self) -> Result<()> {
        self.validated_scope_id().map(|_| ())
    }

    /// The exact `kio_format_version` judgment runs before current JSON Schema
    /// validation. Missing, malformed, older, and newer versions all fail with
    /// `KIO-E-STORE-VERSION-001` / exit 8; this ordering supplies a stable
    /// rejection code and does not permit read-only degradation.
    pub(super) fn validated_scope_id(&self) -> Result<String> {
        let text = self.metadata_text("scope.json", MAX_BOUND_CONFIG_BYTES)?;
        let value: Value =
            serde_json::from_str(&text).map_err(|err| KioError::schema(err.to_string()))?;
        validate_scope_json_value(&value)?;
        validate_stable_store_gate(&self.store_directory()?)?;
        let Some(scope_id) = value.get("scope_id").and_then(Value::as_str) else {
            return Err(KioError::schema("scope.json missing scope_id"));
        };
        if scope_id.is_empty() {
            return Err(KioError::schema("scope_id is empty"));
        }
        if !is_ulid(scope_id) {
            return Err(KioError::schema("scope_id must be a ULID"));
        }
        Ok(scope_id.to_owned())
    }

    pub(super) fn validate_manifest(&self) -> Result<()> {
        let root = crate::disk_records::RecordStageRoot::temporary()?;
        let file = self
            .store_directory()?
            .open_regular_read(Path::new("manifest.json"), u64::MAX)?;
        super::manifest::Manifest::read(&root, file).map(|_| ())
    }

    /// Merge the current working tree into `manifest.json`, preserving rows for
    /// paths that vanished (`03 §8`: never DELETE a files row; set
    /// `status="deleted"` and keep the last observed `raw_hash`). A path that
    /// reappears recovers from `deleted` to `modified`/`unchanged`; this is
    /// exercised by `s2_manifest_retains_deleted_rows_and_recovers`.
    ///
    /// The previous state is sourced from the prior HEAD tree (the durable
    /// truth, `03 §2`) merged with the prior manifest's `deleted` rows (older
    /// deletions that no tree carries). The manifest's live rows are never
    /// trusted: a stale or hand-edited manifest cannot lose a deletion this way.
    pub(super) fn manifest_value(
        &self,
        tree: &TreeObject,
        prior_tree: Option<&TreeObject>,
    ) -> Result<super::manifest::Manifest> {
        super::manifest::build_manifest(
            &self.store.record_stages()?,
            tree,
            prior_tree,
            self.read_manifest_deleted_hashes()?,
            self.now_utc_seconds(),
        )
    }

    pub(super) fn write_manifest_value(&self, value: &super::manifest::Manifest) -> Result<()> {
        self.write_streamed_metadata(
            "manifest.json",
            &mut super::manifest::ManifestJsonReader::new(value)?,
            crate::store_dir::Publication::Replace,
        )
    }

    /// Only deleted rows are retained from mutable metadata; prior HEAD supplies live rows.
    fn read_manifest_deleted_hashes(
        &self,
    ) -> Result<crate::disk_records::DiskRecords<super::manifest::ManifestRow>> {
        let directory = self.store_directory()?;
        let root = self.store.record_stages()?;
        let mut rows = crate::disk_records::RecordWriter::new(&root)?;
        if directory.contains_entry(Path::new("manifest.json"))? {
            let file = directory.open_regular_read(Path::new("manifest.json"), u64::MAX)?;
            let manifest = super::manifest::Manifest::read(&root, file)?;
            for row in &manifest.files {
                let row = row?;
                if row.status == "deleted" {
                    rows.push(&row)?;
                }
            }
        }
        rows.finish()
    }

    pub(super) fn publish_tool_lock(&self) -> Result<String> {
        let (expected_hash, bytes) = self.tool_lock_identity()?;
        let published_hash = self
            .store
            .write_content_object(ContentObjectKind::Toollock, &bytes)?;
        if published_hash != expected_hash {
            return Err(KioError::schema(
                "published immutable tool-lock hash differs from mutable authority",
            ));
        }
        Ok(published_hash)
    }

    pub(super) fn tool_lock_identity(&self) -> Result<(String, Vec<u8>)> {
        let text = self.metadata_text("tool-lock.json", MAX_BOUND_CONFIG_BYTES)?;
        let value: Value =
            serde_json::from_str(&text).map_err(|err| KioError::schema(err.to_string()))?;
        let canonical = canonical_tool_lock_value(&value)?;
        let bytes = canonical_json_bytes(&canonical)?;
        Ok((crate::cas::hash_bytes(&bytes), bytes))
    }
}
