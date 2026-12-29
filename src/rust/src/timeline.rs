//! The shape of one tab over a window: the answer spec-dashboard-kaptain-api's
//! timeline schema lays out, and how it is worked out.
//!
//! It is gathered from the same walk through a window that changes come
//! from: the grid at its start, then the grid at each moment it changes.
//! From each grid a point is taken, kept only if it differs from the one
//! before, and from each pair of grids whatever they show of a deploy.

use crate::config::Config;
use crate::grid;
use crate::store::format_time;
use jiff::Timestamp;
use serde::Serialize;
use std::collections::BTreeMap;

pub const TIMELINE_API_VERSION: &str = "kaptain.org/dashboard-timeline/1.4";

/// The most moments one answer walks through. A window with more says
/// where it stopped, and is carried on from there.
pub const MOST_MOMENTS: usize = 500;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timeline {
    pub api_version: &'static str,
    pub from: String,
    pub to: String,
    pub scope: grid::Scope,
    pub strategy: grid::Strategy,
    pub environments: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    pub points: Vec<Point>,
    pub deploys: Vec<Deploy>,
}

/// How a tab stood from one moment until the next point's.
#[derive(Serialize, Debug, PartialEq)]
pub struct Point {
    pub at: String,
    pub reporting: usize,
    pub pods: usize,
    pub priority: Priority,
    pub bands: BTreeMap<String, usize>,
}

/// A tab's score, three ways, over its units.
#[derive(Serialize, Debug, PartialEq)]
pub struct Priority {
    pub highest: f64,
    pub sum: f64,
    pub rows: usize,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Deploy {
    pub environment: String,
    pub at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<Versions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

/// The version an environment had before a deploy, and the one deployed.
#[derive(Serialize, Debug, PartialEq)]
pub struct Versions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

fn versions(from: Option<String>, to: Option<String>) -> Option<Versions> {
    (from.is_some() || to.is_some()).then_some(Versions { from, to })
}

/// One grid's worth of a tab: how many of its environments report, how many
/// pods it holds, and how it scores.
///
/// Bands are counted over unit cells by each cell's main status, and only
/// the bands the rule scores: a healthy cell falls in none of them.
fn point_of(config: &Config, grid: &grid::Grid, at: Timestamp) -> Point {
    let pods = grid
        .units
        .iter()
        .flat_map(|unit| unit.workloads.iter())
        .flat_map(|workload| workload.cells.values())
        .map(|cell| cell.pods.len())
        .sum();
    let mut bands: BTreeMap<String, usize> = BTreeMap::new();
    for cell in grid.units.iter().flat_map(|unit| unit.cells.values()) {
        let Some(band) = config.scoring.statuses.get(cell.status) else {
            continue;
        };
        if grid.strategy.bands.iter().any(|scored| &scored.id == band) {
            *bands.entry(band.clone()).or_default() += 1;
        }
    }
    Point {
        at: format_time(at),
        reporting: grid.columns.iter().filter(|column| column.state == "reporting").count(),
        pods,
        priority: Priority {
            highest: grid.units.iter().map(|unit| unit.priority).fold(0.0, f64::max),
            // Folded from nought: a sum of no numbers is written as minus nought.
            sum: grid.units.iter().map(|unit| unit.priority).fold(0.0, |sum, priority| sum + priority),
            rows: grid.units.iter().filter(|unit| unit.priority > 0.0).count(),
        },
        bands,
    }
}

/// What is gathered while a window is walked through.
pub struct Gathered {
    from: Timestamp,
    to: Timestamp,
    pub points: Vec<Point>,
    pub deploys: Vec<Deploy>,
    /// For each environment with a deploy under way that began in the
    /// window: where in `deploys` it is, to be finished there.
    under_way: BTreeMap<String, usize>,
}

impl Gathered {
    pub fn over(from: Timestamp, to: Timestamp) -> Gathered {
        Gathered {
            from,
            to,
            points: Vec::new(),
            deploys: Vec::new(),
            under_way: BTreeMap::new(),
        }
    }

    /// Take in the grid at one moment, with the one before it. There is no
    /// grid before the one at the window's start.
    pub fn take(&mut self, config: &Config, before: Option<&grid::Grid>, after: &grid::Grid, at: Timestamp) {
        let point = point_of(config, after, at);
        let same = self.points.last().is_some_and(|last| {
            last.reporting == point.reporting && last.pods == point.pods && last.priority == point.priority && last.bands == point.bands
        });
        if !same {
            self.points.push(point);
        }
        if let Some(before) = before {
            self.deploys_between(before, after, at);
        }
    }

    /// Whether a deploy's own record of a moment falls in the window.
    fn within(&self, moment: &Option<String>) -> bool {
        moment
            .as_deref()
            .and_then(|text| text.parse::<Timestamp>().ok())
            .is_some_and(|moment| moment > self.from && moment <= self.to)
    }

    /// What two grids, one moment apart, show of a deploy in each
    /// environment: one beginning, one ending, or both at once where a
    /// deploy began and ended between two reports.
    fn deploys_between(&mut self, before: &grid::Grid, after: &grid::Grid, at: Timestamp) {
        for column in &after.columns {
            // Only an environment that is reporting says anything of deploys.
            if column.state != "reporting" {
                continue;
            }
            let name = &column.environment;
            let earlier = before
                .columns
                .iter()
                .find(|earlier| &earlier.environment == name)
                .filter(|earlier| earlier.state == "reporting");

            let Some(deploy) = &column.deploy else {
                // No record of its own. A deploy is known only by the
                // environment's version having changed.
                if let Some(earlier) = earlier
                    && earlier.version != column.version
                {
                    self.deploys.push(Deploy {
                        environment: name.clone(),
                        at: format_time(at),
                        state: None,
                        version: versions(earlier.version.clone(), column.version.clone()),
                        started_at: None,
                        finished_at: None,
                    });
                }
                continue;
            };
            let was = earlier.and_then(|earlier| earlier.deploy.as_ref());
            if was == Some(deploy) {
                continue;
            }
            // First heard from in this window, or heard again: its record
            // may be of a deploy long past. It counts only if it says the
            // deploy began or ended inside the window.
            if earlier.is_none() && !(self.within(&deploy.started_at) || self.within(&deploy.finished_at)) {
                continue;
            }

            let deploying = deploy.state.as_deref() == Some("deploying");
            let same_deploy = |version: &Option<String>, started_at: &Option<String>| {
                version == &deploy.version && started_at == &deploy.started_at
            };

            // One that began in the window and is already listed: this is
            // more of it, or its end.
            if let Some(&place) = self.under_way.get(name) {
                let listed = &mut self.deploys[place];
                if same_deploy(&listed.version.as_ref().and_then(|versions| versions.to.clone()), &listed.started_at) {
                    listed.state = deploy.state.clone();
                    listed.finished_at = deploy.finished_at.clone();
                    if !deploying {
                        self.under_way.remove(name);
                    }
                    continue;
                }
                self.under_way.remove(name);
            }
            // Further on in one that began before the window: nothing new.
            if deploying && was.is_some_and(|was| was.state == deploy.state && same_deploy(&was.version, &was.started_at)) {
                continue;
            }

            self.deploys.push(Deploy {
                environment: name.clone(),
                at: format_time(at),
                state: deploy.state.clone(),
                version: versions(
                    earlier.and_then(|earlier| earlier.version.clone()),
                    deploy.version.clone().or_else(|| deploy.finished_version.clone()),
                ),
                started_at: deploy.started_at.clone(),
                finished_at: deploy.finished_at.clone(),
            });
            if deploying {
                self.under_way.insert(name.clone(), self.deploys.len() - 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::tests::{CONFIG, grid_of, out_of_date, reporting, stable, time, web};
    use serde_json::{Value, json};

    fn config() -> Config {
        Config::parse(CONFIG).unwrap()
    }

    fn deploying(version: &str, started_at: &str) -> Value {
        json!({ "state": "deploying", "version": version, "startedAt": started_at })
    }

    fn finished(version: &str, started_at: &str, finished_at: &str) -> Value {
        json!({ "state": "stable", "version": version, "startedAt": started_at,
                "finishedVersion": version, "finishedAt": finished_at })
    }

    /// Hold what was gathered to the released schema, as the answer it
    /// would be given in with the last grid walked.
    fn held(gathered: Gathered, last: grid::Grid) {
        let answer = Timeline {
            api_version: TIMELINE_API_VERSION,
            from: format_time(gathered.from),
            to: format_time(gathered.to),
            scope: last.scope,
            strategy: last.strategy,
            environments: last.columns.iter().map(|column| column.environment.clone()).collect(),
            next: None,
            points: gathered.points,
            deploys: gathered.deploys,
        };
        crate::schema::released::check_against("timeline", &serde_json::to_value(&answer).unwrap()).unwrap();
    }

    #[test]
    fn a_point_is_kept_only_where_something_in_it_differs() {
        let config = config();
        let prod = || reporting("run-shop-prod", "1.8.0", "1.4.2", vec![web("2.3.0", 2, 0)], vec![], stable("1.8.0"));
        let test = |restarts: i64| reporting("run-shop-test", "1.8.0", "1.4.3", vec![web("2.3.1", 2, restarts)], vec![], stable("1.8.0"));
        let mut gathered = Gathered::over(time("2026-12-10T06:00:00Z"), time("2026-12-10T10:00:00Z"));

        // The window opens: prod a version behind test, nothing else amiss.
        let opened = grid_of(&[test(0), prod()]);
        gathered.take(&config, None, &opened, time("2026-12-10T06:00:00Z"));
        // A pod is replaced by another like it: the grid differs, and
        // nothing here does.
        let replaced = grid_of(&[test(0), prod()]);
        gathered.take(&config, Some(&opened), &replaced, time("2026-12-10T07:00:00Z"));
        // A restart in test.
        let restarted = grid_of(&[test(1), prod()]);
        gathered.take(&config, Some(&replaced), &restarted, time("2026-12-10T08:52:00Z"));
        // Prod falls silent: its pods and its score go with it.
        let silent = grid_of(&[test(1), out_of_date("run-shop-prod")]);
        gathered.take(&config, Some(&restarted), &silent, time("2026-12-10T09:20:00Z"));

        let said = serde_json::to_value(&gathered.points).unwrap();
        // Two columns weigh 1 and 2, so each band weighs ten times the one
        // below: changed 10, out of sequence 100, dodgy 1000.
        assert_eq!(
            said,
            json!([
                { "at": "2026-12-10T06:00:00Z", "reporting": 2, "pods": 4,
                  "priority": { "highest": 20.0, "sum": 20.0, "rows": 1 }, "bands": { "changed": 1 } },
                { "at": "2026-12-10T08:52:00Z", "reporting": 2, "pods": 4,
                  "priority": { "highest": 1020.0, "sum": 1020.0, "rows": 1 }, "bands": { "changed": 1, "dodgy": 1 } },
                { "at": "2026-12-10T09:20:00Z", "reporting": 1, "pods": 2,
                  "priority": { "highest": 1000.0, "sum": 1000.0, "rows": 1 }, "bands": { "dodgy": 1 } }
            ])
        );
        assert!(gathered.deploys.is_empty());
        held(gathered, silent);
    }

    #[test]
    fn a_deploy_is_listed_once_from_its_beginning_to_its_end() {
        let config = config();
        let prod = || reporting("run-shop-prod", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 0)], vec![], stable("1.8.0"));
        let test = |version: &str, deploy: Value| reporting("run-shop-test", version, "1.4.3", vec![web("2.3.1", 2, 0)], vec![], deploy);
        let mut gathered = Gathered::over(time("2026-12-10T06:00:00Z"), time("2026-12-10T10:00:00Z"));

        let opened = grid_of(&[test("1.8.0", stable("1.8.0")), prod()]);
        gathered.take(&config, None, &opened, time("2026-12-10T06:00:00Z"));
        let begun = grid_of(&[test("1.8.0", deploying("1.8.1", "2026-12-10T06:10:00Z")), prod()]);
        gathered.take(&config, Some(&opened), &begun, time("2026-12-10T06:10:02Z"));
        let ended = grid_of(&[
            test("1.8.1", finished("1.8.1", "2026-12-10T06:10:00Z", "2026-12-10T06:16:31Z")),
            prod(),
        ]);
        gathered.take(&config, Some(&begun), &ended, time("2026-12-10T06:16:35Z"));

        assert_eq!(
            serde_json::to_value(&gathered.deploys).unwrap(),
            json!([{
                "environment": "run-shop-test",
                "at": "2026-12-10T06:10:02Z",
                "state": "stable",
                "version": { "from": "1.8.0", "to": "1.8.1" },
                "startedAt": "2026-12-10T06:10:00Z",
                "finishedAt": "2026-12-10T06:16:31Z"
            }])
        );
        held(gathered, ended);
    }

    #[test]
    fn deploys_that_began_before_the_window_or_between_two_reports_are_listed_at_their_end() {
        let config = config();
        let prod = |version: &str, deploy: Value| reporting("run-shop-prod", version, "1.4.3", vec![web("2.3.1", 2, 0)], vec![], deploy);
        let test = |version: &str, deploy: Value| reporting("run-shop-test", version, "1.4.3", vec![web("2.3.1", 2, 0)], vec![], deploy);
        let mut gathered = Gathered::over(time("2026-12-10T06:00:00Z"), time("2026-12-10T10:00:00Z"));

        // Test is part way through a deploy when the window opens.
        let opened = grid_of(&[
            test("1.8.0", deploying("1.8.1", "2026-12-10T05:58:00Z")),
            prod("1.8.0", stable("1.8.0")),
        ]);
        gathered.take(&config, None, &opened, time("2026-12-10T06:00:00Z"));
        // It ends. In the same minute prod has begun and ended one of its own.
        let ended = grid_of(&[
            test("1.8.1", finished("1.8.1", "2026-12-10T05:58:00Z", "2026-12-10T06:03:10Z")),
            prod("1.8.1", finished("1.8.1", "2026-12-10T06:02:40Z", "2026-12-10T06:02:55Z")),
        ]);
        gathered.take(&config, Some(&opened), &ended, time("2026-12-10T06:03:12Z"));

        let listed: Vec<(&str, &str, Option<&str>, Option<&str>)> = gathered
            .deploys
            .iter()
            .map(|deploy| {
                (
                    deploy.environment.as_str(),
                    deploy.at.as_str(),
                    deploy.started_at.as_deref(),
                    deploy.finished_at.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            listed,
            vec![
                ("run-shop-test", "2026-12-10T06:03:12Z", Some("2026-12-10T05:58:00Z"), Some("2026-12-10T06:03:10Z")),
                ("run-shop-prod", "2026-12-10T06:03:12Z", Some("2026-12-10T06:02:40Z"), Some("2026-12-10T06:02:55Z")),
            ]
        );
        held(gathered, ended);
    }

    #[test]
    fn an_environment_heard_again_lists_a_deploy_only_if_it_was_in_the_window() {
        let config = config();
        let test = || reporting("run-shop-test", "1.8.0", "1.4.3", vec![web("2.3.1", 2, 0)], vec![], stable("1.8.0"));
        let back = |deploy: Value| reporting("run-shop-prod", "1.8.1", "1.4.3", vec![web("2.3.1", 2, 0)], vec![], deploy);
        let silent = || grid_of(&[test(), out_of_date("run-shop-prod")]);

        // Its record is of a deploy the day before: not this window's.
        let mut gathered = Gathered::over(time("2026-12-10T06:00:00Z"), time("2026-12-10T10:00:00Z"));
        let heard = grid_of(&[test(), back(finished("1.8.1", "2026-12-09T14:00:00Z", "2026-12-09T14:05:00Z"))]);
        gathered.take(&config, Some(&silent()), &heard, time("2026-12-10T07:00:00Z"));
        assert!(gathered.deploys.is_empty());

        // Its record is of one that ended while it was silent, in the window.
        let mut gathered = Gathered::over(time("2026-12-10T06:00:00Z"), time("2026-12-10T10:00:00Z"));
        let heard = grid_of(&[test(), back(finished("1.8.1", "2026-12-10T06:40:00Z", "2026-12-10T06:45:00Z"))]);
        gathered.take(&config, Some(&silent()), &heard, time("2026-12-10T07:00:00Z"));
        assert_eq!(gathered.deploys.len(), 1);
        assert_eq!(gathered.deploys[0].finished_at.as_deref(), Some("2026-12-10T06:45:00Z"));
        // Nothing is known of what it had before.
        assert_eq!(gathered.deploys[0].version, versions(None, Some("1.8.1".to_string())));
        held(gathered, heard);
    }
}
