use crate::trust::TrustRecord;
use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum AdapterResponse {
    ExternalSend(ExternalSendResponse),
    SecretsConfirmed(SecretsConfirmedResponse),
    Status(AdapterStatusResponse),
    Trust(TrustResponse),
}
#[derive(Debug, Serialize)]
pub struct ExternalSendResponse {
    pub external_send: &'static str,
}
#[derive(Debug, Serialize)]
pub struct SecretsConfirmedResponse {
    pub scope_id: String,
    pub tool_id: String,
}
#[derive(Debug, Serialize)]
pub struct AdapterStatusResponse {
    pub external_send: &'static str,
    pub adapters: Vec<ConfiguredAdapterStatus>,
    pub hold_reason: Option<&'static str>,
}
#[derive(Debug, Serialize)]
pub struct ConfiguredAdapterStatus {
    pub role: &'static str,
    pub tool_id: Option<String>,
    pub peer_authenticated: Option<bool>,
    pub hold_reason: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum TrustResponse {
    Record(TrustRecordResponse),
    Unregistered(TrustUnregisteredResponse),
    Pending(TrustPendingResponse),
}
#[derive(Debug, Serialize)]
pub struct TrustRecordResponse {
    pub operation: String,
    pub trust: TrustRecord,
}
#[derive(Debug, Serialize)]
pub struct TrustUnregisteredResponse {
    pub operation: String,
    pub trust: String,
}
#[derive(Debug, Serialize)]
pub struct TrustPendingResponse {
    pub operation: String,
    pub trust: String,
    pub registration_id: String,
}
