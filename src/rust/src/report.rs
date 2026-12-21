//! A report as an agent pushes it: the types, as spec-dashboard-kaptain-api's
//! report schema lays them out.
//!
//! Reading is forgiving of what it does not know. A field a newer agent adds
//! is passed over, not refused, so an agent a minor version ahead of the api
//! can still report.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub api_version: String,
    pub environment: Environment,
    pub agent: Agent,
    pub observed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy: Option<Deploy>,
    pub units: Vec<Unit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orphans: Vec<Workload>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    pub kind: String,
    pub version: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub version: String,
    pub sample_period_seconds: u64,
    pub retention_days: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deploy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unit {
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    /// Empty for a unit nothing gives a version to.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    pub workloads: Vec<Workload>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Workload {
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub found: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replicas: Option<Replicas>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<Job>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron_job: Option<CronJob>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<Service>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pods: Vec<Pod>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Replicas {
    pub desired: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<i64>,
    pub ready: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub name: String,
    /// running, completed or failed
    pub state: String,
    #[serde(default)]
    pub active: i64,
    #[serde(default)]
    pub succeeded: i64,
    #[serde(default)]
    pub failed: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CronJob {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspended: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_scheduled_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_successful_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub name: String,
    pub ports: Vec<ServicePort>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServicePort {
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// connected, refused, timed-out, not-tested or excluded
    pub result: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pod {
    pub name: String,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminating: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<bool>,
    pub restarts: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_restart_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_restart: Option<LastRestart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<Resources>,
}

/// How the run before a pod's most recent restart ended. It is kept and
/// served as the agent reported it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRestart {
    pub container: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub exit_code: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resources {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<Resource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<Resource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<Disk>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(default, rename = "use", skip_serializing_if = "Option::is_none")]
    pub in_use: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<u64>,
}

impl Report {
    /// The report with everything that changes from moment to moment taken
    /// out: when it was made, and current use. Two reports that are the same
    /// after this say the same state.
    pub fn state_only(&self) -> Report {
        let mut state = self.clone();
        state.observed_at = String::new();
        let strip = |workload: &mut Workload| {
            for pod in &mut workload.pods {
                if let Some(resources) = pod.resources.as_mut() {
                    if let Some(cpu) = resources.cpu.as_mut() {
                        cpu.in_use = None;
                    }
                    if let Some(memory) = resources.memory.as_mut() {
                        memory.in_use = None;
                    }
                }
            }
        };
        for unit in &mut state.units {
            unit.workloads.iter_mut().for_each(strip);
        }
        state.orphans.iter_mut().for_each(strip);
        state
    }

    /// Give each pod that says no version the one the same pod had in the
    /// report before this one.
    ///
    /// An agent can tell a pod's version only from the pod's own labels or,
    /// while the pod is of its workload's current revision, from the
    /// workload. Once the workload moves on, a pod left from before has
    /// neither. But a pod never changes what it runs, so what was said of it
    /// then still holds. The same pod is one of the same name made at the
    /// same moment: a name alone can be used again, as a StatefulSet's are.
    pub fn carry_versions_forward(&mut self, previous: &Report) {
        let mut known: BTreeMap<(&str, &str), &str> = BTreeMap::new();
        let before = previous
            .units
            .iter()
            .flat_map(|unit| unit.workloads.iter())
            .chain(previous.orphans.iter())
            .flat_map(|workload| workload.pods.iter());
        for pod in before {
            if let (Some(created_at), Some(version)) = (pod.created_at.as_deref(), pod.version.as_deref()) {
                known.insert((pod.name.as_str(), created_at), version);
            }
        }

        let now = self
            .units
            .iter_mut()
            .flat_map(|unit| unit.workloads.iter_mut())
            .chain(self.orphans.iter_mut())
            .flat_map(|workload| workload.pods.iter_mut());
        for pod in now {
            if pod.version.is_some() {
                continue;
            }
            let Some(created_at) = pod.created_at.as_deref() else {
                continue;
            };
            if let Some(version) = known.get(&(pod.name.as_str(), created_at)) {
                pod.version = Some((*version).to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pod(name: &str, created_at: Option<&str>, version: Option<&str>) -> Pod {
        Pod {
            name: name.to_string(),
            phase: "Running".to_string(),
            ready: true,
            created_at: created_at.map(str::to_string),
            version: version.map(str::to_string),
            ..Default::default()
        }
    }

    fn report(declared: Vec<Pod>, orphaned: Vec<Pod>) -> Report {
        let workload = |name: &str, pods: Vec<Pod>| Workload {
            kind: "Deployment".to_string(),
            name: name.to_string(),
            found: true,
            pods,
            ..Default::default()
        };
        Report {
            api_version: "kaptain.org/dashboard-report/1.3".to_string(),
            environment: Environment {
                name: "run-shop-test".to_string(),
                short_name: None,
                kind: "environment".to_string(),
                version: "1.8.0".to_string(),
            },
            agent: Agent {
                version: "1.2".to_string(),
                sample_period_seconds: 60,
                retention_days: 21,
            },
            observed_at: "2026-12-10T09:30:00Z".to_string(),
            deploy: None,
            units: vec![Unit {
                kind: "app".to_string(),
                name: "shop-web".to_string(),
                short_name: None,
                version: "2.3.1".to_string(),
                workloads: vec![workload("shop-web", declared)],
            }],
            orphans: vec![workload("stray", orphaned)],
        }
    }

    #[test]
    fn a_pod_keeps_the_version_it_was_last_said_to_have() {
        let made = Some("2026-12-09T14:05:02Z");
        let previous = report(
            vec![
                pod("web-old", made, Some("2.3.0")),
                pod("web-0", made, Some("2.3.0")),
                pod("web-quiet", made, None),
                pod("web-undated", None, Some("2.3.0")),
            ],
            vec![pod("stray-1", made, Some("0.9.2"))],
        );
        let mut now = report(
            vec![
                // The workload has moved on, and this one says nothing itself.
                pod("web-old", made, None),
                // The same name, made again since: a different pod.
                pod("web-0", Some("2026-12-10T09:00:00Z"), None),
                // Nothing was known of it before either.
                pod("web-quiet", made, None),
                // With no moment of making it cannot be told to be the same.
                pod("web-undated", None, None),
                // What it says itself stands.
                pod("web-new", made, Some("2.3.1")),
            ],
            vec![pod("stray-1", made, None)],
        );
        now.carry_versions_forward(&previous);

        let version_of = |name: &str| {
            now.units[0].workloads[0]
                .pods
                .iter()
                .find(|pod| pod.name == name)
                .unwrap()
                .version
                .clone()
        };
        assert_eq!(version_of("web-old").as_deref(), Some("2.3.0"));
        assert_eq!(version_of("web-0"), None);
        assert_eq!(version_of("web-quiet"), None);
        assert_eq!(version_of("web-undated"), None);
        assert_eq!(version_of("web-new").as_deref(), Some("2.3.1"));
        assert_eq!(now.orphans[0].pods[0].version.as_deref(), Some("0.9.2"));
    }

    #[test]
    fn how_a_pod_last_restarted_is_read_kept_and_part_of_the_state() {
        let pushed = r#"{
            "name": "web-0", "phase": "Running", "ready": true, "restarts": 1,
            "lastRestart": {
                "container": "web", "reason": "Error", "exitCode": 1, "signal": 9,
                "startedAt": "2026-12-10T04:39:02Z", "finishedAt": "2026-12-10T08:51:17Z",
                "message": "could not reach the database"
            }
        }"#;
        let read: Pod = serde_json::from_str(pushed).unwrap();
        let last = read.last_restart.clone().unwrap();
        assert_eq!(last.container, "web");
        assert_eq!(last.exit_code, 1);
        assert_eq!(last.signal, Some(9));
        assert_eq!(last.message.as_deref(), Some("could not reach the database"));
        // What is kept says the same as what was pushed.
        let kept = serde_json::to_value(&read).unwrap();
        assert_eq!(kept["lastRestart"], serde_json::from_str::<serde_json::Value>(pushed).unwrap()["lastRestart"]);

        // One the cluster lost track of gives only its container and exit code.
        let bare: Pod = serde_json::from_str(
            r#"{ "name": "web-1", "phase": "Running", "ready": true, "restarts": 1,
                 "lastRestart": { "container": "web", "exitCode": 137 } }"#,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&bare).unwrap()["lastRestart"],
            serde_json::json!({ "container": "web", "exitCode": 137 })
        );

        // A restart that ended another way is a change of state.
        let mut other = read.clone();
        other.last_restart.as_mut().unwrap().reason = Some("OOMKilled".to_string());
        let state = |pod: Pod| serde_json::to_string(&report(vec![pod], vec![]).state_only()).unwrap();
        assert_ne!(state(read), state(other));
    }
}
