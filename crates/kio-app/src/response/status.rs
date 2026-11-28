use super::batch::StalledBatchStatus;
use kio_core::gc::GcInProgressMarker;
use kio_core::purge::PurgeJournal;
use kio_core::scope::FileStatus;
use kio_pipeline::budget::BudgetCapKind;
use kio_pipeline::task::TaskDescriptor;
use kio_pipeline::unsupported::UnsupportedInputDisposition;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
pub struct StatusResponse {
    #[serde(skip_serializing_if = "kio_core::disk_records::DiskRecords::is_empty")]
    pub deferred_inputs: kio_core::disk_records::DiskRecords<kio_core::scope::DeferredInput>,
    #[serde(skip_serializing_if = "kio_core::disk_records::DiskRecords::is_empty")]
    pub stage_residues: kio_core::disk_records::DiskRecords<kio_core::cas::RawStageResidue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub office_readiness: Option<OfficeReadiness>,
    pub scope_path: PathBuf,
    pub files: kio_core::disk_records::DiskRecords<FileStatus>,
    pub head_shallow: bool,
    pub paused_by_hold_reason: PausedTasksByHoldReason,
    pub tasks: Vec<TaskDescriptor>,
    // The status reader returns every valid JSON row verbatim.
    pub quarantine: Vec<Value>,
    pub unsupported_inputs: kio_core::disk_records::DiskRecords<UnsupportedInputDisposition>,
    pub unsupported_inputs_complete: bool,
    pub budget: BudgetStatusResponse,
    pub stalled_batch: Vec<StalledBatchStatus>,
    pub active_purge_journal: Option<PurgeJournal>,
    pub active_gc_sweep: Option<GcInProgressMarker>,
}

#[derive(Debug, Serialize)]
pub struct PausedTasksByHoldReason {
    pub resource_limit: u64,
    pub resource_busy: u64,
    pub model_not_ready: u64,
    pub budget: u64,
    pub auth: u64,
    pub tier_b_approval: u64,
    pub ledger_initialization_required: u64,
}

#[derive(Debug, Serialize)]
pub struct BudgetStatusResponse {
    pub budget_status: String,
    pub budget_reason: Option<String>,
    pub month: String,
    pub device_monthly_usd_cap: f64,
    pub folder_monthly_usd_cap: Option<f64>,
    pub device_spent_usd: Option<f64>,
    pub folder_spent_usd: Option<f64>,
    pub device_remaining_usd: Option<f64>,
    pub folder_remaining_usd: Option<f64>,
    pub cap_kind: Option<BudgetCapKind>,
    pub device_per_adapter: BTreeMap<String, f64>,
    pub hard_stop: bool,
    pub warn_at_percent: u8,
    pub warned: bool,
    pub warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ledger_status: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct OfficeReadiness {
    pub state: &'static str,
    pub reason: String,
    pub alternatives: &'static str,
}

pub(crate) fn office_readiness(
    control: &kio_core::control::ControlHandle,
) -> Option<OfficeReadiness> {
    use kio_adapter::office_convert::{
        DOCX_MEDIA_TYPE, OfficeUnavailable, PPTX_MEDIA_TYPE, resolve_office_converter_with_control,
    };

    let unavailable = match resolve_office_converter_with_control(control) {
        Err(error) => error,
        Ok(converter) => {
            let reasons = [("DOCX", DOCX_MEDIA_TYPE), ("PPTX", PPTX_MEDIA_TYPE)]
                .into_iter()
                .filter_map(|(format, media_type)| {
                    converter
                        .probe(media_type)
                        .err()
                        .map(|error| format!("{format}: {}", error.reason))
                })
                .collect::<Vec<_>>();
            let warning = converter.isolation_warning();
            if reasons.is_empty() {
                return warning.map(|warning| OfficeReadiness {
                    state: "warning",
                    reason: warning.to_owned(),
                    alternatives: "",
                });
            }
            OfficeUnavailable {
                state: "unusable",
                reason: warning
                    .into_iter()
                    .chain(reasons.iter().map(String::as_str))
                    .collect::<Vec<_>>()
                    .join(" | "),
            }
        }
    };
    Some(OfficeReadiness {
        state: unavailable.state,
        reason: unavailable.reason,
        alternatives: "Text and Markdown, PDF text layer and direct XLSX extraction remain available; existing content remains searchable.",
    })
}
