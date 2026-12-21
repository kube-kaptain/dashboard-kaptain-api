//! The api's central config: the environments expected to report, the
//! pipelines they form, and how priority is worked out. It is the document
//! spec-dashboard-kaptain-api's config schema describes, read from a mounted
//! file, and checked for what a schema cannot say.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Every status a cell can have, worst first. The api derives them, so they
/// are fixed here. Where two of one band hold for a cell it shows the one
/// that comes first in this list.
pub const STATUSES: [&str; 8] = [
    "orphan",
    "missing",
    "down",
    "not-reachable",
    "unsettled",
    "environment-skipped",
    "upgrade-available",
    "healthy",
];

/// The tab the api supplies for environments no pipeline lists.
pub const UNASSIGNED: &str = "unassigned";

/// The one version of the config this api reads. A config that says any
/// other is refused, and the api does not start.
pub const CONFIG_API_VERSION: &str = "kaptain.org/dashboard-config/1.3";

/// The scoring the api uses where a config gives none. A config's own
/// statuses are laid over these, and its own strategies take the place of
/// these.
const BUILT_IN_SCORING: &str = r#"
statuses:
  orphan: broken
  missing: broken
  down: broken
  not-reachable: broken
  unsettled: dodgy
  environment-skipped: out-of-sequence
  upgrade-available: changed
  healthy: none
strategies:
  - id: default
    displayName: Default
    description: Broken, then dodgy, then out of sequence, then changed.
    default: true
    bands: [changed, out-of-sequence, dodgy, broken]
    positionWeights: doubling
  - id: out-of-sequence-higher
    displayName: Out of sequence above dodgy
    description: Broken, then out of sequence, then dodgy, then changed.
    bands: [changed, dodgy, out-of-sequence, broken]
    positionWeights: doubling
"#;

/// Nothing in the config is secret, so it is served back to a reader as it
/// stands. What lets an agent in is kept apart, in the api's Secret.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub api_version: String,
    /// In the order the file lists them, which is the order they are shown
    /// in, and the order they are served back in.
    #[serde(deserialize_with = "ordered_environments", serialize_with = "as_a_mapping")]
    pub environments: Vec<(String, Environment)>,
    pub pipelines: Vec<Pipeline>,
    #[serde(default)]
    pub reporting: Reporting,
    /// The scoring in force: what the file gives, over what the api has of
    /// its own. So it is whole whatever the file left out, and it is what is
    /// served back.
    #[serde(default)]
    pub scoring: Scoring,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub cluster: String,
    /// What the cluster is within: an account, a project, a subscription.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cluster_parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pipeline {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub environments: Vec<String>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reporting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_of_date_after_periods: Option<u64>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scoring {
    /// Status to band
    #[serde(default)]
    pub statuses: BTreeMap<String, String>,
    #[serde(default)]
    pub strategies: Vec<Strategy>,
}

impl Scoring {
    fn built_in() -> Scoring {
        serde_saphyr::from_str(BUILT_IN_SCORING).expect("the api's own scoring is well formed")
    }

    /// What is in force where this is what a config gave: its statuses laid
    /// over the api's own, so one not named keeps its band, and its
    /// strategies in place of the api's own, if it gave any.
    fn in_force(self) -> Scoring {
        let mut scoring = Scoring::built_in();
        scoring.statuses.extend(self.statuses);
        if !self.strategies.is_empty() {
            scoring.strategies = self.strategies;
        }
        scoring
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Strategy {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<bool>,
    /// The bands that score, least severe first
    pub bands: Vec<String>,
    pub position_weights: String,
}

/// A YAML mapping read as a list, keeping the order it was written in.
fn ordered_environments<'de, D>(deserializer: D) -> Result<Vec<(String, Environment)>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct Ordered;
    impl<'de> serde::de::Visitor<'de> for Ordered {
        type Value = Vec<(String, Environment)>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("a mapping of environment name to its settings")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut entries = Vec::new();
            while let Some(entry) = map.next_entry::<String, Environment>()? {
                entries.push(entry);
            }
            Ok(entries)
        }
    }
    deserializer.deserialize_map(Ordered)
}

/// The list written back out as the mapping it was read from, in its order.
fn as_a_mapping<S>(environments: &[(String, Environment)], serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.collect_map(environments.iter().map(|(name, environment)| (name, environment)))
}

impl Config {
    pub fn parse(text: &str) -> Result<Config> {
        let mut config: Config =
            serde_saphyr::from_str(text).context("the config is not in the form the schema gives")?;
        config.scoring = config.scoring.in_force();
        config.check()?;
        Ok(config)
    }

    /// The rules a schema cannot state. Those for scoring are held to the
    /// scoring in force, not to what the file gave.
    fn check(&self) -> Result<()> {
        if self.api_version != CONFIG_API_VERSION {
            bail!(
                "the config says it is {}, and this api reads only {CONFIG_API_VERSION}",
                self.api_version
            );
        }
        if self.environments.is_empty() {
            bail!("the config lists no environments");
        }
        let mut names = BTreeSet::new();
        let mut shown = BTreeMap::new();
        for (name, environment) in &self.environments {
            if !name.starts_with("run-") {
                bail!("environment names start with run-, and this one does not: {name}");
            }
            if !names.insert(name.as_str()) {
                bail!("environment {name} is listed twice");
            }
            if environment.cluster_parent.as_deref() == Some("") {
                bail!("the clusterParent of {name} is empty: give it a value or leave it out");
            }
            let display = environment.display_name.as_deref().unwrap_or(name);
            if let Some(other) = shown.insert(display, name) {
                bail!("two environments share the display name \"{display}\": {other} and {name}");
            }
        }

        let mut ids = BTreeSet::new();
        for pipeline in &self.pipelines {
            if pipeline.id == UNASSIGNED {
                bail!("the pipeline id \"{UNASSIGNED}\" is kept for the tab the api supplies");
            }
            if !ids.insert(pipeline.id.as_str()) {
                bail!("two pipelines share the id {}", pipeline.id);
            }
            if pipeline.environments.is_empty() {
                bail!("pipeline {} lists no environments", pipeline.id);
            }
            for name in &pipeline.environments {
                if !names.contains(name.as_str()) {
                    bail!("pipeline {} names an environment that is not listed: {name}", pipeline.id);
                }
            }
        }

        for status in STATUSES {
            if !self.scoring.statuses.contains_key(status) {
                bail!("scoring.statuses gives no band for {status}");
            }
        }
        for status in self.scoring.statuses.keys() {
            if !STATUSES.contains(&status.as_str()) {
                bail!("scoring.statuses names a status the api does not have: {status}");
            }
        }
        let bands: BTreeSet<&str> = self.scoring.statuses.values().map(String::as_str).collect();

        if self.scoring.strategies.is_empty() {
            bail!("scoring.strategies is empty");
        }
        let mut strategy_ids = BTreeSet::new();
        for strategy in &self.scoring.strategies {
            if !strategy_ids.insert(strategy.id.as_str()) {
                bail!("two strategies share the id {}", strategy.id);
            }
            if strategy.position_weights != "doubling" {
                bail!(
                    "strategy {} has position weights the api does not know: {}",
                    strategy.id,
                    strategy.position_weights
                );
            }
            for band in &strategy.bands {
                if !bands.contains(band.as_str()) {
                    bail!("strategy {} lists a band no status falls in: {band}", strategy.id);
                }
            }
        }
        let defaults = self.scoring.strategies.iter().filter(|s| s.default == Some(true)).count();
        if defaults != 1 {
            bail!("exactly one strategy must be the default, and {defaults} are");
        }
        if self.reporting.out_of_date_after_periods == Some(0) {
            bail!("reporting.outOfDateAfterPeriods must be at least 1");
        }
        Ok(())
    }

    pub fn environment(&self, name: &str) -> Option<&Environment> {
        self.environments
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, environment)| environment)
    }

    pub fn display_name(&self, name: &str) -> String {
        self.environment(name)
            .and_then(|environment| environment.display_name.clone())
            .unwrap_or_else(|| name.to_string())
    }

    /// How many of its own sample periods an environment may miss before it
    /// is out of date.
    pub fn out_of_date_after_periods(&self) -> u64 {
        self.reporting.out_of_date_after_periods.unwrap_or(2)
    }

    /// The strategy asked for, or the default if none was or it is not known.
    pub fn strategy(&self, id: Option<&str>) -> &Strategy {
        id.and_then(|id| self.scoring.strategies.iter().find(|strategy| strategy.id == id))
            .or_else(|| self.scoring.strategies.iter().find(|strategy| strategy.default == Some(true)))
            .unwrap_or(&self.scoring.strategies[0])
    }

    /// The environments no pipeline lists, in the order the config has them.
    pub fn unassigned(&self) -> Vec<String> {
        self.environments
            .iter()
            .map(|(name, _)| name)
            .filter(|name| !self.pipelines.iter().any(|pipeline| pipeline.environments.contains(name)))
            .cloned()
            .collect()
    }
}

/// The digest of each environment's agent token, read from the api's Secret:
/// one mapping of environment name to the SHA-256 of its token, as 64 hex
/// characters. An environment not in it is still expected and shown, but
/// nothing can report as it. One that the config does not list is refused,
/// since a token for it could never be used and is most likely a slip.
pub fn parse_digests(text: &str, config: &Config) -> Result<BTreeMap<String, String>> {
    let digests: BTreeMap<String, String> =
        serde_saphyr::from_str(text).context("the agent token digests are not a mapping of environment to digest")?;
    for (name, digest) in &digests {
        if config.environment(name).is_none() {
            bail!("there is a token digest for {name}, which the config does not list");
        }
        if digest.len() != 64 || !digest.chars().all(|c| c.is_ascii_hexdigit()) {
            bail!("the token digest of {name} must be 64 hex characters");
        }
    }
    Ok(digests)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a site writes: its environments and pipelines, and no scoring.
    pub const EXAMPLE: &str = r#"
apiVersion: kaptain.org/dashboard-config/1.3
environments:
  run-shop-dev:   { cluster: cluster-a, displayName: Dev }
  run-shop-test:  { cluster: cluster-b, displayName: Test }
  run-shop-prod:  { cluster: cluster-c, clusterParent: prod-main, displayName: Prod }
  run-sandbox:    { cluster: cluster-a }
pipelines:
  - id: shop
    displayName: Shop
    environments: [run-shop-dev, run-shop-test, run-shop-prod]
"#;

    /// The example with some scoring of its own on the end.
    fn with_scoring(scoring: &str) -> String {
        format!("{EXAMPLE}scoring:\n{scoring}")
    }

    #[test]
    fn the_example_is_accepted() {
        let config = Config::parse(EXAMPLE).unwrap();
        let names: Vec<&str> = config.environments.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["run-shop-dev", "run-shop-test", "run-shop-prod", "run-sandbox"]);
        assert_eq!(config.display_name("run-shop-dev"), "Dev");
        assert_eq!(config.display_name("run-sandbox"), "run-sandbox");
        assert_eq!(config.unassigned(), vec!["run-sandbox".to_string()]);
        assert_eq!(config.out_of_date_after_periods(), 2);
        let parent = |name: &str| config.environment(name).unwrap().cluster_parent.clone();
        assert_eq!(parent("run-shop-prod").as_deref(), Some("prod-main"));
        assert_eq!(parent("run-shop-dev"), None);
    }

    #[test]
    fn a_config_with_no_scoring_has_the_api_s_own() {
        let config = Config::parse(EXAMPLE).unwrap();
        for status in STATUSES {
            assert!(config.scoring.statuses.contains_key(status), "{status}");
        }
        assert_eq!(config.scoring.statuses["unsettled"], "dodgy");
        assert_eq!(config.scoring.statuses["environment-skipped"], "out-of-sequence");
        assert_eq!(config.scoring.strategies.len(), 2);
        assert_eq!(config.strategy(None).id, "default");
        assert_eq!(config.strategy(None).display_name.as_deref(), Some("Default"));
        assert_eq!(config.strategy(Some("out-of-sequence-higher")).id, "out-of-sequence-higher");
        assert_eq!(config.strategy(Some("no-such-rule")).id, "default");

        // What is served back is the scoring in force, not a config with a
        // part missing.
        let shown = serde_json::to_string(&config).unwrap();
        assert!(shown.contains("\"scoring\""), "{shown}");
        assert!(shown.contains("Out of sequence above dodgy"), "{shown}");
    }

    #[test]
    fn a_status_given_is_laid_over_the_api_s_own() {
        let config = Config::parse(&with_scoring("  statuses:\n    not-reachable: dodgy\n")).unwrap();
        assert_eq!(config.scoring.statuses["not-reachable"], "dodgy");
        // The rest keep their bands, and the strategies are the api's own.
        assert_eq!(config.scoring.statuses["down"], "broken");
        assert_eq!(config.scoring.statuses.len(), STATUSES.len());
        assert_eq!(config.scoring.strategies.len(), 2);
    }

    #[test]
    fn strategies_given_take_the_place_of_the_api_s_own() {
        let own = "  strategies:\n    - id: mine\n      default: true\n      bands: [changed, dodgy, broken]\n      positionWeights: doubling\n";
        let config = Config::parse(&with_scoring(own)).unwrap();
        let ids: Vec<&str> = config.scoring.strategies.iter().map(|strategy| strategy.id.as_str()).collect();
        assert_eq!(ids, vec!["mine"]);
        assert_eq!(config.strategy(None).id, "mine");
        // The statuses are still the api's own.
        assert_eq!(config.scoring.statuses["environment-skipped"], "out-of-sequence");
    }

    #[test]
    fn a_strategy_cannot_list_a_band_no_status_falls_in() {
        // A strategy from an older config names a band the api's own statuses
        // no longer fall in, and the config does not say which do.
        let old = "  strategies:\n    - id: mine\n      default: true\n      bands: [changed, out-of-order, dodgy, broken]\n      positionWeights: doubling\n";
        let said = Config::parse(&with_scoring(old)).err().expect("it should be refused").to_string();
        assert!(said.contains("out-of-order"), "{said}");

        // With its statuses given too, it is whole and is taken.
        let whole = format!("  statuses:\n    environment-skipped: out-of-order\n{old}");
        let config = Config::parse(&with_scoring(&whole)).unwrap();
        assert_eq!(config.scoring.statuses["environment-skipped"], "out-of-order");
    }

    #[test]
    fn a_status_the_api_does_not_have_is_refused() {
        let said = Config::parse(&with_scoring("  statuses:\n    wobbly: dodgy\n"))
            .err()
            .expect("it should be refused")
            .to_string();
        assert!(said.contains("wobbly"), "{said}");
    }

    #[test]
    fn a_config_of_any_other_version_is_refused() {
        let said = refused(|text| text.replace("dashboard-config/1.3", "dashboard-config/1.2"));
        assert!(said.contains("dashboard-config/1.2") && said.contains(CONFIG_API_VERSION), "{said}");
    }

    #[test]
    fn a_cluster_parent_cannot_be_empty() {
        let said = refused(|text| text.replace("clusterParent: prod-main", "clusterParent: \"\""));
        assert!(said.contains("run-shop-prod"), "{said}");
    }

    #[test]
    fn the_config_is_served_back_in_the_order_it_was_written() {
        let shown = serde_json::to_string(&Config::parse(EXAMPLE).unwrap()).unwrap();
        assert!(shown.contains("displayName"));
        assert!(shown.find("run-shop-dev").unwrap() < shown.find("run-sandbox").unwrap());
    }

    #[test]
    fn a_config_written_as_json_on_one_line_is_read_the_same() {
        let json = r#"# a comment line, as the ConfigMap has
{"apiVersion":"kaptain.org/dashboard-config/1.3","environments":{"run-b":{"cluster":"x","displayName":"B"},"run-a":{"cluster":"x"}},"pipelines":[{"id":"p","environments":["run-b","run-a"]}]}
"#;
        let config = Config::parse(json).unwrap();
        let names: Vec<&str> = config.environments.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["run-b", "run-a"]);
        assert_eq!(config.display_name("run-b"), "B");
    }

    #[test]
    fn digests_are_read_and_checked() {
        let config = Config::parse(EXAMPLE).unwrap();
        let digest = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        let read = parse_digests(&format!("# a comment\n{{\"run-shop-dev\":\"{digest}\"}}\n"), &config).unwrap();
        assert_eq!(read.get("run-shop-dev").map(String::as_str), Some(digest));
        // None at all is allowed: nothing can report, and the api still serves.
        assert!(parse_digests("{}", &config).unwrap().is_empty());
        assert!(parse_digests("{\"run-shop-dev\":\"short\"}", &config).is_err());
        let said = parse_digests(&format!("{{\"run-nowhere\":\"{digest}\"}}"), &config).err().unwrap().to_string();
        assert!(said.contains("run-nowhere"), "{said}");
    }

    fn refused(change: impl Fn(&str) -> String) -> String {
        Config::parse(&change(EXAMPLE)).err().expect("it should be refused").to_string()
    }

    #[test]
    fn a_pipeline_cannot_name_an_environment_that_is_not_listed() {
        let said = refused(|text| text.replace("[run-shop-dev, run-shop-test, run-shop-prod]", "[run-shop-dev, run-nowhere]"));
        assert!(said.contains("run-nowhere"), "{said}");
    }

    #[test]
    fn two_environments_cannot_share_a_display_name() {
        let said = refused(|text| text.replace("displayName: Test", "displayName: Dev"));
        assert!(said.contains("share the display name"), "{said}");
    }

    #[test]
    fn exactly_one_strategy_is_the_default() {
        let none = "  strategies:\n    - id: mine\n      bands: [changed, dodgy, broken]\n      positionWeights: doubling\n";
        let said = Config::parse(&with_scoring(none)).err().expect("it should be refused").to_string();
        assert!(said.contains("exactly one strategy"), "{said}");
    }

    #[test]
    fn the_supplied_tab_s_id_cannot_be_taken() {
        let said = refused(|text| text.replace("id: shop", "id: unassigned"));
        assert!(said.contains("unassigned"), "{said}");
    }
}
