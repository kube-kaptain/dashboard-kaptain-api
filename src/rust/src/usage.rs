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

pub const USE_API_VERSION: &str = "kaptain.org/dashboard-use/1.5";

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

/// One figure over the moments of one span: enough of it kept to say its
/// average and its highest, and no more.
#[derive(Default)]
struct Gathered {
    sum: u128,
    count: u64,
    highest: u64,
}

impl Gathered {
    fn take(&mut self, figure: Option<u64>) {
        if let Some(figure) = figure {
            self.sum += figure as u128;
            self.count += 1;
            self.highest = self.highest.max(figure);
        }
    }

    fn used(&self) -> Option<Used> {
        (self.count > 0).then(|| Used {
            average: ((self.sum + self.count as u128 / 2) / self.count as u128) as u64,
            highest: self.highest,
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

/// Everything read over one span, gathered.
#[derive(Default)]
struct Span {
    pods: u64,
    cpu: Gathered,
    memory: Gathered,
    disk: Gathered,
    volume: Gathered,
}

/// A time through which the subject's pods were the same ones.
struct Members {
    first_seen: Timestamp,
    last_seen: Timestamp,
    names: BTreeSet<String>,
}

/// An answer being worked out, a piece at a time.
///
/// It is given every stretch that touches the window, oldest first, and
/// then every reading in the window of the pods those stretches name,
/// oldest first. It keeps what the answer needs of each and lets the rest
/// go, so what it holds does not grow with the window: a step for each
/// change in what the pods ask for, a line for each change in which pods
/// they are, and a sum for each span.
pub struct Working {
    environment: String,
    subject: Subject,
    from: Timestamp,
    to: Timestamp,
    period: i64,
    quiet_after: i64,
    span: i64,
    bounds: Vec<Bound>,
    members: Vec<Members>,
    last_heard: Option<Timestamp>,
    /// Which of `members` the readings have reached.
    place: usize,
    /// The moment being summed, until a reading of a later one arrives.
    moment: Option<(i64, Moment)>,
    spans: BTreeMap<i64, Span>,
}

impl Working {
    /// `period` is the environment's own sample period, and `quiet_after`
    /// how many seconds may pass without a report before it counts as
    /// silent.
    pub fn new(environment: &str, asked: &Asked, from: Timestamp, to: Timestamp, period: i64, quiet_after: i64) -> Working {
        let period = period.max(1);
        // Spans: the sample period itself where the window is narrow
        // enough, and the fewest whole periods that fit the window otherwise.
        let window = (to.as_second() - from.as_second()).max(1);
        let periods_each = ((window + MOST_SAMPLES * period - 1) / (MOST_SAMPLES * period)).max(1);
        Working {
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
            from,
            to,
            period,
            quiet_after,
            span: period * periods_each,
            bounds: Vec::new(),
            members: Vec::new(),
            last_heard: None,
            place: 0,
            moment: None,
            spans: BTreeMap::new(),
        }
    }

    /// A step in the requests and limits, if it differs from the one before.
    fn step(&mut self, bound: Bound) {
        if !self.bounds.last().is_some_and(|last| same_bound(last, &bound)) {
            self.bounds.push(bound);
        }
    }

    /// A step down to nothing, if the environment was not heard again in
    /// time after its last report: nothing is known of it from then.
    fn silence_until(&mut self, heard_again: Timestamp) {
        let Some(last_heard) = self.last_heard else {
            return;
        };
        if heard_again.as_second() - last_heard.as_second() > self.quiet_after {
            let silent_from = Timestamp::from_second(last_heard.as_second() + self.period).unwrap_or(last_heard);
            if silent_from <= self.to {
                self.step(nothing_from(silent_from));
            }
        }
    }

    /// Take in the subject's pods through one stretch of unchanged state.
    pub fn stretch(&mut self, first_seen: Timestamp, last_seen: Timestamp, pods: &[Pod]) {
        if self.last_heard.is_none() && first_seen > self.from {
            self.step(nothing_from(self.from));
        }
        self.silence_until(first_seen);
        self.step(bound_of(pods, first_seen.max(self.from)));

        // Which pods they were. A stretch with the same ones as the last,
        // and no silence between, is more of the same time.
        let names: BTreeSet<String> = pods.iter().map(|pod| pod.name.clone()).collect();
        let more_of_the_same = self.members.last().is_some_and(|last| {
            last.names == names && first_seen.as_second() - last.last_seen.as_second() <= self.quiet_after
        });
        match self.members.last_mut() {
            Some(last) if more_of_the_same => last.last_seen = last_seen,
            _ => self.members.push(Members {
                first_seen,
                last_seen,
                names,
            }),
        }
        self.last_heard = Some(last_seen);
    }

    /// Every pod the stretches taken in have named: the ones to read.
    pub fn pods(&self) -> Vec<String> {
        let all: BTreeSet<&String> = self.members.iter().flat_map(|members| members.names.iter()).collect();
        all.into_iter().cloned().collect()
    }

    /// Put the moment being summed into its span.
    fn close_moment(&mut self) {
        let Some((at, moment)) = self.moment.take() else {
            return;
        };
        let span = self.spans.entry(at.div_euclid(self.span) * self.span).or_default();
        span.pods = span.pods.max(moment.pods);
        span.cpu.take(moment.cpu);
        span.memory.take(moment.memory);
        span.disk.take(moment.disk);
        span.volume.take(moment.volume);
    }

    /// Take in one reading of one pod. It counts only where its pod was one
    /// of the subject's at the time.
    pub fn reading(&mut self, at: Timestamp, pod: &str, reading: Use) {
        while self.place + 1 < self.members.len() && self.members[self.place + 1].first_seen <= at {
            self.place += 1;
        }
        let Some(members) = self.members.get(self.place) else {
            return;
        };
        if at < members.first_seen || at > members.last_seen || !members.names.contains(pod) {
            return;
        }
        if self.moment.as_ref().is_some_and(|(summed, _)| *summed != at.as_second()) {
            self.close_moment();
        }
        let (_, moment) = self.moment.get_or_insert_with(|| (at.as_second(), Moment::default()));
        moment.pods += 1;
        add(&mut moment.cpu, reading.cpu);
        add(&mut moment.memory, reading.memory);
        add(&mut moment.disk, reading.disk);
        add(&mut moment.volume, reading.volume);
    }

    /// The answer, once everything has been taken in.
    pub fn done(mut self) -> UseOver {
        if self.last_heard.is_none() {
            self.step(nothing_from(self.from));
        }
        self.silence_until(self.to);
        self.close_moment();

        let of_workload = self.subject.kind == "workload";
        let samples = std::mem::take(&mut self.spans)
            .into_iter()
            .map(|(began, span)| Sample {
                at: format_time(Timestamp::from_second(began).unwrap_or(self.from)),
                pods: of_workload.then_some(span.pods),
                cpu: span.cpu.used(),
                memory: span.memory.used(),
                disk: span.disk.used(),
                volume: span.volume.used(),
            })
            .collect();
        UseOver {
            api_version: USE_API_VERSION,
            from: format_time(self.from),
            to: format_time(self.to),
            environment: self.environment,
            subject: self.subject,
            period_seconds: self.span,
            samples,
            bounds: self.bounds,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::Resources;

    /// The subject's pods through one stretch of unchanged state.
    struct StretchPods {
        first_seen: Timestamp,
        last_seen: Timestamp,
        pods: Vec<Pod>,
    }

    /// One reading of one pod.
    struct ReadingAt {
        at: Timestamp,
        pod: String,
        reading: Use,
    }

    /// What a store would hand over, all at once.
    struct Kept {
        period_seconds: i64,
        stretches: Vec<StretchPods>,
        readings: Vec<ReadingAt>,
    }

    /// The answer worked out from everything kept, handed over in order as
    /// a store hands it over.
    fn over(environment: &str, asked: &Asked, from: Timestamp, to: Timestamp, quiet_after: i64, kept: Kept) -> UseOver {
        let mut working = Working::new(environment, asked, from, to, kept.period_seconds, quiet_after);
        for stretch in &kept.stretches {
            working.stretch(stretch.first_seen, stretch.last_seen, &stretch.pods);
        }
        for read in kept.readings {
            working.reading(read.at, &read.pod, read.reading);
        }
        working.done()
    }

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
        assert_eq!(said["apiVersion"], "kaptain.org/dashboard-use/1.5");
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
