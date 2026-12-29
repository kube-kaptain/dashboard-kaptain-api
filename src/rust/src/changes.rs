//! What changed on one tab over a window: the answer
//! spec-dashboard-kaptain-api's changes schema lays out, and how it is
//! worked out.
//!
//! A grid says how things stood at one moment. Between two moments at which
//! nothing was reported differently, it is the same grid. So the moments
//! that matter are the ones where an environment's state changed, or where
//! one fell silent, and a change is what differs between the grid just
//! before such a moment and the grid at it.

use crate::grid;
use jiff::Timestamp;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const CHANGES_API_VERSION: &str = "kaptain.org/dashboard-changes/1.4";

/// The most changes an answer holds. A window with more says where it
/// stopped, and is carried on from there.
pub const MOST_CHANGES: usize = 200;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changes {
    pub api_version: &'static str,
    pub from: String,
    pub to: String,
    pub scope: grid::Scope,
    pub strategy: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    pub changes: Vec<Change>,
}

#[derive(Serialize)]
pub struct Change {
    pub at: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub environments: Vec<EnvironmentChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub units: Vec<Unit>,
}

/// What something was and what it became. No `from` where it was not there
/// before, and no `to` where it is gone.
#[derive(Serialize, Debug, PartialEq)]
pub struct Changed<T> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<T>,
}

#[derive(Serialize)]
pub struct StateChange {
    pub from: &'static str,
    pub to: &'static str,
}

#[derive(Serialize)]
pub struct EnvironmentChange {
    pub environment: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<StateChange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<Changed<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deploy: Option<Changed<grid::Deploy>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unit {
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub cells: BTreeMap<String, UnitCellChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub workloads: Vec<Workload>,
}

#[derive(Serialize)]
pub struct Workload {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub cells: BTreeMap<String, WorkloadCellChange>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Counts {
    pub total: usize,
    pub healthy: usize,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Replicas {
    pub desired: i64,
    pub ready: i64,
}

#[derive(Serialize)]
pub struct UnitCellChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Changed<&'static str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<Changed<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workloads: Option<Changed<Counts>>,
}

#[derive(Serialize)]
pub struct WorkloadCellChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Changed<&'static str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<Changed<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replicas: Option<Changed<Replicas>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restarts: Option<Changed<i64>>,
}

/// When one environment's stretches of unchanged state began and ended over
/// a window, oldest first, and how long it may go unheard before it counts
/// as silent.
pub struct Stretches {
    pub environment: String,
    pub quiet_after_seconds: i64,
    pub spans: Vec<(Timestamp, Timestamp)>,
}

/// The moments in a window at which a grid changes, each with the
/// environments that changed it. The window is what came after `from`, up to
/// and including `to`.
///
/// A stretch beginning is one: the environment said something new, or was
/// heard again. So is the moment its last report stops counting, if nothing
/// has been heard by then.
pub fn moments(environments: &[Stretches], from: Timestamp, to: Timestamp) -> BTreeMap<Timestamp, BTreeSet<String>> {
    let mut found: BTreeMap<Timestamp, BTreeSet<String>> = BTreeMap::new();
    let mut note = |at: Timestamp, environment: &str| {
        if at > from && at <= to {
            found.entry(at).or_default().insert(environment.to_string());
        }
    };
    for environment in environments {
        for (place, (began, last_heard)) in environment.spans.iter().enumerate() {
            note(*began, &environment.environment);
            let Ok(silent_at) = Timestamp::from_second(last_heard.as_second() + environment.quiet_after_seconds + 1) else {
                continue;
            };
            let heard_in_time = environment
                .spans
                .get(place + 1)
                .is_some_and(|(next_began, _)| *next_began < silent_at);
            if !heard_in_time {
                note(silent_at, &environment.environment);
            }
        }
    }
    found
}

fn changed<T: PartialEq>(from: Option<T>, to: Option<T>) -> Option<Changed<T>> {
    (from != to).then_some(Changed { from, to })
}

fn unit_cell(before: Option<&grid::UnitCell>, after: Option<&grid::UnitCell>) -> Option<UnitCellChange> {
    let counts = |cell: &grid::UnitCell| Counts {
        total: cell.workloads.total,
        healthy: cell.workloads.healthy,
    };
    let change = UnitCellChange {
        status: changed(before.map(|cell| cell.status), after.map(|cell| cell.status)),
        version: changed(
            before.and_then(|cell| cell.version.clone()),
            after.and_then(|cell| cell.version.clone()),
        ),
        workloads: changed(before.map(counts), after.map(counts)),
    };
    (change.status.is_some() || change.version.is_some() || change.workloads.is_some()).then_some(change)
}

fn workload_cell(before: Option<&grid::WorkloadCell>, after: Option<&grid::WorkloadCell>) -> Option<WorkloadCellChange> {
    let replicas = |cell: &grid::WorkloadCell| {
        cell.replicas.as_ref().map(|replicas| Replicas {
            desired: replicas.desired,
            ready: replicas.ready,
        })
    };
    let change = WorkloadCellChange {
        status: changed(before.map(|cell| cell.status), after.map(|cell| cell.status)),
        version: changed(
            before.and_then(|cell| cell.version.clone()),
            after.and_then(|cell| cell.version.clone()),
        ),
        replicas: changed(before.and_then(replicas), after.and_then(replicas)),
        restarts: changed(before.and_then(|cell| cell.restarts), after.and_then(|cell| cell.restarts)),
    };
    (change.status.is_some() || change.version.is_some() || change.replicas.is_some() || change.restarts.is_some())
        .then_some(change)
}

/// Everything two sets of cells are keyed by, less what is to be passed over.
fn keys<'a, T>(
    before: Option<&'a BTreeMap<String, T>>,
    after: Option<&'a BTreeMap<String, T>>,
    passed_over: &BTreeSet<&str>,
) -> BTreeSet<&'a String> {
    before
        .into_iter()
        .chain(after)
        .flat_map(|cells| cells.keys())
        .filter(|environment| !passed_over.contains(environment.as_str()))
        .collect()
}

/// The ids of two lists of rows, in the later one's order, then whatever
/// only the earlier one has.
fn ids<'a, T>(before: &'a [T], after: &'a [T], id: impl Fn(&'a T) -> &'a str) -> Vec<&'a str> {
    let mut listed: Vec<&str> = after.iter().map(&id).collect();
    for row in before {
        if !listed.contains(&id(row)) {
            listed.push(id(row));
        }
    }
    listed
}

/// What differs between the grid just before a moment and the grid at it.
pub fn between(before: &grid::Grid, after: &grid::Grid, at: String) -> Change {
    // An environment whose state changed gains or loses every cell at once.
    // The state says so, and its cells are passed over.
    let mut passed_over: BTreeSet<&str> = BTreeSet::new();
    let mut environments = Vec::new();
    for column in &after.columns {
        let Some(earlier) = before.columns.iter().find(|earlier| earlier.environment == column.environment) else {
            continue;
        };
        let state = (earlier.state != column.state).then_some(StateChange {
            from: earlier.state,
            to: column.state,
        });
        if state.is_some() {
            passed_over.insert(column.environment.as_str());
        }
        let version = changed(earlier.version.clone(), column.version.clone());
        // What a deploy was doing goes with a state too: one that is not
        // reporting says nothing of it.
        let deploy = if state.is_some() {
            None
        } else {
            changed(earlier.deploy.clone(), column.deploy.clone())
        };
        if state.is_some() || version.is_some() || deploy.is_some() {
            environments.push(EnvironmentChange {
                environment: column.environment.clone(),
                state,
                version,
                deploy,
            });
        }
    }

    let mut units = Vec::new();
    for unit_id in ids(&before.units, &after.units, |unit| unit.id.as_str()) {
        let earlier = before.units.iter().find(|unit| unit.id == unit_id);
        let later = after.units.iter().find(|unit| unit.id == unit_id);
        let Some(named) = later.or(earlier) else {
            continue;
        };

        let mut cells = BTreeMap::new();
        for environment in keys(earlier.map(|unit| &unit.cells), later.map(|unit| &unit.cells), &passed_over) {
            let change = unit_cell(
                earlier.and_then(|unit| unit.cells.get(environment)),
                later.and_then(|unit| unit.cells.get(environment)),
            );
            if let Some(change) = change {
                cells.insert(environment.clone(), change);
            }
        }

        let nothing: &[grid::Workload] = &[];
        let rows_before = earlier.map_or(nothing, |unit| unit.workloads.as_slice());
        let rows_after = later.map_or(nothing, |unit| unit.workloads.as_slice());
        let mut workloads = Vec::new();
        for workload_id in ids(rows_before, rows_after, |workload| workload.id.as_str()) {
            let earlier = rows_before.iter().find(|workload| workload.id == workload_id);
            let later = rows_after.iter().find(|workload| workload.id == workload_id);
            let Some(named) = later.or(earlier) else {
                continue;
            };
            let mut cells = BTreeMap::new();
            for environment in keys(
                earlier.map(|workload| &workload.cells),
                later.map(|workload| &workload.cells),
                &passed_over,
            ) {
                let change = workload_cell(
                    earlier.and_then(|workload| workload.cells.get(environment)),
                    later.and_then(|workload| workload.cells.get(environment)),
                );
                if let Some(change) = change {
                    cells.insert(environment.clone(), change);
                }
            }
            if !cells.is_empty() {
                workloads.push(Workload {
                    id: named.id.clone(),
                    kind: named.kind.clone(),
                    name: named.name.clone(),
                    cells,
                });
            }
        }

        if !cells.is_empty() || !workloads.is_empty() {
            units.push(Unit {
                id: named.id.clone(),
                kind: named.kind.clone(),
                name: named.name.clone(),
                full_name: named.full_name.clone(),
                cells,
                workloads,
            });
        }
    }

    Change { at, environments, units }
}

// Its small grids are made by the timeline's tests too.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::Config;
    use crate::derive::{self, EnvironmentAt, Scope, State};
    use crate::report::Report;
    use serde_json::{Value, json};

    pub(crate) const CONFIG: &str = r#"
apiVersion: kaptain.org/dashboard-config/1.4
environments:
  run-shop-test:  { cluster: cluster-b, displayName: Test }
  run-shop-prod:  { cluster: cluster-c, displayName: Prod }
pipelines:
  - id: shop
    displayName: Shop
    environments: [run-shop-test, run-shop-prod]
"#;

    pub(crate) fn time(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    /// shop-web as a report gives it: two pods wanted, so many ready, with
    /// so many restarts between them.
    pub(crate) fn web(version: &str, ready: i64, restarts: i64) -> Value {
        json!({
            "kind": "Deployment", "name": "shop-web", "version": version, "found": true, "settled": true,
            "replicas": { "desired": 2, "current": 2, "updated": 2, "ready": ready, "available": ready },
            "pods": [
                { "name": "web-a", "phase": "Running", "ready": true, "current": true, "restarts": 0 },
                { "name": "web-b", "phase": "Running", "ready": ready == 2, "current": true, "restarts": restarts }
            ]
        })
    }

    pub(crate) fn reporting(name: &str, version: &str, product: &str, workloads: Vec<Value>, orphans: Vec<Value>, deploy: Value) -> EnvironmentAt {
        let report: Report = serde_json::from_value(json!({
            "apiVersion": "kaptain.org/dashboard-report/1.4",
            "environment": { "name": name, "kind": "environment", "version": version },
            "agent": { "version": "1.5", "samplePeriodSeconds": 60, "retentionDays": 21 },
            "observedAt": "2026-12-10T09:30:00Z",
            "deploy": deploy,
            "units": [{ "kind": "product", "name": "shop-product", "shortName": "shop", "version": product, "workloads": workloads }],
            "orphans": orphans
        }))
        .unwrap();
        EnvironmentAt {
            name: name.to_string(),
            state: State::Reporting(Box::new(report)),
            last_report_at: Some("2026-12-10T09:30:00Z".to_string()),
            use_read: None,
        }
    }

    pub(crate) fn out_of_date(name: &str) -> EnvironmentAt {
        EnvironmentAt {
            name: name.to_string(),
            state: State::OutOfDate {
                version: Some("1.8.0".to_string()),
            },
            last_report_at: Some("2026-12-10T09:00:00Z".to_string()),
            use_read: None,
        }
    }

    pub(crate) fn grid_of(environments: &[EnvironmentAt]) -> grid::Grid {
        let config = Config::parse(CONFIG).unwrap();
        let scope = Scope {
            kind: "pipeline",
            id: "shop".to_string(),
            display_name: "Shop".to_string(),
            description: None,
            ordered: true,
        };
        derive::grid(&config, config.strategy(None), scope, environments, String::new())
    }

    pub(crate) fn stable(version: &str) -> Value {
        json!({ "state": "stable", "version": version, "finishedVersion": version })
    }

    /// One change as it is said, having been held to the released schema as
    /// the only change in an answer.
    fn held(change: Change) -> Value {
        let answer = Changes {
            api_version: CHANGES_API_VERSION,
            from: "2026-12-10T06:00:00Z".to_string(),
            to: "2026-12-10T10:00:00Z".to_string(),
            scope: grid_of(&[out_of_date("run-shop-test"), out_of_date("run-shop-prod")]).scope,
            strategy: "default".to_string(),
            next: None,
            changes: vec![change],
        };
        let said = serde_json::to_value(&answer).unwrap();
        crate::schema::released::check_against("changes", &said).unwrap();
        said["changes"][0].clone()
    }

    #[test]
    fn the_moments_are_where_a_stretch_begins_or_an_environment_falls_silent() {
        let test = Stretches {
            environment: "run-shop-test".to_string(),
            quiet_after_seconds: 120,
            spans: vec![
                // In force when the window opens: its beginning is before it.
                (time("2026-12-10T08:00:00Z"), time("2026-12-10T09:10:00Z")),
                // A change a minute on: heard in time, so never silent.
                (time("2026-12-10T09:11:00Z"), time("2026-12-10T09:20:00Z")),
                // Then nothing for half an hour.
                (time("2026-12-10T09:50:00Z"), time("2026-12-10T09:59:30Z")),
            ],
        };
        let prod = Stretches {
            environment: "run-shop-prod".to_string(),
            quiet_after_seconds: 120,
            spans: vec![(time("2026-12-10T09:11:00Z"), time("2026-12-10T09:30:00Z"))],
        };
        let found = moments(&[test, prod], time("2026-12-10T09:00:00Z"), time("2026-12-10T10:00:00Z"));
        let listed: Vec<(String, Vec<&str>)> = found
            .iter()
            .map(|(at, environments)| {
                (
                    at.strftime("%H:%M:%S").to_string(),
                    environments.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            listed,
            vec![
                // Both changed at the same moment: one change, of two.
                ("09:11:00".to_string(), vec!["run-shop-prod", "run-shop-test"]),
                // Test's last report stops counting.
                ("09:22:01".to_string(), vec!["run-shop-test"]),
                ("09:32:01".to_string(), vec!["run-shop-prod"]),
                ("09:50:00".to_string(), vec!["run-shop-test"]),
                // Its last report is still counting when the window ends.
            ]
        );
    }

    #[test]
    fn a_restart_changes_the_workloads_cell_and_its_products() {
        let before = grid_of(&[
            reporting("run-shop-test", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 3)], vec![], stable("1.8.0")),
            reporting("run-shop-prod", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 0)], vec![], stable("1.8.0")),
        ]);
        let after = grid_of(&[
            reporting("run-shop-test", "1.8.0", "1.4.3", vec![web("2.3.1", 1, 4)], vec![], stable("1.8.0")),
            reporting("run-shop-prod", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 0)], vec![], stable("1.8.0")),
        ]);
        let change = between(&before, &after, "2026-12-10T08:52:00Z".to_string());
        let said = held(change);
        assert_eq!(said["at"], "2026-12-10T08:52:00Z");
        // Nothing about either environment as a whole changed.
        assert!(said.get("environments").is_none());
        // Only test's cells are there: prod's did not change.
        let unit = &said["units"][0];
        assert_eq!(unit["name"], "shop");
        assert_eq!(unit["fullName"], "shop-product");
        assert_eq!(unit["cells"].as_object().unwrap().keys().collect::<Vec<_>>(), vec!["run-shop-test"]);
        assert_eq!(
            unit["workloads"][0]["cells"]["run-shop-test"],
            json!({
                "status": { "from": "unsettled", "to": "down" },
                "replicas": { "from": { "desired": 2, "ready": 2 }, "to": { "desired": 2, "ready": 1 } },
                "restarts": { "from": 3, "to": 4 }
            })
        );
        assert_eq!(unit["workloads"][0]["id"], before.units[0].workloads[0].id.as_str());
    }

    #[test]
    fn a_version_arriving_in_one_environment_is_an_upgrade_waiting_in_the_next() {
        let prod = || reporting("run-shop-prod", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 0)], vec![], stable("1.8.0"));
        let before = grid_of(&[
            reporting("run-shop-test", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 0)], vec![], stable("1.8.0")),
            prod(),
        ]);
        let after = grid_of(&[
            reporting("run-shop-test", "1.8.1", "1.4.4", vec![web("2.3.2", 2, 0)], vec![], stable("1.8.1")),
            prod(),
        ]);
        let change = between(&before, &after, "2026-12-10T06:16:35Z".to_string());
        let said = held(change);
        assert_eq!(
            said["environments"],
            json!([{
                "environment": "run-shop-test",
                "version": { "from": "1.8.0", "to": "1.8.1" },
                "deploy": {
                    "from": { "state": "stable", "version": "1.8.0", "finishedVersion": "1.8.0" },
                    "to": { "state": "stable", "version": "1.8.1", "finishedVersion": "1.8.1" }
                }
            }])
        );
        let unit = &said["units"][0];
        assert_eq!(unit["cells"]["run-shop-test"], json!({ "version": { "from": "1.4.3", "to": "1.4.4" } }));
        // Prod reported nothing new, and its cells changed all the same.
        assert_eq!(
            unit["cells"]["run-shop-prod"],
            json!({ "status": { "from": "healthy", "to": "upgrade-available" } })
        );
        assert_eq!(
            unit["workloads"][0]["cells"]["run-shop-prod"],
            json!({ "status": { "from": "healthy", "to": "upgrade-available" } })
        );
    }

    #[test]
    fn what_appears_has_no_from_and_a_silent_environments_cells_are_not_listed() {
        let orphan = json!({ "kind": "Pod", "name": "debug-shell", "found": true,
            "pods": [{ "name": "debug-shell", "phase": "Running", "ready": true, "restarts": 0 }] });
        let test = |orphans: Vec<Value>| reporting("run-shop-test", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 0)], orphans, stable("1.8.0"));
        let prod = || reporting("run-shop-prod", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 0)], vec![], stable("1.8.0"));

        // A pod started by hand: the orphan set and its cell were not there.
        let change = between(
            &grid_of(&[test(vec![]), prod()]),
            &grid_of(&[test(vec![orphan]), prod()]),
            "2026-12-10T07:42:02Z".to_string(),
        );
        let said = held(change);
        let orphans = &said["units"][0];
        assert_eq!(orphans["kind"], "orphan-set");
        assert_eq!(
            orphans["cells"]["run-shop-test"],
            json!({ "status": { "to": "orphan" }, "workloads": { "to": { "total": 1, "healthy": 0 } } })
        );
        assert_eq!(
            orphans["workloads"][0]["cells"]["run-shop-test"],
            json!({ "status": { "to": "orphan" }, "restarts": { "to": 0 } })
        );

        // Prod falls silent: its state says so, and none of its cells do.
        let change = between(
            &grid_of(&[test(vec![]), prod()]),
            &grid_of(&[test(vec![]), out_of_date("run-shop-prod")]),
            "2026-12-10T08:19:48Z".to_string(),
        );
        let said = held(change);
        assert_eq!(said["environments"][0]["environment"], "run-shop-prod");
        assert_eq!(said["environments"][0]["state"], json!({ "from": "reporting", "to": "out-of-date" }));
        assert!(said.get("units").is_none(), "{said}");
    }

    #[test]
    fn a_change_below_what_is_carried_lists_nothing() {
        let grid = || {
            grid_of(&[
                reporting("run-shop-test", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 0)], vec![], stable("1.8.0")),
                reporting("run-shop-prod", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 0)], vec![], stable("1.8.0")),
            ])
        };
        let change = between(&grid(), &grid(), "2026-12-10T09:05:00Z".to_string());
        assert_eq!(held(change), json!({ "at": "2026-12-10T09:05:00Z" }));
    }
}
