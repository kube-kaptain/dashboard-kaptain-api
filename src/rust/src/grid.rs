//! What the api answers a UI with: the types, as spec-dashboard-kaptain-api's
//! overview and grid schemas lay them out.

use crate::report;
use serde::Serialize;
use std::collections::BTreeMap;

pub const GRID_API_VERSION: &str = "kaptain.org/dashboard-grid/1.5";
pub const OVERVIEW_API_VERSION: &str = "kaptain.org/dashboard-overview/1.5";
pub const HISTORY_API_VERSION: &str = "kaptain.org/dashboard-history/1.5";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Grid {
    pub api_version: &'static str,
    pub at: String,
    pub scope: Scope,
    pub strategy: Strategy,
    pub columns: Vec<Column>,
    pub units: Vec<Unit>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    /// pipeline or environment
    pub kind: &'static str,
    pub id: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub ordered: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Strategy {
    pub id: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub band_factor: f64,
    pub bands: Vec<Band>,
}

#[derive(Serialize)]
pub struct Band {
    pub id: String,
    pub weight: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub environment: String,
    pub display_name: String,
    pub cluster: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cluster_parent: Option<String>,
    /// reporting, out-of-date or no-data
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_report_at: Option<String>,
    /// When the use given for its pods was read. With `use_is_current`, or
    /// neither: both are left out where no use is given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_read_at: Option<String>,
    /// Whether that reading is the one that held at the moment shown
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_is_current: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deploy: Option<Deploy>,
    pub position_weight: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deploy {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unit {
    pub id: String,
    /// product, app, bundle, set, standalone or orphan-set
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,
    pub priority: f64,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub priority_parts: BTreeMap<String, f64>,
    pub cells: BTreeMap<String, UnitCell>,
    pub workloads: Vec<Workload>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnitCell {
    pub status: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relation: Option<Relation>,
    pub workloads: Counts,
}

#[derive(Serialize)]
pub struct Counts {
    pub total: usize,
    pub healthy: usize,
}

#[derive(Clone, Serialize)]
pub struct Relation {
    /// environment-skipped or upgrade-available
    pub status: &'static str,
    pub environment: String,
    pub version: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Workload {
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub priority: f64,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub priority_parts: BTreeMap<String, f64>,
    pub cells: BTreeMap<String, WorkloadCell>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkloadCell {
    pub status: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relation: Option<Relation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replicas: Option<Replicas>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rolling: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restarts: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs: Option<Runs>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<report::Service>,
    pub pods: Vec<Pod>,
}

#[derive(Serialize)]
pub struct Replicas {
    pub desired: i64,
    pub ready: i64,
}

#[derive(Serialize)]
pub struct Runs {
    pub completed: usize,
    pub failed: usize,
    pub running: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retrying: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pod {
    pub name: String,
    /// orphan, down, unsettled, healthy or stopping
    pub status: &'static str,
    pub phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminating: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<bool>,
    pub restarts: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_restart_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_restart: Option<report::LastRestart>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resources: Option<report::Resources>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub api_version: &'static str,
    pub at: String,
    /// Only in an overview of now. It is not of the moment the rest is of,
    /// so one of a moment the caller named leaves it out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<History>,
    pub strategy: String,
    pub strategies: Vec<OverviewStrategy>,
    pub statuses: Vec<StatusBand>,
    pub environments: Vec<OverviewEnvironment>,
    pub pipelines: Vec<OverviewPipeline>,
}

#[derive(Serialize)]
pub struct History {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub earliest: Option<String>,
    pub latest: String,
}

/// History asked for by itself: the history document.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryAnswer {
    pub api_version: &'static str,
    #[serde(flatten)]
    pub history: History,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewStrategy {
    pub id: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<bool>,
}

#[derive(Serialize)]
pub struct StatusBand {
    pub id: &'static str,
    pub band: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewEnvironment {
    pub name: String,
    pub display_name: String,
    pub cluster: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cluster_parent: Option<String>,
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deploying: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_report_at: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewPipeline {
    pub id: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub ordered: bool,
    pub environments: Vec<String>,
    pub worst_status: &'static str,
    pub workloads: usize,
}
