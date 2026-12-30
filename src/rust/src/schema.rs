//! The schemas of spec-dashboard-kaptain-api for what the api is given: its
//! own config, and each report an agent pushes. Both are held to them before
//! anything else is done with them.
//!
//! The schemas are files in the image, config.json and report.json, put there
//! by the build from the release in src/schemas/dashboard-kaptain-api. What
//! the api answers with has schemas too, the grid's and the overview's. They
//! are not in the image: the api's answers are checked against them when it
//! is tested, not each time it gives one.

use anyhow::{Context, Result, anyhow, bail};
use jsonschema::Validator;
use serde_json::Value;
use std::path::Path;

/// How many of a document's faults are said. The first is often the cause of
/// the rest.
const FAULTS_SAID: usize = 5;

/// A fault names what it found, which can be a whole report. This much of it
/// is said.
const LONGEST_FAULT: usize = 300;

pub struct Schemas {
    config: Validator,
    report: Validator,
}

impl Schemas {
    /// Read both schemas from the folder the image keeps them in. One that
    /// is missing or cannot be used stops the api: it would otherwise take
    /// in whatever it was given.
    pub fn load(dir: &Path) -> Result<Schemas> {
        Ok(Schemas {
            config: read(&dir.join("config.json"))?,
            report: read(&dir.join("report.json"))?,
        })
    }

    pub fn check_config(&self, document: &Value) -> Result<()> {
        check(&self.config, "the config", document)
    }

    pub fn check_report(&self, document: &Value) -> Result<()> {
        check(&self.report, "the report", document)
    }
}

fn read(path: &Path) -> Result<Validator> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("could not read the schema at {}", path.display()))?;
    compile(&text).with_context(|| format!("the schema at {} cannot be used", path.display()))
}

fn compile(text: &str) -> Result<Validator> {
    let schema: Value = serde_json::from_str(text).context("it is not JSON")?;
    jsonschema::validator_for(&schema).map_err(|error| anyhow!("{error}"))
}

fn check(validator: &Validator, what: &str, document: &Value) -> Result<()> {
    let mut faults: Vec<String> = Vec::new();
    let mut more = false;
    for error in validator.iter_errors(document) {
        if faults.len() == FAULTS_SAID {
            more = true;
            break;
        }
        let said: String = error.to_string().chars().take(LONGEST_FAULT).collect();
        let at = error.instance_path().to_string();
        faults.push(if at.is_empty() { said } else { format!("{said} (at {at})") });
    }
    if faults.is_empty() {
        return Ok(());
    }
    bail!(
        "{what} is not as its schema has it: {}{}",
        faults.join("; "),
        if more { "; and more" } else { "" }
    )
}

/// The released schemas as the repository holds them, for tests. They are
/// beside the Rust source, not in it, so a test finds them from where cargo
/// runs it: the folder holding Cargo.toml.
#[cfg(test)]
pub mod released {
    use super::*;

    const DIR: &str = "../schemas/dashboard-kaptain-api";

    fn validator(document: &str) -> Validator {
        let version = std::fs::read_to_string(format!("{DIR}/version"))
            .expect("the schema version file is beside the Rust source")
            .trim()
            .to_string();
        let path = format!("{DIR}/spec-dashboard-kaptain-api-{document}-{version}.json");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("could not read {path}: {error}"));
        compile(&text).unwrap_or_else(|error| panic!("{path} cannot be used: {error:#}"))
    }

    /// Hold a document to the released schema of that name: config, report,
    /// grid, overview, changes, timeline or use.
    pub fn check_against(document: &str, value: &Value) -> Result<()> {
        check(&validator(document), document, value)
    }
}

#[cfg(test)]
mod tests {
    use super::released::check_against;
    use serde_json::{Value, json};

    fn config() -> Value {
        serde_saphyr::from_str(
            r#"
apiVersion: kaptain.org/dashboard-config/1.5
environments:
  run-shop-test: { cluster: cluster-b, clusterParent: test-parent, displayName: Test }
pipelines:
  - id: shop
    environments: [run-shop-test]
scoring:
  statuses:
    not-reachable: dodgy
  strategies:
    - id: mine
      default: true
      bands: [changed, dodgy, broken]
      positionWeights: doubling
"#,
        )
        .unwrap()
    }

    fn report() -> Value {
        json!({
            "apiVersion": "kaptain.org/dashboard-report/1.4",
            "environment": { "name": "run-shop-test", "kind": "environment", "version": "1.8.0" },
            "agent": { "version": "1.2", "samplePeriodSeconds": 60, "retentionDays": 21 },
            "observedAt": "2026-12-10T09:30:00Z",
            "units": []
        })
    }

    #[test]
    fn every_released_schema_can_be_used() {
        for document in ["config", "report", "grid", "overview", "history", "changes", "timeline", "use"] {
            // An empty object is refused by each, which shows it was read.
            assert!(check_against(document, &json!({})).is_err(), "{document}");
        }
    }

    #[test]
    fn how_far_history_goes_is_in_an_overview_of_now_and_a_document_of_its_own() {
        use crate::grid;
        let span = || grid::History {
            earliest: Some("2026-11-19T00:00:00Z".to_string()),
            latest: "2026-12-10T09:30:20Z".to_string(),
        };
        let overview = |history: Option<grid::History>| {
            serde_json::to_value(grid::Overview {
                api_version: grid::OVERVIEW_API_VERSION,
                at: "2026-12-10T09:30:20Z".to_string(),
                history,
                strategy: "default".to_string(),
                strategies: vec![grid::OverviewStrategy {
                    id: "default".to_string(),
                    display_name: "Default".to_string(),
                    description: None,
                    default: Some(true),
                }],
                statuses: vec![],
                environments: vec![],
                pipelines: vec![],
            })
            .unwrap()
        };

        // Of now: it says how far history goes.
        let now = overview(Some(span()));
        assert_eq!(now["history"]["earliest"], "2026-11-19T00:00:00Z");
        check_against("overview", &now).unwrap();
        // Of a moment the caller named: it does not, and is still an overview.
        let then = overview(None);
        assert!(then.get("history").is_none());
        check_against("overview", &then).unwrap();

        // Asked for by itself, with and without anything having reported.
        let whole = serde_json::to_value(grid::HistoryAnswer {
            api_version: grid::HISTORY_API_VERSION,
            history: span(),
        })
        .unwrap();
        assert_eq!(
            whole,
            json!({
                "apiVersion": "kaptain.org/dashboard-history/1.5",
                "earliest": "2026-11-19T00:00:00Z",
                "latest": "2026-12-10T09:30:20Z"
            })
        );
        check_against("history", &whole).unwrap();
        let empty = serde_json::to_value(grid::HistoryAnswer {
            api_version: grid::HISTORY_API_VERSION,
            history: grid::History {
                earliest: None,
                latest: "2026-12-10T09:30:20Z".to_string(),
            },
        })
        .unwrap();
        assert!(empty.get("earliest").is_none());
        check_against("history", &empty).unwrap();
    }

    #[test]
    fn a_config_is_held_to_its_schema() {
        check_against("config", &config()).unwrap();

        // Scoring can be left out whole, and so can either part of it.
        let mut unscored = config();
        unscored.as_object_mut().unwrap().remove("scoring");
        check_against("config", &unscored).unwrap();
        let mut statuses_only = config();
        statuses_only["scoring"].as_object_mut().unwrap().remove("strategies");
        check_against("config", &statuses_only).unwrap();

        // A key the schema does not have is most likely a slip in typing, and
        // would otherwise be passed over without a word.
        let mut slip = config();
        slip["environments"]["run-shop-test"]["clusterparent"] = json!("test-parent");
        let said = check_against("config", &slip).err().unwrap().to_string();
        assert!(said.contains("clusterparent"), "{said}");
        assert!(said.contains("/environments/run-shop-test"), "{said}");

        let mut bare = config();
        bare.as_object_mut().unwrap().remove("pipelines");
        let said = check_against("config", &bare).err().unwrap().to_string();
        assert!(said.contains("pipelines"), "{said}");
    }

    #[test]
    fn a_report_is_held_to_its_schema() {
        check_against("report", &report()).unwrap();

        let mut unknown = report();
        unknown["somethingElse"] = json!(true);
        let said = check_against("report", &unknown).err().unwrap().to_string();
        assert!(said.contains("somethingElse"), "{said}");

        let mut untimed = report();
        untimed["observedAt"] = json!("yesterday");
        let said = check_against("report", &untimed).err().unwrap().to_string();
        assert!(said.contains("/observedAt"), "{said}");
    }

    #[test]
    fn only_the_first_few_faults_are_said() {
        // Many units, each wrong in the same way.
        let mut many = report();
        many["units"] = Value::Array((0..20).map(|_| json!({ "kind": "nothing-known" })).collect());
        let said = check_against("report", &many).err().unwrap().to_string();
        assert!(said.ends_with("; and more"), "{said}");
    }
}
