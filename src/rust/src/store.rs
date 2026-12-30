//! Where reports are kept: the dashboard's Postgres, in the tables
//! dashboard-kaptain-db-schema makes.
//!
//! A report is whole, and most say what the one before said. So they are
//! kept as stretches: one row for as long as an environment goes on saying
//! the same thing, extended by each report that agrees with it. A stretch
//! also ends where the reports stop, so that the gap after it is the record
//! of the environment having been out of date.
//!
//! What a pod is using changes with every report, so it is not part of a
//! stretch. It is kept apart, as readings: one for each pod for each report,
//! with the moment it was read. No kept report holds any use.

use crate::changes::Stretches;
use crate::derive::{EnvironmentAt, State, UseRead};
use crate::report::{Report, Use};
use crate::usage::{Asked, UseOver, Working};
use anyhow::{Context, Result, anyhow};
use jiff::Timestamp;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use tokio::sync::Mutex;
use tokio_postgres::types::Json;
use tokio_postgres::{Client, NoTls};

/// The schema version this api needs, as dashboard-kaptain-db-schema names
/// its migrations.
const SCHEMA_NEEDED: &str = "0003-disk-readings";

/// History is never kept longer than this, whatever an environment asks.
const RETENTION_CAP_DAYS: u64 = 90;

/// How many stretches are read at a time when a window is walked through,
/// and about how many readings.
const STRETCHES_A_PAGE: i64 = 500;
const READINGS_A_PAGE: i64 = 5000;

pub struct Settings {
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
}

pub struct Store {
    settings: Settings,
    /// One connection, made when first needed and again if it drops.
    client: Mutex<Option<Client>>,
}

/// What became of a report that was pushed.
pub enum Ingested {
    /// It said what the one before said: that stretch now runs to it.
    Extended,
    /// It said something new, or came after a silence: a stretch begins.
    Began,
    /// It was made before one already kept, and changes nothing.
    Older,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The SHA-256 of some text, as hex.
pub fn sha256_hex(text: &[u8]) -> String {
    hex(&Sha256::digest(text))
}

fn parse_time(text: &str, what: &str) -> Result<Timestamp> {
    text.parse::<Timestamp>()
        .map_err(|error| anyhow!("{what} is not a time the api can read ({text}): {error}"))
}

pub fn format_time(time: Timestamp) -> String {
    time.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Whether a reading is the one that held at the moment asked about, within
/// the stretch both fall in.
///
/// One read after the moment never is. From the stretch's last report on,
/// that report is the one in force, so only a reading made with it is.
/// Earlier in a stretch only readings are timed, not reports, so a report
/// that came with no use readable cannot be told from no report at all. A
/// reading there counts until two of the environment's sample periods have
/// gone by, by when a report has certainly come and brought no reading.
fn use_is_current(read_at: Timestamp, at: Timestamp, last_seen: Timestamp, period_seconds: i64) -> bool {
    if read_at > at {
        return false;
    }
    if at >= last_seen {
        return read_at == last_seen;
    }
    at.as_second() - read_at.as_second() < 2 * period_seconds
}

/// How far behind the api's clock a report yet to come may say it was made:
/// room for an agent's clock that runs slow, and for a push that took a
/// while to arrive.
const LATE_ALLOWANCE_SECONDS: i64 = 300;

/// Whether how an environment stood at a moment can no longer change, so
/// that an answer about it is the answer for good.
///
/// `last_report` is when the environment's latest report was made, and how
/// many seconds a stretch may be carried on over without one. None for an
/// environment that has never reported.
///
/// A report made before one already kept is thrown away. So once an
/// environment has reported after the moment, nothing can come to be known
/// of the moment or of any time before it.
///
/// One that has not might still: its next report can carry its last stretch
/// on over the moment, or be a report of the moment itself. Neither can
/// happen once the api's clock, less the allowance for a late report, is
/// past both the moment and the last point the stretch could be carried on to.
fn settled(at: Timestamp, now: Timestamp, last_report: Option<(Timestamp, i64)>) -> bool {
    let closed = now.as_second() - LATE_ALLOWANCE_SECONDS;
    match last_report {
        Some((last, _)) if at < last => true,
        Some((last, quiet_after)) => at.as_second() < closed && last.as_second() + quiet_after < closed,
        None => at.as_second() < closed,
    }
}

impl Store {
    pub fn new(settings: Settings) -> Store {
        Store {
            settings,
            client: Mutex::new(None),
        }
    }

    /// Run something with the connection, making it first if need be. A
    /// connection found closed is dropped, so the next call makes a new one.
    async fn with<T, F>(&self, work: F) -> Result<T>
    where
        F: AsyncFnOnce(&mut Client) -> Result<T>,
    {
        let mut slot = self.client.lock().await;
        if slot.as_ref().is_some_and(|client| client.is_closed()) {
            *slot = None;
        }
        if slot.is_none() {
            let mut config = tokio_postgres::Config::new();
            config
                .host(&self.settings.host)
                .port(self.settings.port)
                .dbname(&self.settings.database)
                .user(&self.settings.user)
                .password(&self.settings.password)
                .application_name("dashboard-kaptain-api")
                .connect_timeout(std::time::Duration::from_secs(5));
            let (client, connection) = config.connect(NoTls).await.context("could not reach the database")?;
            // The connection does its work in a task of its own, and ends
            // when the client is dropped or the server goes away.
            tokio::spawn(async move {
                let _ = connection.await;
            });
            *slot = Some(client);
        }
        let client = slot.as_mut().expect("the connection was made just above");
        work(client).await
    }

    /// Whether the database has the schema this api needs. False covers a
    /// database with no schema at all, as on a first install before the
    /// schema's Job has run, and one with an earlier schema, which has
    /// nowhere to keep readings.
    pub async fn schema_ready(&self) -> Result<bool> {
        self.with(async |client| {
            let table = client
                .query_opt("select 1 from pg_tables where schemaname = 'public' and tablename = 'schema_migrations'", &[])
                .await
                .context("could not ask the database for its tables")?;
            if table.is_none() {
                return Ok(false);
            }
            let applied = client
                .query_opt("select 1 from schema_migrations where version = $1", &[&SCHEMA_NEEDED])
                .await
                .context("could not ask the database for its schema version")?;
            Ok(applied.is_some())
        })
        .await
    }

    /// Keep a report. `quiet_after_periods` is how many of the environment's
    /// own sample periods may pass without a report before a silence counts.
    pub async fn ingest(&self, report: &Report, quiet_after_periods: u64) -> Result<Ingested> {
        let observed_at = parse_time(&report.observed_at, "observedAt")?;
        let period = report.agent.sample_period_seconds.max(1) as i64;
        let quiet_after = period * quiet_after_periods.max(1) as i64;
        let keep_days = report.agent.retention_days.clamp(1, RETENTION_CAP_DAYS) as i64;

        self.with(async |client| {
            let transaction = client.transaction().await.context("could not begin")?;
            let name = &report.environment.name;

            transaction
                .execute(
                    "insert into environment
                       (name, kind, agent_version, sample_period_seconds, retention_days, first_report_at, last_report_at)
                     values ($1, $2, $3, $4, $5, $6, $6)
                     on conflict (name) do update set
                       kind = excluded.kind,
                       agent_version = excluded.agent_version,
                       sample_period_seconds = excluded.sample_period_seconds,
                       retention_days = excluded.retention_days,
                       last_report_at = greatest(environment.last_report_at, excluded.last_report_at)",
                    &[
                        name,
                        &report.environment.kind,
                        &report.agent.version,
                        &(period as i32),
                        &(report.agent.retention_days.min(i32::MAX as u64) as i32),
                        &observed_at,
                    ],
                )
                .await
                .context("could not record the environment")?;

            // The stretch in force, held so that two reports for one
            // environment cannot both decide at once
            let latest = transaction
                .query_opt(
                    "select first_seen, last_seen, state_hash, report from snapshot
                     where environment = $1 order by first_seen desc limit 1 for update",
                    &[name],
                )
                .await
                .context("could not read the latest stretch")?;

            // What a pod was last said to run is carried forward, before the
            // state is weighed: otherwise a report with it and one without
            // would count as two states, and never as one going on. A report
            // kept by an older api that cannot be read gives nothing to carry.
            let mut report = report.clone();
            if let Some(Ok(Json(previous))) = latest.as_ref().map(|row| row.try_get::<_, Json<Report>>(3)) {
                report.carry_versions_forward(&previous);
            }
            let state_hash = sha256_hex(&serde_json::to_vec(&report.state_only())?);
            let readings = report.readings();
            let report = &report.without_use();

            let outcome = match latest {
                Some(row) => {
                    let first_seen: Timestamp = row.get(0);
                    let last_seen: Timestamp = row.get(1);
                    let kept_hash: String = row.get(2);
                    if observed_at < last_seen {
                        Ingested::Older
                    } else if kept_hash == state_hash && observed_at.as_second() - last_seen.as_second() <= quiet_after {
                        transaction
                            .execute(
                                "update snapshot set last_seen = $3, report = $4
                                 where environment = $1 and first_seen = $2",
                                &[name, &first_seen, &observed_at, &Json(report)],
                            )
                            .await
                            .context("could not extend the stretch")?;
                        Ingested::Extended
                    } else if observed_at == first_seen {
                        // The same moment as the stretch began, saying
                        // something else: the later word stands.
                        transaction
                            .execute(
                                "update snapshot set state_hash = $3, report = $4
                                 where environment = $1 and first_seen = $2",
                                &[name, &first_seen, &state_hash, &Json(report)],
                            )
                            .await
                            .context("could not replace the stretch")?;
                        Ingested::Began
                    } else {
                        Self::begin(&transaction, name, observed_at, &state_hash, report).await?;
                        Ingested::Began
                    }
                }
                None => {
                    Self::begin(&transaction, name, observed_at, &state_hash, report).await?;
                    Ingested::Began
                }
            };

            if !matches!(outcome, Ingested::Older) {
                Self::keep_readings(&transaction, name, observed_at, &readings).await?;
            }

            // What the environment no longer wants kept
            let oldest_kept = Timestamp::from_second(observed_at.as_second() - keep_days * 86_400)
                .map_err(|error| anyhow!("could not work out what to keep: {error}"))?;
            transaction
                .execute(
                    "delete from snapshot where environment = $1 and last_seen < $2",
                    &[name, &oldest_kept],
                )
                .await
                .context("could not remove old history")?;
            transaction
                .execute(
                    "delete from reading where environment = $1 and observed_at < $2",
                    &[name, &oldest_kept],
                )
                .await
                .context("could not remove old readings")?;

            transaction.commit().await.context("could not commit")?;
            Ok(outcome)
        })
        .await
    }

    async fn begin(
        transaction: &tokio_postgres::Transaction<'_>,
        name: &str,
        observed_at: Timestamp,
        state_hash: &str,
        report: &Report,
    ) -> Result<()> {
        transaction
            .execute(
                "insert into snapshot (environment, first_seen, last_seen, state_hash, report)
                 values ($1, $2, $2, $3, $4)",
                &[&name, &observed_at, &state_hash, &Json(report)],
            )
            .await
            .context("could not begin a stretch")?;
        Ok(())
    }

    /// Keep what each pod was using at one moment. Whatever was kept for
    /// that moment before is replaced: the later word stands.
    async fn keep_readings(
        transaction: &tokio_postgres::Transaction<'_>,
        name: &str,
        observed_at: Timestamp,
        readings: &BTreeMap<String, Use>,
    ) -> Result<()> {
        transaction
            .execute(
                "delete from reading where environment = $1 and observed_at = $2",
                &[&name, &observed_at],
            )
            .await
            .context("could not clear that moment's readings")?;
        if readings.is_empty() {
            return Ok(());
        }
        let as_kept = |figure: Option<u64>| figure.map(|figure| i64::try_from(figure).unwrap_or(i64::MAX));
        let pods: Vec<&str> = readings.keys().map(String::as_str).collect();
        let cpu: Vec<Option<i64>> = readings.values().map(|reading| as_kept(reading.cpu)).collect();
        let memory: Vec<Option<i64>> = readings.values().map(|reading| as_kept(reading.memory)).collect();
        let disk: Vec<Option<i64>> = readings.values().map(|reading| as_kept(reading.disk)).collect();
        let volume: Vec<Option<i64>> = readings.values().map(|reading| as_kept(reading.volume)).collect();
        transaction
            .execute(
                "insert into reading (environment, observed_at, pod, cpu, memory, disk, volume)
                 select $1::text, $2::timestamptz, read.pod, read.cpu, read.memory, read.disk, read.volume
                 from unnest($3::text[], $4::bigint[], $5::bigint[], $6::bigint[], $7::bigint[])
                   as read (pod, cpu, memory, disk, volume)",
                &[&name, &observed_at, &pods, &cpu, &memory, &disk, &volume],
            )
            .await
            .context("could not keep the readings")?;
        Ok(())
    }

    /// What each pod of an environment was using, for a moment within one
    /// stretch: the latest reading at or before the moment, or if the
    /// stretch has none that early, its first one after. So a reading is
    /// always of the same state and the same pods as the report it goes
    /// with. Given with the moment it was read. Nothing where the stretch
    /// has no readings at all.
    async fn readings_for(
        client: &Client,
        name: &str,
        first_seen: Timestamp,
        last_seen: Timestamp,
        at: Timestamp,
    ) -> Result<Option<(Timestamp, BTreeMap<String, Use>)>> {
        let until = if last_seen < at { last_seen } else { at };
        let mut read_at: Option<Timestamp> = client
            .query_opt(
                "select observed_at from reading
                 where environment = $1 and observed_at >= $2 and observed_at <= $3
                 order by observed_at desc limit 1",
                &[&name, &first_seen, &until],
            )
            .await
            .with_context(|| format!("could not find when {name} was last read"))?
            .map(|row| row.get(0));
        if read_at.is_none() {
            read_at = client
                .query_opt(
                    "select observed_at from reading
                     where environment = $1 and observed_at > $2 and observed_at <= $3
                     order by observed_at limit 1",
                    &[&name, &until, &last_seen],
                )
                .await
                .with_context(|| format!("could not find when {name} was next read"))?
                .map(|row| row.get(0));
        }
        let Some(read_at) = read_at else {
            return Ok(None);
        };
        let rows = client
            .query(
                "select pod, cpu, memory, disk, volume from reading where environment = $1 and observed_at = $2",
                &[&name, &read_at],
            )
            .await
            .with_context(|| format!("could not read what the pods of {name} were using"))?;
        let as_served = |figure: Option<i64>| figure.map(|figure| u64::try_from(figure).unwrap_or(0));
        let readings = rows
            .iter()
            .map(|row| {
                let pod: String = row.get(0);
                let reading = Use {
                    cpu: as_served(row.get(1)),
                    memory: as_served(row.get(2)),
                    disk: as_served(row.get(3)),
                    volume: as_served(row.get(4)),
                };
                (pod, reading)
            })
            .collect();
        Ok(Some((read_at, readings)))
    }

    /// Whether how every one of these environments stood at a moment can no
    /// longer change. To be asked before the answer is worked out, not
    /// after: a report taken between the two would otherwise settle a moment
    /// whose answer was made without it.
    pub async fn settled_at(&self, names: &[String], at: Timestamp, quiet_after_periods: u64) -> Result<bool> {
        let now = Timestamp::now();
        self.with(async |client| {
            let rows = client
                .query(
                    "select name, last_report_at, sample_period_seconds from environment where name = any($1)",
                    &[&names],
                )
                .await
                .context("could not read when the environments last reported")?;
            let mut reported = BTreeMap::new();
            for row in rows {
                let name: String = row.get(0);
                let last: Timestamp = row.get(1);
                let period: i32 = row.get(2);
                reported.insert(name, (last, period.max(1) as i64 * quiet_after_periods.max(1) as i64));
            }
            Ok(names.iter().all(|name| settled(at, now, reported.get(name).copied())))
        })
        .await
    }

    /// Each environment as it stood at one moment. An environment's last
    /// report counts for `quiet_after_periods` of its own sample periods.
    /// After that, until it reports again, it is out of date. `with_use`
    /// says whether what its pods were using is wanted: a grid shows it,
    /// and what makes a status does not need it.
    pub async fn environments_at(
        &self,
        names: &[String],
        at: Timestamp,
        quiet_after_periods: u64,
        with_use: bool,
    ) -> Result<Vec<EnvironmentAt>> {
        self.with(async |client| {
            let mut environments = Vec::new();
            for name in names {
                // The stretch that had begun by then, if any
                let row = client
                    .query_opt(
                        "select s.last_seen, s.report, e.sample_period_seconds, s.first_seen
                         from snapshot s join environment e on e.name = s.environment
                         where s.environment = $1 and s.first_seen <= $2
                         order by s.first_seen desc limit 1",
                        &[name, &at],
                    )
                    .await
                    .with_context(|| format!("could not read what {name} reported"))?;
                let Some(row) = row else {
                    environments.push(EnvironmentAt {
                        name: name.clone(),
                        state: State::NoData,
                        last_report_at: None,
                        use_read: None,
                    });
                    continue;
                };
                let last_seen: Timestamp = row.get(0);
                let Json(mut report): Json<Report> = row.get(1);
                let period: i32 = row.get(2);
                let first_seen: Timestamp = row.get(3);
                let quiet_after = period.max(1) as i64 * quiet_after_periods.max(1) as i64;

                let fresh = at.as_second() - last_seen.as_second() <= quiet_after;
                let mut use_read = None;
                if fresh
                    && with_use
                    && let Some((read_at, readings)) = Self::readings_for(client, name, first_seen, last_seen, at).await?
                {
                    report.put_use_back(&readings);
                    use_read = Some(UseRead {
                        at: format_time(read_at),
                        is_current: use_is_current(read_at, at, last_seen, period.max(1) as i64),
                    });
                }
                environments.push(EnvironmentAt {
                    name: name.clone(),
                    use_read,
                    last_report_at: Some(format_time(if last_seen < at { last_seen } else { at })),
                    state: if fresh {
                        State::Reporting(Box::new(report))
                    } else {
                        State::OutOfDate {
                            version: Some(report.environment.version),
                        }
                    },
                });
            }
            Ok(environments)
        })
        .await
    }

    /// When each environment's stretches of unchanged state began and ended
    /// over a window, without what they said. A stretch that ended a little
    /// before the window is here too: the environment may fall silent inside it.
    pub async fn stretches_over(
        &self,
        names: &[String],
        from: Timestamp,
        to: Timestamp,
        quiet_after_periods: u64,
    ) -> Result<Vec<Stretches>> {
        let periods = quiet_after_periods.clamp(1, i32::MAX as u64) as i32;
        self.with(async |client| {
            let mut found = Vec::new();
            for name in names {
                let rows = client
                    .query(
                        "select s.first_seen, s.last_seen, e.sample_period_seconds
                         from snapshot s join environment e on e.name = s.environment
                         where s.environment = $1
                           and s.last_seen >= $2::timestamptz - (greatest(e.sample_period_seconds, 1) * $4::int + 1) * interval '1 second'
                           and s.first_seen <= $3
                         order by s.first_seen",
                        &[name, &from, &to, &periods],
                    )
                    .await
                    .with_context(|| format!("could not read when {name} changed"))?;
                let period: i32 = rows.first().map_or(60, |row| row.get(2));
                found.push(Stretches {
                    environment: name.clone(),
                    quiet_after_seconds: period.max(1) as i64 * periods as i64,
                    spans: rows.iter().map(|row| (row.get(0), row.get(1))).collect(),
                });
            }
            Ok(found)
        })
        .await
    }

    /// What one pod or one workload used over a window.
    ///
    /// It is read a page at a time and worked out as it is read, so what
    /// the api holds does not grow with the window: first each stretch that
    /// touches the window, for which pods were the subject's and what they
    /// asked for, then every reading of those pods in it.
    ///
    /// The stored reports are whole environments, so the database picks the
    /// subject's pods out of each and sends only those.
    pub async fn use_over(
        &self,
        environment: &str,
        asked: &Asked,
        from: Timestamp,
        to: Timestamp,
        quiet_after_periods: u64,
    ) -> Result<UseOver> {
        let (declared, orphaned, kind, name) = match asked {
            Asked::Pod { name } => (
                "$.units[*].workloads[*].pods[*] ? (@.name == $name)",
                "$.orphans[*].pods[*] ? (@.name == $name)",
                "",
                name.as_str(),
            ),
            Asked::Workload { kind, name } => (
                "$.units[*].workloads[*] ? (@.kind == $kind && @.name == $name).pods[*]",
                "$.orphans[*] ? (@.kind == $kind && @.name == $name).pods[*]",
                kind.as_str(),
                name.as_str(),
            ),
        };
        self.with(async |client| {
            // An environment never heard from has no period of its own.
            let period: i64 = client
                .query_opt("select sample_period_seconds from environment where name = $1", &[&environment])
                .await
                .with_context(|| format!("could not read how often {environment} reports"))?
                .map_or(60, |row| row.get::<_, i32>(0).max(1) as i64);
            let quiet_after = period * quiet_after_periods.max(1) as i64;
            let mut working = Working::new(environment, asked, from, to, period, quiet_after);

            // The stretches, oldest first, each page beginning after the
            // last stretch of the page before.
            let mut after = Timestamp::UNIX_EPOCH;
            loop {
                let rows = client
                    .query(
                        "select s.first_seen, s.last_seen,
                                jsonb_path_query_array(s.report, $4::text::jsonpath, jsonb_build_object('kind', $6::text, 'name', $7::text))
                                || jsonb_path_query_array(s.report, $5::text::jsonpath, jsonb_build_object('kind', $6::text, 'name', $7::text))
                         from snapshot s
                         where s.environment = $1 and s.last_seen >= $2 and s.first_seen <= $3 and s.first_seen > $8
                         order by s.first_seen
                         limit $9",
                        &[&environment, &from, &to, &declared, &orphaned, &kind, &name, &after, &STRETCHES_A_PAGE],
                    )
                    .await
                    .with_context(|| format!("could not read what {environment} reported over the window"))?;
                for row in &rows {
                    let Json(pods): Json<Vec<crate::report::Pod>> = row.get(2);
                    after = row.get(0);
                    working.stretch(after, row.get(1), &pods);
                }
                if (rows.len() as i64) < STRETCHES_A_PAGE {
                    break;
                }
            }

            // The readings, a length of time to a page: as long as holds
            // about a page's worth of readings for this many pods.
            let pods = working.pods();
            if !pods.is_empty() {
                let periods_a_page = (READINGS_A_PAGE / pods.len() as i64).max(1);
                let page = period * periods_a_page;
                let as_served = |figure: Option<i64>| figure.map(|figure| u64::try_from(figure).unwrap_or(0));
                let mut began = from;
                while began <= to {
                    let ends = Timestamp::from_second(began.as_second() + page).unwrap_or(to);
                    // The window takes in its last moment. A page does not
                    // take in the moment the next one begins at.
                    let rows = client
                        .query(
                            "select observed_at, pod, cpu, memory, disk, volume from reading
                             where environment = $1 and pod = any($2)
                               and observed_at >= $3 and observed_at < $4 and observed_at <= $5
                             order by observed_at, pod",
                            &[&environment, &pods, &began, &ends, &to],
                        )
                        .await
                        .with_context(|| format!("could not read what the pods of {environment} used over the window"))?;
                    for row in &rows {
                        let pod: String = row.get(1);
                        let reading = Use {
                            cpu: as_served(row.get(2)),
                            memory: as_served(row.get(3)),
                            disk: as_served(row.get(4)),
                            volume: as_served(row.get(5)),
                        };
                        working.reading(row.get(0), &pod, reading);
                    }
                    began = ends;
                }
            }

            Ok(working.done())
        })
        .await
    }

    /// The oldest moment any environment still has data for.
    pub async fn earliest(&self) -> Result<Option<String>> {
        self.with(async |client| {
            let row = client
                .query_one("select min(first_seen) from snapshot", &[])
                .await
                .context("could not read how far back history goes")?;
            let earliest: Option<Timestamp> = row.get(0);
            Ok(earliest.map(format_time))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_digest_is_hex() {
        // The well known digest of the word "test"
        assert_eq!(
            sha256_hex(b"test"),
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
        );
    }

    #[test]
    fn a_moment_is_settled_once_nothing_more_can_be_known_of_it() {
        let time = |text: &str| parse_time(text, "at").unwrap();
        let now = time("2026-12-10T12:00:00Z");
        // Reporting every minute, and carried on over two of them.
        let reported = |last: &str| Some((time(last), 120));

        // It has reported since the moment: whatever comes next is later.
        assert!(settled(time("2026-12-10T11:59:00Z"), now, reported("2026-12-10T11:59:30Z")));
        assert!(settled(time("2026-12-01T00:00:00Z"), now, reported("2026-12-10T11:59:30Z")));
        // The moment of its last report, or after it: its next report may
        // carry the stretch on over the moment.
        assert!(!settled(time("2026-12-10T11:59:30Z"), now, reported("2026-12-10T11:59:30Z")));
        assert!(!settled(time("2026-12-10T11:59:45Z"), now, reported("2026-12-10T11:59:30Z")));

        // One that went quiet an hour ago. Its stretch can no longer be
        // carried on, so a moment since is settled once it is old enough
        // that no late report could be of it.
        assert!(settled(time("2026-12-10T11:30:00Z"), now, reported("2026-12-10T11:00:00Z")));
        assert!(settled(time("2026-12-10T11:00:30Z"), now, reported("2026-12-10T11:00:00Z")));
        assert!(!settled(time("2026-12-10T11:58:00Z"), now, reported("2026-12-10T11:00:00Z")));
        // One last heard from six minutes ago: a report made a minute after
        // that, and only now arriving, would carry its stretch on.
        assert!(!settled(time("2026-12-10T11:54:30Z"), now, reported("2026-12-10T11:54:00Z")));

        // One that has never reported: only a late first report could
        // change anything, and none is taken to be that late.
        assert!(settled(time("2026-12-10T11:54:59Z"), now, None));
        assert!(!settled(time("2026-12-10T11:55:00Z"), now, None));
        // A moment yet to come is never settled.
        assert!(!settled(time("2026-12-10T12:30:00Z"), now, None));
        assert!(!settled(time("2026-12-10T12:30:00Z"), now, reported("2026-12-10T11:59:30Z")));
    }

    #[test]
    fn a_reading_is_current_only_if_it_held_at_the_moment_asked_about() {
        let time = |text: &str| parse_time(text, "at").unwrap();
        // A stretch whose last report was at 09:40, reporting every minute.
        let last_seen = time("2026-12-10T09:40:00Z");
        let current = |read_at: &str, at: &str| use_is_current(time(read_at), time(at), last_seen, 60);

        // The moment of a reading, and the minute after it.
        assert!(current("2026-12-10T09:31:00Z", "2026-12-10T09:31:00Z"));
        assert!(current("2026-12-10T09:31:00Z", "2026-12-10T09:31:59Z"));
        // A report a little late does not make the one before it stale.
        assert!(current("2026-12-10T09:31:00Z", "2026-12-10T09:32:03Z"));
        // Two periods on, a report has come and brought no reading.
        assert!(!current("2026-12-10T09:31:00Z", "2026-12-10T09:33:00Z"));
        // Hours on, as with history from before readings were kept apart.
        assert!(!current("2026-12-10T05:00:00Z", "2026-12-10T09:31:00Z"));
        // The stretch's first reading, for a moment before it.
        assert!(!current("2026-12-10T09:31:00Z", "2026-12-10T09:30:30Z"));

        // From the last report on, only its own reading is current.
        assert!(current("2026-12-10T09:40:00Z", "2026-12-10T09:40:00Z"));
        assert!(current("2026-12-10T09:40:00Z", "2026-12-10T09:43:00Z"));
        assert!(!current("2026-12-10T09:39:00Z", "2026-12-10T09:40:00Z"));
        assert!(!current("2026-12-10T09:39:00Z", "2026-12-10T09:40:30Z"));
    }

    #[test]
    fn times_are_read_and_written_to_the_second() {
        let time = parse_time("2026-12-10T09:30:00Z", "at").unwrap();
        assert_eq!(format_time(time), "2026-12-10T09:30:00Z");
        assert!(parse_time("yesterday", "at").is_err());
    }
}
