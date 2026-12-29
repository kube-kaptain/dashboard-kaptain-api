//! What one pod or one workload used over a window: the answer
//! spec-dashboard-kaptain-api's use schema lays out, and how it is worked
//! out from what the store keeps.
//!
//! Use is what was read, so it is samples. A request or a limit holds until
//! it changes, so those are steps. A workload's figures are its pods'
//! summed, and which pods are a workload's is taken from each stretch of
//! state: a reading counts only if its pod was one of them at the time.

use crate::report::{Disk, Pod, Resource, Use};
use crate::store::format_time;
use jiff::Timestamp;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const USE_API_VERSION: &str = "kaptain.org/dashboard-use/1.4";

/// The kinds a workload can be, as a grid names them.
pub const WORKLOAD_KINDS: [&str; 7] = [
    "Deployment",
    "StatefulSet",
    "DaemonSet",
    "ReplicaSet",
    "Job",
    "CronJob",
    "Pod",
];

/// The most samples an answer holds. A window that would take more is
/// given in longer spans.
const MOST_SAMPLES: i64 = 480;

/// What use was asked about.
pub enum Asked {
    Pod { name: String },
    Workload { kind: String, name: String },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UseOver {
    pub api_version: &'static str,
    pub from: String,
    pub to: String,
    pub environment: String,
    pub subject: Subject,
    pub period_seconds: i64,
    pub samples: Vec<Sample>,
    pub bounds: Vec<Bound>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subject {
    /// pod or workload
    pub kind: &'static str,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workload_kind: Option<String>,
}

#[derive(Serialize)]
pub struct Sample {
    pub at: String,
    /// For a workload: the most pods read at once in the span.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pods: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<Used>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<Used>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk: Option<Used>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<Used>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Used {
    pub average: u64,
    pub highest: u64,
}

#[derive(Serialize)]
pub struct Bound {
    pub at: String,
    pub pods: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<RequestAndLimit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<RequestAndLimit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk: Option<RequestAndLimit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<VolumeSize>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct RequestAndLimit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct VolumeSize {
    pub size: u64,
}

/// The subject's pods through one stretch of unchanged state.
pub struct StretchPods {
    pub first_seen: Timestamp,
    pub last_seen: Timestamp,
    pub pods: Vec<Pod>,
}

/// One reading of one pod.
pub struct ReadingAt {
    pub at: Timestamp,
    pub pod: String,
    pub reading: Use,
}

/// What the store keeps that an answer is worked out from.
pub struct Kept {
    /// The environment's own sample period.
    pub period_seconds: i64,
    /// Every stretch that touches the window, oldest first.
    pub stretches: Vec<StretchPods>,
    /// Every reading in the window of any pod those stretches name, oldest
    /// first.
    pub readings: Vec<ReadingAt>,
}

/// A sum over the pods that set a figure. None where none does.
fn sum_of(pods: &[Pod], pick: impl Fn(&Pod) -> Option<u64>) -> Option<u64> {
    pods.iter().filter_map(pick).reduce(|sum, figure| sum + figure)
}

fn request_and_limit(request: Option<u64>, limit: Option<u64>) -> Option<RequestAndLimit> {
    (request.is_some() || limit.is_some()).then_some(RequestAndLimit { request, limit })
}

/// What a set of pods asks for and may use at most, summed.
fn bound_of(pods: &[Pod], at: Timestamp) -> Bound {
    fn cpu(pod: &Pod) -> Option<&Resource> {
        pod.resources.as_ref()?.cpu.as_ref()
    }
    fn memory(pod: &Pod) -> Option<&Resource> {
        pod.resources.as_ref()?.memory.as_ref()
    }
    fn disk(pod: &Pod) -> Option<&Disk> {
        pod.resources.as_ref()?.disk.as_ref()
    }
    Bound {
        at: format_time(at),
        pods: pods.len() as u64,
        cpu: request_and_limit(sum_of(pods, |pod| cpu(pod)?.request), sum_of(pods, |pod| cpu(pod)?.limit)),
        memory: request_and_limit(
            sum_of(pods, |pod| memory(pod)?.request),
            sum_of(pods, |pod| memory(pod)?.limit),
        ),
        disk: request_and_limit(sum_of(pods, |pod| disk(pod)?.request), sum_of(pods, |pod| disk(pod)?.limit)),
        volume: sum_of(pods, |pod| disk(pod)?.volume).map(|size| VolumeSize { size }),
    }
}

fn nothing_from(at: Timestamp) -> Bound {
    bound_of(&[], at)
}

/// Whether two bounds say the same thing, whenever they say it from.
fn same_bound(a: &Bound, b: &Bound) -> bool {
    a.pods == b.pods && a.cpu == b.cpu && a.memory == b.memory && a.disk == b.disk && a.volume == b.volume
}

/// One figure over the pods read at one moment, and then over the moments
/// of one span.
#[derive(Default)]
struct Gathered {
    values: Vec<u64>,
}

impl Gathered {
    fn used(&self) -> Option<Used> {
        let highest = *self.values.iter().max()?;
        let sum: u128 = self.values.iter().map(|value| *value as u128).sum();
        let count = self.values.len() as u128;
        Some(Used {
            average: ((sum + count / 2) / count) as u64,
            highest,
        })
    }
}

/// What the subject's pods were using at one moment, summed.
#[derive(Default)]
struct Moment {
    pods: u64,
    cpu: Option<u64>,
    memory: Option<u64>,
    disk: Option<u64>,
    volume: Option<u64>,
}

fn add(sum: &mut Option<u64>, figure: Option<u64>) {
    if let Some(figure) = figure {
        *sum = Some(sum.unwrap_or(0) + figure);
    }
}

/// Work the answer out. `quiet_after` is how many seconds may pass without
/// a report before an environment counts as silent.
pub fn over(environment: &str, asked: &Asked, from: Timestamp, to: Timestamp, quiet_after: i64, kept: Kept) -> UseOver {
    let period = kept.period_seconds.max(1);
    let of_workload = matches!(asked, Asked::Workload { .. });

    // The requests and limits: a step where a stretch begins, if anything
    // in it differs, and a step down to nothing where the environment fell
    // silent, since nothing is known of it from then.
    let mut bounds: Vec<Bound> = Vec::new();
    let mut step = |bound: Bound| {
        if !bounds.last().is_some_and(|last| same_bound(last, &bound)) {
            bounds.push(bound);
        }
    };
    if !kept.stretches.first().is_some_and(|first| first.first_seen <= from) {
        step(nothing_from(from));
    }
    for (place, stretch) in kept.stretches.iter().enumerate() {
        step(bound_of(&stretch.pods, stretch.first_seen.max(from)));
        let heard_again = kept.stretches.get(place + 1).map_or(to, |next| next.first_seen);
        if heard_again.as_second() - stretch.last_seen.as_second() > quiet_after {
            let silent_from = Timestamp::from_second(stretch.last_seen.as_second() + period).unwrap_or(stretch.last_seen);
            if silent_from <= to {
                step(nothing_from(silent_from));
            }
        }
    }

    // What was read, moment by moment. A reading counts only where its pod
    // was one of the subject's in the stretch the reading falls in.
    let members: Vec<BTreeSet<&str>> = kept
        .stretches
        .iter()
        .map(|stretch| stretch.pods.iter().map(|pod| pod.name.as_str()).collect())
        .collect();
    let mut moments: BTreeMap<i64, Moment> = BTreeMap::new();
    let mut place = 0;
    for read in &kept.readings {
        while place + 1 < kept.stretches.len() && kept.stretches[place + 1].first_seen <= read.at {
            place += 1;
        }
        let Some(stretch) = kept.stretches.get(place) else {
            break;
        };
        if read.at < stretch.first_seen || read.at > stretch.last_seen || !members[place].contains(read.pod.as_str()) {
            continue;
        }
        let moment = moments.entry(read.at.as_second()).or_default();
        moment.pods += 1;
        add(&mut moment.cpu, read.reading.cpu);
        add(&mut moment.memory, read.reading.memory);
        add(&mut moment.disk, read.reading.disk);
        add(&mut moment.volume, read.reading.volume);
    }

    // Spans: the sample period itself where the window is narrow enough,
    // and the fewest whole periods that fit the window otherwise.
    let window = (to.as_second() - from.as_second()).max(1);
    let periods_each = ((window + MOST_SAMPLES * period - 1) / (MOST_SAMPLES * period)).max(1);
    let span = period * periods_each;

    #[derive(Default)]
    struct Span {
        pods: u64,
        cpu: Gathered,
        memory: Gathered,
        disk: Gathered,
        volume: Gathered,
    }
    let mut spans: BTreeMap<i64, Span> = BTreeMap::new();
    for (at, moment) in moments {
        let gathered = spans.entry(at.div_euclid(span) * span).or_default();
        gathered.pods = gathered.pods.max(moment.pods);
        gathered.cpu.values.extend(moment.cpu);
        gathered.memory.values.extend(moment.memory);
        gathered.disk.values.extend(moment.disk);
        gathered.volume.values.extend(moment.volume);
    }
    let samples = spans
        .into_iter()
        .map(|(began, gathered)| Sample {
            at: format_time(Timestamp::from_second(began).unwrap_or(from)),
            pods: of_workload.then_some(gathered.pods),
            cpu: gathered.cpu.used(),
            memory: gathered.memory.used(),
            disk: gathered.disk.used(),
            volume: gathered.volume.used(),
        })
        .collect();

    UseOver {
        api_version: USE_API_VERSION,
        from: format_time(from),
        to: format_time(to),
        environment: environment.to_string(),
        subject: match asked {
            Asked::Pod { name } => Subject {
                kind: "pod",
                name: name.clone(),
                workload_kind: None,
            },
            Asked::Workload { kind, name } => Subject {
                kind: "workload",
                name: name.clone(),
                workload_kind: Some(kind.clone()),
            },
        },
        period_seconds: span,
        samples,
        bounds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::Resources;

    fn time(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    /// A pod asking for 250 millicores with no limit, 256Mi limited to
    /// 512Mi, and, if asked, claiming a volume of 10Gi.
    fn pod(name: &str, claims: bool) -> Pod {
        Pod {
            name: name.to_string(),
            phase: "Running".to_string(),
            ready: true,
            resources: Some(Resources {
                cpu: Some(Resource {
                    request: Some(250),
                    ..Default::default()
                }),
                memory: Some(Resource {
                    request: Some(256 << 20),
                    limit: Some(512 << 20),
                    ..Default::default()
                }),
                disk: claims.then(|| Disk {
                    volume: Some(10 << 30),
                    ..Default::default()
                }),
            }),
            ..Default::default()
        }
    }

    fn read(at: &str, pod: &str, cpu: u64, memory: u64) -> ReadingAt {
        ReadingAt {
            at: time(at),
            pod: pod.to_string(),
            reading: Use {
                cpu: Some(cpu),
                memory: Some(memory),
                ..Default::default()
            },
        }
    }

    fn web() -> Asked {
        Asked::Workload {
            kind: "Deployment".to_string(),
            name: "shop-web".to_string(),
        }
    }

    #[test]
    fn a_workloads_use_is_its_pods_summed_and_its_bounds_step_with_them() {
        // Three pods until 09:32, then two: web-c is gone.
        let kept = Kept {
            period_seconds: 60,
            stretches: vec![
                StretchPods {
                    first_seen: time("2026-12-10T09:00:00Z"),
                    last_seen: time("2026-12-10T09:31:00Z"),
                    pods: vec![pod("web-a", true), pod("web-b", false), pod("web-c", false)],
                },
                StretchPods {
                    first_seen: time("2026-12-10T09:32:00Z"),
                    last_seen: time("2026-12-10T09:33:00Z"),
                    pods: vec![pod("web-a", true), pod("web-b", false)],
                },
            ],
            readings: vec![
                read("2026-12-10T09:30:00Z", "web-a", 100, 1000),
                read("2026-12-10T09:30:00Z", "web-b", 50, 500),
                read("2026-12-10T09:30:00Z", "web-c", 10, 100),
                // Nothing could be read for web-b this minute.
                read("2026-12-10T09:31:00Z", "web-a", 120, 1100),
                read("2026-12-10T09:31:00Z", "web-c", 10, 100),
                read("2026-12-10T09:32:00Z", "web-a", 130, 1200),
                read("2026-12-10T09:32:00Z", "web-b", 60, 600),
                // A reading of a pod that is no longer the workload's then.
                read("2026-12-10T09:32:00Z", "web-c", 999, 9999),
                read("2026-12-10T09:33:00Z", "web-a", 140, 1300),
                read("2026-12-10T09:33:00Z", "web-b", 70, 700),
            ],
        };
        let made = over(
            "run-shop-test",
            &web(),
            time("2026-12-10T09:29:30Z"),
            time("2026-12-10T09:33:30Z"),
            120,
            kept,
        );

        assert_eq!(made.period_seconds, 60);
        let samples: Vec<(&str, Option<u64>, u64, u64)> = made
            .samples
            .iter()
            .map(|sample| {
                (
                    sample.at.as_str(),
                    sample.pods,
                    sample.cpu.as_ref().unwrap().average,
                    sample.memory.as_ref().unwrap().highest,
                )
            })
            .collect();
        assert_eq!(
            samples,
            vec![
                ("2026-12-10T09:30:00Z", Some(3), 160, 1600),
                ("2026-12-10T09:31:00Z", Some(2), 130, 1200),
                ("2026-12-10T09:32:00Z", Some(2), 190, 1800),
                ("2026-12-10T09:33:00Z", Some(2), 210, 2000),
            ]
        );
        assert!(made.samples[0].disk.is_none() && made.samples[0].volume.is_none());

        // How it stood when the window opened, and the step when a pod went.
        let bounds: Vec<(&str, u64, Option<u64>, Option<u64>, Option<u64>)> = made
            .bounds
            .iter()
            .map(|bound| {
                (
                    bound.at.as_str(),
                    bound.pods,
                    bound.cpu.as_ref().and_then(|cpu| cpu.request),
                    bound.memory.as_ref().and_then(|memory| memory.limit),
                    bound.volume.as_ref().map(|volume| volume.size),
                )
            })
            .collect();
        assert_eq!(
            bounds,
            vec![
                ("2026-12-10T09:29:30Z", 3, Some(750), Some(1536 << 20), Some(10 << 30)),
                ("2026-12-10T09:32:00Z", 2, Some(500), Some(1024 << 20), Some(10 << 30)),
            ]
        );
        // No pod sets a CPU limit or anything for ephemeral storage.
        assert_eq!(made.bounds[0].cpu.as_ref().unwrap().limit, None);
        assert!(made.bounds[0].disk.is_none());

        let said = serde_json::to_value(&made).unwrap();
        assert_eq!(said["subject"], serde_json::json!({ "kind": "workload", "name": "shop-web", "workloadKind": "Deployment" }));
        assert_eq!(said["apiVersion"], "kaptain.org/dashboard-use/1.4");
        crate::schema::released::check_against("use", &said).unwrap();
    }

    #[test]
    fn a_pods_use_says_nothing_of_how_many_pods() {
        let kept = Kept {
            period_seconds: 60,
            stretches: vec![StretchPods {
                first_seen: time("2026-12-10T09:00:00Z"),
                last_seen: time("2026-12-10T09:31:00Z"),
                pods: vec![pod("web-a", true)],
            }],
            readings: vec![ReadingAt {
                at: time("2026-12-10T09:30:00Z"),
                pod: "web-a".to_string(),
                reading: Use {
                    cpu: Some(100),
                    memory: None,
                    disk: Some(31_457_280),
                    volume: Some(4 << 30),
                },
            }],
        };
        let asked = Asked::Pod {
            name: "web-a".to_string(),
        };
        let made = over(
            "run-shop-test",
            &asked,
            time("2026-12-10T09:29:00Z"),
            time("2026-12-10T09:31:00Z"),
            120,
            kept,
        );
        let said = serde_json::to_value(&made).unwrap();
        assert_eq!(said["subject"], serde_json::json!({ "kind": "pod", "name": "web-a" }));
        assert_eq!(
            said["samples"],
            serde_json::json!([{
                "at": "2026-12-10T09:30:00Z",
                "cpu": { "average": 100, "highest": 100 },
                "disk": { "average": 31_457_280, "highest": 31_457_280 },
                "volume": { "average": 4294967296u64, "highest": 4294967296u64 }
            }])
        );
        assert_eq!(said["bounds"][0]["pods"], 1);
        crate::schema::released::check_against("use", &said).unwrap();
    }

    #[test]
    fn a_wide_window_is_given_in_longer_spans() {
        // A day of readings a minute apart, rising by one each minute.
        let first = time("2026-12-10T00:00:00Z");
        let readings = (0..1440)
            .map(|minute| ReadingAt {
                at: Timestamp::from_second(first.as_second() + minute * 60).unwrap(),
                pod: "web-a".to_string(),
                reading: Use {
                    cpu: Some(minute as u64),
                    ..Default::default()
                },
            })
            .collect();
        let kept = Kept {
            period_seconds: 60,
            stretches: vec![StretchPods {
                first_seen: first,
                last_seen: time("2026-12-10T23:59:00Z"),
                pods: vec![pod("web-a", false)],
            }],
            readings,
        };
        let made = over("run-shop-test", &web(), first, time("2026-12-11T00:00:00Z"), 120, kept);
        // 1440 minutes into at most 480 samples: spans of three minutes.
        assert_eq!(made.period_seconds, 180);
        assert_eq!(made.samples.len(), 480);
        assert_eq!(made.samples[0].at, "2026-12-10T00:00:00Z");
        assert_eq!(made.samples[0].cpu, Some(Used { average: 1, highest: 2 }));
        assert_eq!(made.samples[479].cpu, Some(Used { average: 1438, highest: 1439 }));
        crate::schema::released::check_against("use", &serde_json::to_value(&made).unwrap()).unwrap();
    }

    #[test]
    fn silence_and_absence_step_the_bounds_down_to_nothing() {
        let kept = Kept {
            period_seconds: 60,
            stretches: vec![
                // The workload is there, then the environment falls silent
                // for half an hour.
                StretchPods {
                    first_seen: time("2026-12-10T09:10:00Z"),
                    last_seen: time("2026-12-10T09:20:00Z"),
                    pods: vec![pod("web-a", false)],
                },
                // It reports again, and the workload is no longer in it.
                StretchPods {
                    first_seen: time("2026-12-10T09:50:00Z"),
                    last_seen: time("2026-12-10T09:55:00Z"),
                    pods: vec![],
                },
                // Then it is back.
                StretchPods {
                    first_seen: time("2026-12-10T09:56:00Z"),
                    last_seen: time("2026-12-10T10:00:00Z"),
                    pods: vec![pod("web-b", false)],
                },
            ],
            readings: vec![],
        };
        let made = over(
            "run-shop-test",
            &web(),
            time("2026-12-10T09:00:00Z"),
            time("2026-12-10T10:00:30Z"),
            120,
            kept,
        );
        let bounds: Vec<(&str, u64)> = made.bounds.iter().map(|bound| (bound.at.as_str(), bound.pods)).collect();
        assert_eq!(
            bounds,
            vec![
                // Nothing was known when the window opened.
                ("2026-12-10T09:00:00Z", 0),
                ("2026-12-10T09:10:00Z", 1),
                // A period after its last report, nothing is known again.
                // Its return without the workload says the same, so adds
                // no step.
                ("2026-12-10T09:21:00Z", 0),
                ("2026-12-10T09:56:00Z", 1),
            ]
        );
        assert!(made.samples.is_empty());
        crate::schema::released::check_against("use", &serde_json::to_value(&made).unwrap()).unwrap();
    }
}
