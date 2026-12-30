//! Works out a grid from what the environments reported: each cell's status,
//! how each version stands against its neighbours, and each row's priority.
//!
//! All of it is derived when asked, from the reports as they stood at the
//! moment asked about, so the same question about a past moment gets the
//! answer that moment would have given.

use crate::config::{self, Config};
use crate::grid;
use crate::report;
use std::collections::BTreeMap;

/// One environment, as it stood at the moment asked about.
pub struct EnvironmentAt {
    pub name: String,
    pub state: State,
    /// When it last reported, as of that moment
    pub last_report_at: Option<String>,
    /// The reading the use in its report is from. None where no use is given.
    pub use_read: Option<UseRead>,
}

/// The reading an environment's use is from.
pub struct UseRead {
    /// When it was read
    pub at: String,
    /// Whether it is the reading that held at the moment asked about
    pub is_current: bool,
}

pub enum State {
    /// Reports were arriving: this is the one in force.
    Reporting(Box<report::Report>),
    /// It was reporting and had stopped. What it last said is not to be
    /// relied on, so only the version it had is kept, for the column's head.
    OutOfDate { version: Option<String> },
    /// It had never reported.
    NoData,
}

impl State {
    pub fn name(&self) -> &'static str {
        match self {
            State::Reporting(_) => "reporting",
            State::OutOfDate { .. } => "out-of-date",
            State::NoData => "no-data",
        }
    }

    fn report(&self) -> Option<&report::Report> {
        match self {
            State::Reporting(report) => Some(report),
            _ => None,
        }
    }
}

/// What a grid is of: a pipeline's tab, or one environment by itself.
#[derive(Clone)]
pub struct Scope {
    pub kind: &'static str,
    pub id: String,
    pub display_name: String,
    pub description: Option<String>,
    /// Whether the columns have an order. Without one nothing is skipped or
    /// has an upgrade waiting, and every column counts the same.
    pub ordered: bool,
}

/// Compare two versions part by part, as numbers: 1.10 is newer than 1.9.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |text: &str| -> Vec<u64> { text.split('.').map(|part| part.parse().unwrap_or(0)).collect() };
    let (left, right) = (parts(a), parts(b));
    for index in 0..left.len().max(right.len()) {
        let (l, r) = (left.get(index).copied().unwrap_or(0), right.get(index).copied().unwrap_or(0));
        if l != r {
            return l.cmp(&r);
        }
    }
    std::cmp::Ordering::Equal
}

/// How a workload is running, from the facts its agent reported. This is
/// where a report's facts become a judgement.
pub fn runtime_status(workload: &report::Workload) -> &'static str {
    if !workload.found {
        return "missing";
    }
    // A Service of its that was tried and took no connection
    let unanswered = workload.services.iter().any(|service| {
        service
            .ports
            .iter()
            .any(|port| port.result == "refused" || port.result == "timed-out")
    });
    let or_unanswered = |otherwise: &'static str| if unanswered { "not-reachable" } else { otherwise };

    match workload.kind.as_str() {
        // A Job is taken to be good until it shows otherwise.
        "Job" => match workload.jobs.first() {
            Some(job) if job.state == "failed" => "down",
            Some(job) if job.state == "running" && job.failed > 0 => "unsettled",
            _ => or_unanswered("healthy"),
        },
        // A CronJob keeps nothing serving, so it is judged by the pods its
        // runs have left in the cluster, however many that is.
        "CronJob" => {
            let completed = workload.pods.iter().filter(|pod| pod.phase == "Succeeded").count();
            let failed = workload.pods.iter().filter(|pod| pod.phase == "Failed").count();
            if failed > 0 && completed == 0 {
                "down"
            } else if failed > 0 {
                "unsettled"
            } else {
                or_unanswered("healthy")
            }
        }
        "Pod" => match workload.pods.first() {
            Some(pod) if pod.phase == "Succeeded" => "healthy",
            Some(pod) if !pod.ready => "down",
            Some(pod) if pod.restarts > 0 => or_unanswered("unsettled"),
            _ => or_unanswered("healthy"),
        },
        _ => {
            let (desired, ready) = workload
                .replicas
                .as_ref()
                .map(|replicas| (replicas.desired, replicas.ready))
                .unwrap_or((0, 0));
            if desired == 0 {
                // Scaled to nothing on purpose
                "healthy"
            } else if workload.settled == Some(false) {
                // Part way through a rollout. With nothing ready it is down
                // all the same.
                if ready == 0 { "down" } else { "unsettled" }
            } else if ready < desired {
                "down"
            } else if unanswered {
                "not-reachable"
            } else if workload.pods.iter().any(|pod| pod.restarts > 0) {
                // Any restart at all, however long ago: a pod that has
                // restarted stays unsettled until a clean one replaces it.
                "unsettled"
            } else {
                "healthy"
            }
        }
    }
}

/// A pod's own state, for its colour.
fn pod_status(pod: &report::Pod, workload: &report::Workload, orphan: bool) -> &'static str {
    if orphan {
        return "orphan";
    }
    if pod.job.is_some() {
        // A pod of a Job or CronJob takes the state of its run.
        if pod.phase == "Failed" {
            return "down";
        }
        let retrying = pod.phase != "Succeeded"
            && workload
                .jobs
                .iter()
                .any(|job| Some(&job.name) == pod.job.as_ref() && job.failed > 0);
        return if retrying { "unsettled" } else { "healthy" };
    }
    if pod.terminating == Some(true) {
        return "stopping";
    }
    if pod.phase == "Succeeded" {
        return "healthy";
    }
    if !pod.ready {
        // Not yet up is not the same as broken.
        return if pod.phase == "Pending" && pod.reason.as_deref() != Some("ImagePullBackOff") {
            "unsettled"
        } else {
            "down"
        };
    }
    if pod.restarts > 0 { "unsettled" } else { "healthy" }
}

/// The numbers a strategy comes to for one grid's columns.
struct Scoring<'a> {
    config: &'a Config,
    strategy: &'a config::Strategy,
    /// One for each column
    position_weights: Vec<f64>,
    band_factor: f64,
}

impl<'a> Scoring<'a> {
    fn new(config: &'a Config, strategy: &'a config::Strategy, columns: usize, ordered: bool) -> Scoring<'a> {
        // Each column counts twice the one before, so a problem in one
        // environment outweighs the same problem in every one before it put
        // together. Without an order they all count the same.
        let position_weights: Vec<f64> = (0..columns)
            .map(|index| if ordered { 2f64.powi(index as i32) } else { 1.0 })
            .collect();
        // The gap between bands has to be more than a band below can ever
        // add up to: the smallest power of ten above the sum of the weights.
        let sum: f64 = position_weights.iter().sum();
        let mut band_factor = 10.0;
        while band_factor <= sum {
            band_factor *= 10.0;
        }
        Scoring {
            config,
            strategy,
            position_weights,
            band_factor,
        }
    }

    fn band_of(&self, status: &str) -> Option<&str> {
        self.config.scoring.statuses.get(status).map(String::as_str)
    }

    /// Where a status's band comes in the strategy, least severe first.
    /// None for a band that scores nothing.
    fn band_index(&self, status: &str) -> Option<usize> {
        let band = self.band_of(status)?;
        self.strategy.bands.iter().position(|candidate| candidate == band)
    }

    /// Worse is larger. The band decides, and inside a band the fixed order
    /// of the statuses.
    fn severity(&self, status: &str) -> usize {
        let band = self.band_index(status).map(|index| index + 1).unwrap_or(0);
        let order = config::STATUSES.iter().position(|candidate| *candidate == status);
        band * 100 + order.map(|order| config::STATUSES.len() - order).unwrap_or(0)
    }

    fn worst(&self, statuses: &[&'static str]) -> &'static str {
        statuses
            .iter()
            .copied()
            .max_by_key(|status| self.severity(status))
            .unwrap_or("healthy")
    }

    /// What else is true of a cell beside its main status: one status for
    /// each other band present, worst first.
    fn also(&self, primary: &'static str, statuses: &[&'static str]) -> Vec<&'static str> {
        let mut rest: Vec<&'static str> = statuses.iter().copied().filter(|status| *status != "healthy").collect();
        rest.sort_by_key(|status| std::cmp::Reverse(self.severity(status)));
        let mut seen = vec![self.band_of(primary)];
        let mut also = Vec::new();
        for status in rest {
            let band = self.band_of(status);
            if !seen.contains(&band) {
                seen.push(band);
                also.push(status);
            }
        }
        also
    }

    /// A row's score and what it is made of, from its cells' main statuses.
    fn priority(&self, cells: &[Option<&'static str>]) -> (f64, BTreeMap<String, f64>) {
        let mut priority = 0.0;
        let mut parts: BTreeMap<String, f64> = BTreeMap::new();
        for (index, status) in cells.iter().enumerate() {
            let Some(band) = status.and_then(|status| self.band_index(status)) else {
                continue;
            };
            let weight = self.position_weights[index];
            priority += self.band_factor.powi(band as i32 + 1) * weight;
            *parts.entry(self.strategy.bands[band].clone()).or_insert(0.0) += weight;
        }
        (priority, parts)
    }
}

/// How each column's version stands against its neighbours. Each is compared
/// with the ones next to it only: the next one newer means this one was
/// skipped, the one before newer means an upgrade is waiting, and skipped
/// wins when both hold. A neighbour with no version to compare is looked
/// past to the next that has one.
fn relations(versions: &[Option<String>], environments: &[String], ordered: bool) -> Vec<Option<grid::Relation>> {
    let mut found = vec![None; versions.len()];
    if !ordered {
        return found;
    }
    let neighbour = |from: usize, forward: bool| -> Option<usize> {
        let mut index = from;
        loop {
            index = if forward { index.checked_add(1)? } else { index.checked_sub(1)? };
            match versions.get(index)? {
                Some(_) => return Some(index),
                None => continue,
            }
        }
    };
    for (index, version) in versions.iter().enumerate() {
        let Some(version) = version else {
            continue;
        };
        let newer = |other: Option<usize>| {
            other.filter(|other| {
                versions[*other]
                    .as_deref()
                    .is_some_and(|theirs| compare_versions(theirs, version) == std::cmp::Ordering::Greater)
            })
        };
        let relation = if let Some(next) = newer(neighbour(index, true)) {
            Some(("environment-skipped", next))
        } else {
            newer(neighbour(index, false)).map(|previous| ("upgrade-available", previous))
        };
        found[index] = relation.map(|(status, other)| grid::Relation {
            status,
            environment: environments[other].clone(),
            version: versions[other].clone().unwrap_or_default(),
        });
    }
    found
}

fn pods_of(workload: &report::Workload, orphan: bool) -> Vec<grid::Pod> {
    workload
        .pods
        .iter()
        .map(|pod| grid::Pod {
            name: pod.name.clone(),
            status: pod_status(pod, workload, orphan),
            phase: pod.phase.clone(),
            reason: pod.reason.clone(),
            ready: pod.ready,
            terminating: pod.terminating,
            current: pod.current,
            restarts: pod.restarts,
            last_restart_at: pod.last_restart_at.clone(),
            last_restart: pod.last_restart.clone(),
            started_at: pod.started_at.clone(),
            finished_at: pod.finished_at.clone(),
            version: pod.version.clone(),
            job: pod.job.clone(),
            resources: pod.resources.clone(),
        })
        .collect()
}

/// A workload's cell in one environment, before its version is set against
/// its neighbours.
fn workload_cell(workload: &report::Workload, runtime: &'static str, orphan: bool) -> grid::WorkloadCell {
    let serving = workload.replicas.is_some();
    let runs = matches!(workload.kind.as_str(), "Job" | "CronJob").then(|| grid::Runs {
        completed: workload.pods.iter().filter(|pod| pod.phase == "Succeeded").count(),
        failed: workload.pods.iter().filter(|pod| pod.phase == "Failed").count(),
        running: workload
            .pods
            .iter()
            .filter(|pod| pod.phase != "Succeeded" && pod.phase != "Failed")
            .count(),
        retrying: (workload.kind == "Job")
            .then(|| workload.jobs.iter().any(|job| job.state == "running" && job.failed > 0)),
    });
    grid::WorkloadCell {
        status: runtime,
        also: Vec::new(),
        version: workload.version.clone().filter(|_| workload.found && !orphan),
        relation: None,
        replicas: workload.replicas.as_ref().map(|replicas| grid::Replicas {
            desired: replicas.desired,
            // Ready counts pods that are ready and of the revision wanted.
            // During a rollout the old pods still serve, but they are not
            // what was asked for.
            ready: if workload.pods.is_empty() {
                replicas.ready
            } else {
                workload
                    .pods
                    .iter()
                    .filter(|pod| pod.ready && pod.current != Some(false) && pod.terminating != Some(true))
                    .count() as i64
            },
        }),
        rolling: serving.then_some(workload.settled == Some(false)),
        restarts: workload
            .found
            .then(|| workload.pods.iter().map(|pod| pod.restarts).sum()),
        runs,
        services: workload.services.clone(),
        pods: pods_of(workload, orphan),
    }
}

/// The grid for a set of environments at one moment.
pub fn grid(
    config: &Config,
    strategy: &config::Strategy,
    scope: Scope,
    environments: &[EnvironmentAt],
    at: String,
) -> grid::Grid {
    let scoring = Scoring::new(config, strategy, environments.len(), scope.ordered);
    let names: Vec<String> = environments.iter().map(|environment| environment.name.clone()).collect();

    let columns = environments
        .iter()
        .enumerate()
        .map(|(index, environment)| {
            let report = environment.state.report();
            grid::Column {
                environment: environment.name.clone(),
                display_name: config.display_name(&environment.name),
                cluster: config
                    .environment(&environment.name)
                    .map(|entry| entry.cluster.clone())
                    .unwrap_or_default(),
                cluster_parent: config
                    .environment(&environment.name)
                    .and_then(|entry| entry.cluster_parent.clone()),
                state: environment.state.name(),
                version: match &environment.state {
                    State::Reporting(report) => Some(report.environment.version.clone()),
                    State::OutOfDate { version } => version.clone(),
                    State::NoData => None,
                },
                last_report_at: environment.last_report_at.clone(),
                use_read_at: environment.use_read.as_ref().map(|read| read.at.clone()),
                use_is_current: environment.use_read.as_ref().map(|read| read.is_current),
                deploy: report.and_then(|report| report.deploy.as_ref()).map(|deploy| grid::Deploy {
                    state: deploy.state.clone(),
                    version: deploy.version.clone(),
                    phase: deploy.phase.clone(),
                    started_at: deploy.started_at.clone(),
                    finished_version: deploy.finished_version.clone(),
                    finished_at: deploy.finished_at.clone(),
                }),
                position_weight: scoring.position_weights[index],
            }
        })
        .collect();

    // Every unit any reporting environment declares, by name, in the order
    // first met.
    let mut unit_names: Vec<String> = Vec::new();
    for environment in environments {
        for unit in environment.state.report().into_iter().flat_map(|report| report.units.iter()) {
            if !unit_names.contains(&unit.name) {
                unit_names.push(unit.name.clone());
            }
        }
    }

    let mut units = Vec::new();

    // What was found and declared nowhere: one set, first.
    if let Some(orphans) = orphan_set(&scoring, environments, &names) {
        units.push(orphans);
    }

    for unit_name in unit_names {
        // The unit as each environment declares it, or not
        let declared: Vec<Option<&report::Unit>> = environments
            .iter()
            .map(|environment| {
                environment
                    .state
                    .report()
                    .and_then(|report| report.units.iter().find(|unit| unit.name == unit_name))
            })
            .collect();
        let Some(first) = declared.iter().flatten().next() else {
            continue;
        };

        // Its workloads, by kind and name, in the order first met
        let mut keys: Vec<(String, String)> = Vec::new();
        for workload in declared.iter().flatten().flat_map(|unit| unit.workloads.iter()) {
            let key = (workload.kind.clone(), workload.name.clone());
            if !keys.contains(&key) {
                keys.push(key);
            }
        }

        // How each workload runs in each environment, kept for the unit's
        // own cells
        let mut running: Vec<Vec<&'static str>> = vec![Vec::new(); environments.len()];
        let mut workloads = Vec::new();

        for (kind, name) in keys {
            let found: Vec<Option<&report::Workload>> = declared
                .iter()
                .map(|unit| {
                    unit.and_then(|unit| {
                        unit.workloads
                            .iter()
                            .find(|workload| workload.kind == kind && workload.name == name)
                    })
                })
                .collect();
            let runtimes: Vec<Option<&'static str>> = found.iter().map(|w| w.map(runtime_status)).collect();
            for (index, runtime) in runtimes.iter().enumerate() {
                if let Some(runtime) = runtime {
                    running[index].push(runtime);
                }
            }
            // A version to compare: there, and not missing
            let versions: Vec<Option<String>> = found
                .iter()
                .map(|workload| workload.filter(|w| w.found).and_then(|w| w.version.clone()))
                .collect();
            let related = relations(&versions, &names, scope.ordered);

            let mut cells = BTreeMap::new();
            let mut statuses = Vec::new();
            for (index, workload) in found.iter().enumerate() {
                let (Some(workload), Some(runtime)) = (workload, runtimes[index]) else {
                    statuses.push(None);
                    continue;
                };
                let mut cell = workload_cell(workload, runtime, false);
                let relation = related[index].clone();
                let mut all = vec![runtime];
                if let Some(relation) = &relation {
                    all.push(relation.status);
                }
                cell.status = scoring.worst(&all);
                cell.also = scoring.also(cell.status, &all);
                cell.relation = relation;
                statuses.push(Some(cell.status));
                cells.insert(names[index].clone(), cell);
            }
            let (priority, priority_parts) = scoring.priority(&statuses);
            let sample = found.iter().flatten().next();
            workloads.push(grid::Workload {
                id: format!("{unit_name}/{kind}/{name}"),
                kind,
                name,
                path: sample.and_then(|workload| workload.path.clone()),
                project: sample.and_then(|workload| workload.project.clone()),
                priority,
                priority_parts,
                cells,
            });
        }

        // The unit's own cells: the worst of how its workloads are running
        // and how its own version stands. A workload's version standing is
        // not rolled up: the unit's own version already says it.
        let versions: Vec<Option<String>> = declared
            .iter()
            .map(|unit| unit.map(|unit| unit.version.clone()).filter(|version| !version.is_empty()))
            .collect();
        let related = relations(&versions, &names, scope.ordered);
        let mut cells = BTreeMap::new();
        let mut statuses = Vec::new();
        for (index, unit) in declared.iter().enumerate() {
            let Some(unit) = unit else {
                statuses.push(None);
                continue;
            };
            let relation = related[index].clone();
            let mut all = running[index].clone();
            if let Some(relation) = &relation {
                all.push(relation.status);
            }
            let status = scoring.worst(&all);
            statuses.push(Some(status));
            cells.insert(
                names[index].clone(),
                grid::UnitCell {
                    status,
                    also: scoring.also(status, &all),
                    version: Some(unit.version.clone()).filter(|version| !version.is_empty()),
                    relation,
                    workloads: grid::Counts {
                        total: running[index].len(),
                        healthy: running[index].iter().filter(|status| **status == "healthy").count(),
                    },
                },
            );
        }
        let (priority, priority_parts) = scoring.priority(&statuses);
        let product = first.kind == "product";
        units.push(grid::Unit {
            id: unit_name.clone(),
            kind: first.kind.clone(),
            // A product is shown by its short name: its kind already says
            // what it is.
            name: first.short_name.clone().filter(|_| product).unwrap_or_else(|| unit_name.clone()),
            full_name: product.then(|| unit_name.clone()),
            priority,
            priority_parts,
            cells,
            workloads,
        });
    }

    grid::Grid {
        api_version: grid::GRID_API_VERSION,
        at,
        scope: grid::Scope {
            kind: scope.kind,
            id: scope.id,
            display_name: scope.display_name,
            description: scope.description,
            ordered: scope.ordered,
        },
        strategy: grid::Strategy {
            id: strategy.id.clone(),
            display_name: strategy.display_name.clone().unwrap_or_else(|| strategy.id.clone()),
            description: strategy.description.clone(),
            band_factor: scoring.band_factor,
            bands: strategy
                .bands
                .iter()
                .enumerate()
                .map(|(index, band)| grid::Band {
                    id: band.clone(),
                    weight: scoring.band_factor.powi(index as i32 + 1),
                })
                .collect(),
        },
        columns,
        units,
    }
}

/// Everything found in an environment that it does not declare, gathered
/// into one unit. Anything could have made an orphan, so it has no version
/// and is compared with nothing.
fn orphan_set(scoring: &Scoring, environments: &[EnvironmentAt], names: &[String]) -> Option<grid::Unit> {
    let mut keys: Vec<(String, String)> = Vec::new();
    for workload in environments
        .iter()
        .filter_map(|environment| environment.state.report())
        .flat_map(|report| report.orphans.iter())
    {
        let key = (workload.kind.clone(), workload.name.clone());
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    if keys.is_empty() {
        return None;
    }

    let mut counts = vec![0usize; environments.len()];
    let mut workloads = Vec::new();
    for (kind, name) in keys {
        let mut cells = BTreeMap::new();
        let mut statuses = Vec::new();
        for (index, environment) in environments.iter().enumerate() {
            let found = environment
                .state
                .report()
                .and_then(|report| report.orphans.iter().find(|w| w.kind == kind && w.name == name));
            match found {
                Some(workload) => {
                    counts[index] += 1;
                    statuses.push(Some("orphan"));
                    cells.insert(names[index].clone(), workload_cell(workload, "orphan", true));
                }
                None => statuses.push(None),
            }
        }
        let (priority, priority_parts) = scoring.priority(&statuses);
        workloads.push(grid::Workload {
            id: format!("orphans/{kind}/{name}"),
            kind,
            name,
            path: None,
            project: None,
            priority,
            priority_parts,
            cells,
        });
    }

    let mut cells = BTreeMap::new();
    let mut statuses = Vec::new();
    for (index, count) in counts.iter().enumerate() {
        if *count == 0 {
            statuses.push(None);
            continue;
        }
        statuses.push(Some("orphan"));
        cells.insert(
            names[index].clone(),
            grid::UnitCell {
                status: "orphan",
                also: Vec::new(),
                version: None,
                relation: None,
                workloads: grid::Counts {
                    total: *count,
                    healthy: 0,
                },
            },
        );
    }
    let (priority, priority_parts) = scoring.priority(&statuses);
    Some(grid::Unit {
        id: "orphans".to_string(),
        kind: "orphan-set".to_string(),
        name: "orphans".to_string(),
        full_name: None,
        priority,
        priority_parts,
        cells,
        workloads,
    })
}

/// The worst status of any cell in a grid, and how many workloads it holds,
/// for the dot and the count on its tab.
pub fn summary(config: &Config, strategy: &config::Strategy, grid: &grid::Grid) -> (&'static str, usize) {
    let scoring = Scoring::new(config, strategy, grid.columns.len(), grid.scope.ordered);
    let statuses: Vec<&'static str> = grid
        .units
        .iter()
        .flat_map(|unit| unit.cells.values().map(|cell| cell.status))
        .collect();
    let workloads = grid
        .units
        .iter()
        .filter(|unit| unit.kind != "orphan-set")
        .map(|unit| unit.workloads.len())
        .sum();
    (scoring.worst(&statuses), workloads)
}

#[cfg(test)]
mod tests {
    use super::*;

    // No scoring of its own, so every test here is scored by the api's own.
    const CONFIG: &str = r#"
apiVersion: kaptain.org/dashboard-config/1.5
environments:
  run-shop-dev:   { cluster: cluster-a, displayName: Dev }
  run-shop-test:  { cluster: cluster-b, displayName: Test }
  run-shop-prod:  { cluster: cluster-c, clusterParent: prod-main, displayName: Prod }
pipelines:
  - id: shop
    displayName: Shop
    environments: [run-shop-dev, run-shop-test, run-shop-prod]
"#;

    fn pod(name: &str, ready: bool, restarts: i64) -> report::Pod {
        report::Pod {
            name: name.to_string(),
            phase: "Running".to_string(),
            ready,
            restarts,
            current: Some(true),
            ..Default::default()
        }
    }

    fn deployment(name: &str, version: &str, desired: i64, pods: Vec<report::Pod>) -> report::Workload {
        let ready = pods.iter().filter(|pod| pod.ready).count() as i64;
        report::Workload {
            kind: "Deployment".to_string(),
            name: name.to_string(),
            version: Some(version.to_string()),
            found: true,
            replicas: Some(report::Replicas {
                desired,
                current: Some(desired),
                updated: Some(desired),
                ready,
                available: Some(ready),
            }),
            settled: Some(true),
            pods,
            ..Default::default()
        }
    }

    fn environment(name: &str, product_version: &str, workloads: Vec<report::Workload>) -> EnvironmentAt {
        EnvironmentAt {
            name: name.to_string(),
            state: State::Reporting(Box::new(report::Report {
                api_version: "kaptain.org/dashboard-report/1.4".to_string(),
                environment: report::Environment {
                    name: name.to_string(),
                    short_name: None,
                    kind: "environment".to_string(),
                    version: "1.8.0".to_string(),
                },
                agent: report::Agent {
                    version: "1.1".to_string(),
                    sample_period_seconds: 60,
                    retention_days: 21,
                },
                observed_at: "2026-12-10T09:30:00Z".to_string(),
                deploy: None,
                units: vec![report::Unit {
                    kind: "product".to_string(),
                    name: "shop-product".to_string(),
                    short_name: Some("shop".to_string()),
                    version: product_version.to_string(),
                    workloads,
                }],
                orphans: vec![],
            })),
            last_report_at: Some("2026-12-10T09:30:00Z".to_string()),
            use_read: None,
        }
    }

    fn shop_scope() -> Scope {
        Scope {
            kind: "pipeline",
            id: "shop".to_string(),
            display_name: "Shop".to_string(),
            description: None,
            ordered: true,
        }
    }

    fn healthy_web(version: &str) -> report::Workload {
        deployment("shop-web", version, 2, vec![pod("a", true, 0), pod("b", true, 0)])
    }

    #[test]
    fn versions_compare_part_by_part() {
        use std::cmp::Ordering::*;
        assert_eq!(compare_versions("1.10", "1.9"), Greater);
        assert_eq!(compare_versions("1.2", "1.2.0"), Equal);
        assert_eq!(compare_versions("2.3.0", "2.3.1"), Less);
    }

    #[test]
    fn facts_become_a_runtime_status() {
        assert_eq!(runtime_status(&healthy_web("1.0")), "healthy");

        let missing = report::Workload {
            kind: "Deployment".to_string(),
            name: "gone".to_string(),
            found: false,
            ..Default::default()
        };
        assert_eq!(runtime_status(&missing), "missing");

        let down = deployment("w", "1.0", 2, vec![pod("a", true, 0), pod("b", false, 9)]);
        assert_eq!(runtime_status(&down), "down");

        // Any restart at all
        let restarted = deployment("w", "1.0", 2, vec![pod("a", true, 0), pod("b", true, 1)]);
        assert_eq!(runtime_status(&restarted), "unsettled");

        let mut rolling = healthy_web("1.0");
        rolling.settled = Some(false);
        assert_eq!(runtime_status(&rolling), "unsettled");

        // Ready pods, and a Service that takes no connection
        let mut unanswered = healthy_web("1.0");
        unanswered.services = vec![report::Service {
            name: "shop-web".to_string(),
            ports: vec![report::ServicePort {
                port: 80,
                name: None,
                result: "refused".to_string(),
            }],
        }];
        assert_eq!(runtime_status(&unanswered), "not-reachable");

        // With nothing ready it is down, not unreachable
        let mut both = deployment("w", "1.0", 1, vec![pod("a", false, 0)]);
        both.services = unanswered.services.clone();
        assert_eq!(runtime_status(&both), "down");

        // A Service that was left alone on purpose says nothing
        let mut excluded = healthy_web("1.0");
        excluded.services = vec![report::Service {
            name: "shop-web".to_string(),
            ports: vec![report::ServicePort {
                port: 5432,
                name: None,
                result: "excluded".to_string(),
            }],
        }];
        assert_eq!(runtime_status(&excluded), "healthy");
    }

    #[test]
    fn a_cron_job_is_judged_by_the_pods_its_runs_left() {
        let run = |phase: &str| report::Pod {
            name: format!("run-{phase}"),
            phase: phase.to_string(),
            job: Some("job".to_string()),
            ..Default::default()
        };
        let cron = |pods: Vec<report::Pod>| report::Workload {
            kind: "CronJob".to_string(),
            name: "report".to_string(),
            found: true,
            pods,
            ..Default::default()
        };
        assert_eq!(runtime_status(&cron(vec![])), "healthy");
        assert_eq!(runtime_status(&cron(vec![run("Succeeded"), run("Succeeded")])), "healthy");
        assert_eq!(runtime_status(&cron(vec![run("Succeeded"), run("Failed")])), "unsettled");
        assert_eq!(runtime_status(&cron(vec![run("Failed"), run("Failed")])), "down");
        assert_eq!(runtime_status(&cron(vec![run("Running")])), "healthy");
    }

    #[test]
    fn a_grid_is_worked_out() {
        let config = Config::parse(CONFIG).unwrap();
        // The product is on 1.4.3 in dev and test and 1.4.2 in prod, so prod
        // has an upgrade waiting. In test a pod of shop-web has restarted,
        // and its agent said how the run before ended.
        let restarted = report::Pod {
            last_restart_at: Some("2026-12-10T08:51:17Z".to_string()),
            last_restart: Some(report::LastRestart {
                container: "shop-web".to_string(),
                reason: Some("OOMKilled".to_string()),
                exit_code: 137,
                started_at: Some("2026-12-10T04:39:02Z".to_string()),
                finished_at: Some("2026-12-10T08:51:17Z".to_string()),
                ..Default::default()
            }),
            ..pod("b", true, 4)
        };
        let environments = vec![
            environment("run-shop-dev", "1.4.3", vec![healthy_web("2.3.1")]),
            environment(
                "run-shop-test",
                "1.4.3",
                vec![deployment("shop-web", "2.3.1", 2, vec![pod("a", true, 0), restarted])],
            ),
            environment("run-shop-prod", "1.4.2", vec![healthy_web("2.3.0")]),
        ];
        let made = grid(
            &config,
            config.strategy(None),
            shop_scope(),
            &environments,
            "2026-12-10T09:30:20Z".to_string(),
        );

        // Three columns weigh 1, 2 and 4, which sum to 7, so the factor is 10.
        let weights: Vec<f64> = made.columns.iter().map(|column| column.position_weight).collect();
        assert_eq!(weights, vec![1.0, 2.0, 4.0]);
        assert_eq!(made.strategy.band_factor, 10.0);

        // What a cluster is within comes through where the config gives it,
        // and is left out of the answer where it does not.
        let parents: Vec<Option<&str>> = made.columns.iter().map(|column| column.cluster_parent.as_deref()).collect();
        assert_eq!(parents, vec![None, None, Some("prod-main")]);
        let answer = serde_json::to_value(&made).unwrap();
        assert_eq!(answer["columns"][2]["clusterParent"], "prod-main");
        assert!(answer["columns"][0].get("clusterParent").is_none());
        // And the whole answer is a grid as the released schema has it.
        crate::schema::released::check_against("grid", &answer).unwrap();

        // How a pod last restarted comes through as it was reported, with
        // nothing added for what the agent did not say. A pod that has not
        // restarted says nothing of it.
        let pods = answer["units"][0]["workloads"][0]["cells"]["run-shop-test"]["pods"].as_array().unwrap();
        let of = |name: &str| pods.iter().find(|pod| pod["name"] == name).unwrap();
        assert_eq!(
            of("b")["lastRestart"],
            serde_json::json!({
                "container": "shop-web",
                "reason": "OOMKilled",
                "exitCode": 137,
                "startedAt": "2026-12-10T04:39:02Z",
                "finishedAt": "2026-12-10T08:51:17Z"
            })
        );
        assert!(of("a").get("lastRestart").is_none());

        assert_eq!(made.units.len(), 1);
        let product = &made.units[0];
        assert_eq!(product.name, "shop");
        assert_eq!(product.full_name.as_deref(), Some("shop-product"));
        assert_eq!(product.cells["run-shop-dev"].status, "healthy");
        assert_eq!(product.cells["run-shop-test"].status, "unsettled");
        let prod = &product.cells["run-shop-prod"];
        assert_eq!(prod.status, "upgrade-available");
        assert_eq!(prod.relation.as_ref().unwrap().environment, "run-shop-test");
        assert_eq!(prod.relation.as_ref().unwrap().version, "1.4.3");
        // Dodgy in the second column, changed in the third: 1000 x 2 + 10 x 4
        assert_eq!(product.priority, 2040.0);
        assert_eq!(product.priority_parts["dodgy"], 2.0);
        assert_eq!(product.priority_parts["changed"], 4.0);

        let web = &product.workloads[0];
        assert_eq!(web.id, "shop-product/Deployment/shop-web");
        assert_eq!(web.cells["run-shop-test"].status, "unsettled");
        assert_eq!(web.cells["run-shop-test"].restarts, Some(4));
        assert_eq!(web.cells["run-shop-test"].pods[1].status, "unsettled");
        assert_eq!(web.cells["run-shop-prod"].status, "upgrade-available");
        assert_eq!(web.priority, 2040.0);

        let (worst, workloads) = summary(&config, config.strategy(None), &made);
        assert_eq!(worst, "unsettled");
        assert_eq!(workloads, 1);
    }

    #[test]
    fn a_skipped_environment_and_one_looked_past() {
        let config = Config::parse(CONFIG).unwrap();
        // Test is behind dev and prod: it was skipped.
        let environments = vec![
            environment("run-shop-dev", "1.5.0", vec![healthy_web("1.0")]),
            environment("run-shop-test", "1.4.0", vec![healthy_web("1.0")]),
            environment("run-shop-prod", "1.5.0", vec![healthy_web("1.0")]),
        ];
        let made = grid(&config, config.strategy(None), shop_scope(), &environments, String::new());
        let cells = &made.units[0].cells;
        assert_eq!(cells["run-shop-dev"].status, "healthy");
        assert_eq!(cells["run-shop-test"].status, "environment-skipped");
        assert_eq!(cells["run-shop-prod"].status, "healthy");

        // With test out of date, prod is compared with dev, past it.
        let environments = vec![
            environment("run-shop-dev", "1.5.0", vec![healthy_web("1.0")]),
            EnvironmentAt {
                name: "run-shop-test".to_string(),
                state: State::OutOfDate {
                    version: Some("1.8.0".to_string()),
                },
                last_report_at: Some("2026-12-10T08:00:00Z".to_string()),
                use_read: None,
            },
            environment("run-shop-prod", "1.4.0", vec![healthy_web("1.0")]),
        ];
        let made = grid(&config, config.strategy(None), shop_scope(), &environments, String::new());
        assert_eq!(made.columns[1].state, "out-of-date");
        let cells = &made.units[0].cells;
        // No cell at all in the column that is out of date
        assert!(!cells.contains_key("run-shop-test"));
        assert_eq!(cells["run-shop-prod"].status, "upgrade-available");
        assert_eq!(cells["run-shop-prod"].relation.as_ref().unwrap().environment, "run-shop-dev");
    }

    #[test]
    fn the_rule_decides_which_status_is_the_worst() {
        let config = Config::parse(CONFIG).unwrap();
        // In test the product is behind, and a pod has restarted: both hold.
        let environments = vec![
            environment("run-shop-dev", "1.5.0", vec![healthy_web("1.0")]),
            environment(
                "run-shop-test",
                "1.4.0",
                vec![deployment("shop-web", "1.0", 1, vec![pod("a", true, 2)])],
            ),
            environment("run-shop-prod", "1.5.0", vec![healthy_web("1.0")]),
        ];
        let by_default = grid(&config, config.strategy(Some("default")), shop_scope(), &environments, String::new());
        let cell = &by_default.units[0].cells["run-shop-test"];
        assert_eq!(cell.status, "unsettled");
        assert_eq!(cell.also, vec!["environment-skipped"]);

        let sequence_higher =
            grid(&config, config.strategy(Some("out-of-sequence-higher")), shop_scope(), &environments, String::new());
        let cell = &sequence_higher.units[0].cells["run-shop-test"];
        assert_eq!(cell.status, "environment-skipped");
        assert_eq!(cell.also, vec!["unsettled"]);
    }

    #[test]
    fn orphans_are_gathered_into_one_set_first() {
        let config = Config::parse(CONFIG).unwrap();
        let mut dev = environment("run-shop-dev", "1.5.0", vec![healthy_web("1.0")]);
        if let State::Reporting(report) = &mut dev.state {
            report.orphans = vec![report::Workload {
                kind: "Pod".to_string(),
                name: "debug-shell".to_string(),
                found: true,
                pods: vec![pod("debug-shell", true, 0)],
                ..Default::default()
            }];
        }
        let environments = vec![dev, environment("run-shop-test", "1.5.0", vec![healthy_web("1.0")])];
        let made = grid(&config, config.strategy(None), shop_scope(), &environments, String::new());
        let orphans = &made.units[0];
        assert_eq!(orphans.kind, "orphan-set");
        assert_eq!(orphans.cells["run-shop-dev"].status, "orphan");
        assert!(!orphans.cells.contains_key("run-shop-test"));
        assert_eq!(orphans.workloads[0].cells["run-shop-dev"].pods[0].status, "orphan");
        // Broken, in the first of two columns: the factor is 10, so 10000 x 1
        assert_eq!(orphans.priority, 10000.0);
        assert_eq!(orphans.workloads[0].cells["run-shop-dev"].version, None);
    }
}
