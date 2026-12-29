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
    /// Current use of ephemeral storage
    #[serde(default, rename = "use", skip_serializing_if = "Option::is_none")]
    pub in_use: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<u64>,
    /// Current use of the volumes of the pod's volume claims
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_use: Option<u64>,
}

/// What one pod was using when a report was made: CPU in millicores, the
/// rest in bytes. Disk is ephemeral storage, volume the pod's volume claims.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Use {
    pub cpu: Option<u64>,
    pub memory: Option<u64>,
    pub disk: Option<u64>,
    pub volume: Option<u64>,
}

impl Report {
    fn pods(&self) -> impl Iterator<Item = &Pod> {
        self.units
            .iter()
            .flat_map(|unit| unit.workloads.iter())
            .chain(self.orphans.iter())
            .flat_map(|workload| workload.pods.iter())
    }

    fn pods_mut(&mut self) -> impl Iterator<Item = &mut Pod> {
        self.units
            .iter_mut()
            .flat_map(|unit| unit.workloads.iter_mut())
            .chain(self.orphans.iter_mut())
            .flat_map(|workload| workload.pods.iter_mut())
    }

    /// The report as it is kept: with no pod's current use in it. Use is
    /// kept apart, one reading for each pod for each report, since a kept
    /// report stands for every moment of its stretch and use is true of one.
    pub fn without_use(&self) -> Report {
        let mut kept = self.clone();
        for pod in kept.pods_mut() {
            if let Some(resources) = pod.resources.as_mut() {
                if let Some(cpu) = resources.cpu.as_mut() {
                    cpu.in_use = None;
                }
                if let Some(memory) = resources.memory.as_mut() {
                    memory.in_use = None;
                }
                if let Some(disk) = resources.disk.as_mut() {
                    disk.in_use = None;
                    disk.volume_use = None;
                }
            }
        }
        kept
    }

    /// The report with everything that changes from moment to moment taken
    /// out: when it was made, and current use. Two reports that are the same
    /// after this say the same state.
    pub fn state_only(&self) -> Report {
        let mut state = self.without_use();
        state.observed_at = String::new();
        state
    }

    /// What each pod was using, by the pod's name. A pod no use could be
    /// read for is left out.
    pub fn readings(&self) -> BTreeMap<String, Use> {
        let mut readings = BTreeMap::new();
        for pod in self.pods() {
            let Some(resources) = pod.resources.as_ref() else {
                continue;
            };
            let reading = Use {
                cpu: resources.cpu.as_ref().and_then(|cpu| cpu.in_use),
                memory: resources.memory.as_ref().and_then(|memory| memory.in_use),
                disk: resources.disk.as_ref().and_then(|disk| disk.in_use),
                volume: resources.disk.as_ref().and_then(|disk| disk.volume_use),
            };
            if reading != Use::default() {
                readings.insert(pod.name.clone(), reading);
            }
        }
        readings
    }

    /// Give each pod the use read for it. The other half of `without_use`:
    /// a kept report and the readings of one moment make the report as it
    /// was at that moment.
    pub fn put_use_back(&mut self, readings: &BTreeMap<String, Use>) {
        for pod in self.pods_mut() {
            let Some(reading) = readings.get(&pod.name) else {
                continue;
            };
            let resources = pod.resources.get_or_insert_with(Resources::default);
            if reading.cpu.is_some() {
                resources.cpu.get_or_insert_with(Resource::default).in_use = reading.cpu;
            }
            if reading.memory.is_some() {
                resources.memory.get_or_insert_with(Resource::default).in_use = reading.memory;
            }
            if reading.disk.is_some() {
                resources.disk.get_or_insert_with(Disk::default).in_use = reading.disk;
            }
            if reading.volume.is_some() {
                resources.disk.get_or_insert_with(Disk::default).volume_use = reading.volume;
            }
        }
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
            api_version: "kaptain.org/dashboard-report/1.4".to_string(),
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
    fn use_is_taken_out_of_what_is_kept_and_put_back_from_its_readings() {
        let using = |name: &str, cpu: Option<u64>, memory: Option<u64>| Pod {
            resources: Some(Resources {
                cpu: Some(Resource {
                    request: Some(250),
                    limit: None,
                    in_use: cpu,
                }),
                memory: memory.map(|bytes| Resource {
                    request: None,
                    limit: None,
                    in_use: Some(bytes),
                }),
                disk: Some(Disk {
                    request: Some(1 << 30),
                    ..Default::default()
                }),
            }),
            ..pod(name, None, None)
        };
        // Disk use alone, and a pod with a volume claim and nothing else said.
        let mut on_disk = using("web-disk-only", None, None);
        on_disk.resources.as_mut().unwrap().disk.as_mut().unwrap().in_use = Some(31_457_280);
        let with_volume = Pod {
            resources: Some(Resources {
                disk: Some(Disk {
                    in_use: Some(2_097_152),
                    volume: Some(10 << 30),
                    volume_use: Some(4 << 30),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..pod("search-0", None, None)
        };
        let pushed = report(
            vec![
                using("web-a", Some(180), Some(301_989_888)),
                using("web-cpu-only", Some(7), None),
                on_disk,
                with_volume,
                // Nothing could be read for these two.
                using("web-unread", None, None),
                pod("web-bare", None, None),
            ],
            vec![using("stray-1", None, Some(1_048_576))],
        );

        let readings = pushed.readings();
        let read: Vec<(&str, Option<u64>, Option<u64>, Option<u64>, Option<u64>)> = readings
            .iter()
            .map(|(pod, reading)| (pod.as_str(), reading.cpu, reading.memory, reading.disk, reading.volume))
            .collect();
        assert_eq!(
            read,
            vec![
                ("search-0", None, None, Some(2_097_152), Some(4 << 30)),
                ("stray-1", None, Some(1_048_576), None, None),
                ("web-a", Some(180), Some(301_989_888), None, None),
                ("web-cpu-only", Some(7), None, None, None),
                ("web-disk-only", None, None, Some(31_457_280), None),
            ]
        );

        // What is kept holds no use anywhere, and everything else.
        let kept = pushed.without_use();
        let kept_text = serde_json::to_string(&kept).unwrap();
        assert!(!kept_text.contains("\"use\"") && !kept_text.contains("\"volumeUse\""));
        assert!(kept_text.contains("\"volume\""));
        assert!(kept.readings().is_empty());
        assert_eq!(kept.observed_at, pushed.observed_at);
        let first = kept.units[0].workloads[0].pods[0].resources.as_ref().unwrap();
        assert_eq!(first.cpu.as_ref().unwrap().request, Some(250));
        assert_eq!(first.disk.as_ref().unwrap().request, Some(1 << 30));

        // Kept and readings together are what was pushed.
        let mut served = kept.clone();
        served.put_use_back(&readings);
        assert_eq!(serde_json::to_value(&served).unwrap(), serde_json::to_value(&pushed).unwrap());

        // Taking use out changes nothing about what counts as the state.
        assert_eq!(
            serde_json::to_string(&kept.state_only()).unwrap(),
            serde_json::to_string(&pushed.state_only()).unwrap()
        );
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
