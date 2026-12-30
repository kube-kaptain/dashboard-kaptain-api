//! dashboard-kaptain-api
//!
//! The one thing the agents and the UI talk to. It takes reports from the
//! agents, keeps them, and answers a UI with what they add up to: which
//! environments are reporting, and for any tab at any moment the grid of
//! what runs where, with each cell judged and each row scored.
//!
//! It holds no state of its own. Everything it knows is in its config and
//! its database.

mod changes;
mod config;
mod derive;
mod grid;
mod report;
mod schema;
mod store;
mod timeline;
mod usage;

use anyhow::{Context, Result, bail};
use config::Config;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use jiff::Timestamp;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use store::Store;
use tokio::net::TcpListener;

/// The ConfigMap and Secret the build generates are mounted here.
const CONFIG_DIR: &str = "/configmap";
const SECRET_DIR: &str = "/secret";

/// The schemas the config and each report are held to. The image has them.
const SCHEMA_DIR: &str = "/schemas";

/// A report is a few hundred bytes for each pod. This is room for a very
/// large namespace, and a stop on anything that is not a report.
const LARGEST_REPORT_BYTES: usize = 32 * 1024 * 1024;

const PORT: u16 = 8080;

struct Api {
    config: Config,
    /// Environment name to the SHA-256 of its agent's token
    digests: std::collections::BTreeMap<String, String>,
    schemas: schema::Schemas,
    store: Store,
    /// The tag an answer that will never change goes out under, for the
    /// browser that asked to keep it by. None when browsers are to keep
    /// nothing.
    kept_as: Option<String>,
}

fn now_text() -> String {
    store::format_time(Timestamp::now())
}

fn say(message: &str) {
    println!("{} {message}", now_text());
}

fn env_or(name: &str, default: &str) -> String {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => default.to_string(),
    }
}

fn read_trimmed(path: &Path) -> Result<String> {
    Ok(std::fs::read_to_string(path)
        .with_context(|| format!("could not read {}", path.display()))?
        .trim()
        .to_string())
}

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        say(&format!("STOPPED: {error:#}"));
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let config_dir = PathBuf::from(env_or("DASHBOARD_API_CONFIG_DIR", CONFIG_DIR));
    let secret_dir = PathBuf::from(env_or("DASHBOARD_API_SECRET_DIR", SECRET_DIR));

    let schemas = schema::Schemas::load(&PathBuf::from(env_or("DASHBOARD_API_SCHEMA_DIR", SCHEMA_DIR)))?;

    let config_path = config_dir.join("config.yaml");
    let config_text = std::fs::read_to_string(&config_path)
        .with_context(|| format!("could not read the config at {}", config_path.display()))?;
    // Held to its schema first, so that a key the schema does not have is
    // refused, and not passed over as reading it alone would.
    let config_as_written: serde_json::Value =
        serde_saphyr::from_str(&config_text).context("the config is not YAML that can be read")?;
    schemas.check_config(&config_as_written).context("the config is not usable")?;
    let config = Config::parse(&config_text).context("the config is not usable")?;

    let digests_path = secret_dir.join("agent-token-digests.yaml");
    let digests = config::parse_digests(
        &std::fs::read_to_string(&digests_path)
            .with_context(|| format!("could not read the agent token digests at {}", digests_path.display()))?,
        &config,
    )?;

    let password = read_trimmed(&secret_dir.join("database-password"))?;
    if password.is_empty() {
        bail!("the database password in {} is empty", secret_dir.display());
    }
    // The user that may read and write rows and nothing more. The schema
    // Jobs make it, under whatever name the environment's secrets give, and
    // the api is given the same name. It never has the other user's name or
    // password.
    let user = read_trimmed(&secret_dir.join("database-user"))?;
    if user.is_empty() {
        bail!("the database user in {} is empty", secret_dir.display());
    }
    let store = Store::new(store::Settings {
        host: env_or("DASHBOARD_API_DATABASE_HOST", "dashboard-kaptain-db"),
        port: env_or("DASHBOARD_API_DATABASE_PORT", "5432")
            .parse()
            .context("DASHBOARD_API_DATABASE_PORT is not a port number")?,
        database: env_or("DASHBOARD_API_DATABASE_NAME", "dashboard"),
        user,
        password,
    });

    let version = env_or("DASHBOARD_API_VERSION", "unknown");
    let browser_caching = match env_or("DASHBOARD_API_BROWSER_CACHING", "true").as_str() {
        "true" => true,
        "false" => false,
        other => bail!("DASHBOARD_API_BROWSER_CACHING is neither true nor false: {other}"),
    };
    // How a past moment is answered depends on this api and on its config,
    // so the tag is made of both: a new version or a changed config is a new
    // tag, and whatever a browser kept under the old one is asked for afresh.
    let kept_as = browser_caching.then(|| {
        let made_of = format!("{version}\n{config_text}");
        format!("\"{}\"", &store::sha256_hex(made_of.as_bytes())[..32])
    });

    let able_to_report = digests.len();
    say(&format!(
        "dashboard-kaptain-api {}: {} environments expected ({} able to report), {} pipelines",
        version,
        config.environments.len(),
        able_to_report,
        config.pipelines.len()
    ));
    say(if browser_caching {
        "a browser may keep the answer about a moment that can no longer change"
    } else {
        "a browser is to keep no answer"
    });

    let api = Arc::new(Api {
        config,
        digests,
        schemas,
        store,
        kept_as,
    });

    // Said once at the start, so that a first install explains itself. The
    // api serves either way: the schema may be on its way.
    match api.store.schema_ready().await {
        Ok(true) => say("the database is there and has the schema"),
        Ok(false) => say("the database does not have the schema this api needs yet: answering 503 until its Job has run"),
        Err(error) => say(&format!("the database is not answering yet: {error:#}")),
    }

    let listener = TcpListener::bind(("0.0.0.0", PORT))
        .await
        .with_context(|| format!("could not listen on port {PORT}"))?;
    say(&format!("listening on port {PORT}"));

    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("could not listen for the signal to stop")?;
    loop {
        let (stream, _) = tokio::select! {
            _ = terminate.recv() => {
                say("asked to stop");
                return Ok(());
            }
            accepted = listener.accept() => accepted.context("could not accept a connection")?,
        };
        let api = api.clone();
        tokio::spawn(async move {
            let service = service_fn(move |request: Request<Incoming>| {
                let api = api.clone();
                async move { Ok::<_, std::convert::Infallible>(answer(&api, request).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

/// An answer that is not the thing asked for, with the status it goes out
/// under and what to say.
struct Refusal {
    status: StatusCode,
    said: String,
}

fn refuse(status: StatusCode, said: impl Into<String>) -> Refusal {
    Refusal {
        status,
        said: said.into(),
    }
}

/// A failure inside the api or its database: said in the log in full, and to
/// the caller only in outline.
fn unavailable(error: anyhow::Error) -> Refusal {
    say(&format!("could not answer: {error:#}"));
    refuse(StatusCode::SERVICE_UNAVAILABLE, "the dashboard's database is not answering")
}

fn json(status: StatusCode, body: &impl serde::Serialize) -> Response<Full<Bytes>> {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    let mut response = Response::new(Full::new(Bytes::from(bytes)));
    *response.status_mut() = status;
    response.headers_mut().insert(
        hyper::header::CONTENT_TYPE,
        hyper::header::HeaderValue::from_static("application/json"),
    );
    // What the api says is true of one moment: nothing should keep a copy.
    response
        .headers_mut()
        .insert(hyper::header::CACHE_CONTROL, hyper::header::HeaderValue::from_static("no-store"));
    response
}

/// An answer that will never change, marked for the browser that asked to
/// keep: under the tag, to itself, and to be asked after before each use.
/// With no tag it goes out as it was, to be kept by nothing.
fn kept(mut response: Response<Full<Bytes>>, tag: Option<&str>) -> Response<Full<Bytes>> {
    if let Some(tag) = tag
        && let Ok(tag) = hyper::header::HeaderValue::from_str(tag)
    {
        response.headers_mut().insert(hyper::header::ETAG, tag);
        response.headers_mut().insert(
            hyper::header::CACHE_CONTROL,
            hyper::header::HeaderValue::from_static("private, no-cache"),
        );
    }
    response
}

/// What a browser is told when the answer it holds is still the answer.
fn not_changed(tag: &str) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::new()));
    *response.status_mut() = StatusCode::NOT_MODIFIED;
    kept(response, Some(tag))
}

/// Whether a request names the time it is about: an overview or a grid its
/// moment, and a window its end. These are the only answers a browser may
/// keep. An overview or a grid with no moment is of now, and a window with
/// no end runs up to now. History is always of now.
fn of_the_past(method: &Method, parts: &[&str], query: Option<&str>) -> bool {
    if *method != Method::GET {
        return false;
    }
    let named = match parts {
        ["api", "v1", "overview"] | ["api", "v1", "pipelines" | "environments", _, "grid"] => "at",
        ["api", "v1", "pipelines" | "environments", _, "timeline" | "changes"]
        | ["api", "v1", "environments", _, "pods", _, "use"]
        | ["api", "v1", "environments", _, "workloads", _, _, "use"] => "to",
        _ => return false,
    };
    query_value(query, named).is_some()
}

/// Whether the caller says it holds an answer under this tag. Something on
/// the way may have marked the tag as a weak one, which is still the tag.
fn holds(headers: &hyper::HeaderMap, tag: &str) -> bool {
    headers
        .get_all(hyper::header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|held| held.trim().trim_start_matches("W/") == tag)
}

/// The tag to send an answer about these environments out under, if a
/// browser may keep it: browsers may keep answers at all, the caller named
/// the time the answer is about (`named` is what it is called in the query:
/// a grid's moment, a window's end), and how each environment stood then can
/// no longer change. An environment settled at a moment is settled at every
/// moment before it, so a window is settled when its end is. Asked before
/// the answer is worked out.
async fn keep_as<'a>(
    api: &'a Api,
    query: Option<&str>,
    named: &str,
    environments: &[String],
    at: Timestamp,
) -> Option<&'a str> {
    let tag = api.kept_as.as_deref()?;
    query_value(query, named)?;
    let settled = api
        .store
        .settled_at(environments, at, api.config.out_of_date_after_periods())
        .await;
    matches!(settled, Ok(true)).then_some(tag)
}

async fn answer(api: &Api, request: Request<Incoming>) -> Response<Full<Bytes>> {
    let path = request.uri().path().to_string();
    // The kubelet's probes. None of them depends on the database, so that
    // the api rolls out on a first install before there is a schema.
    if matches!(path.as_str(), "/startup" | "/readiness" | "/liveness") {
        let mut response = Response::new(Full::new(Bytes::from_static(b"ok\n")));
        *response.status_mut() = StatusCode::OK;
        return response;
    }
    match route(api, request).await {
        Ok(response) => response,
        Err(refusal) => json(refusal.status, &serde_json::json!({ "error": refusal.said })),
    }
}

/// One value from a query string. Enough for the two the api takes, neither
/// of which needs more unescaping than this.
fn query_value(query: Option<&str>, name: &str) -> Option<String> {
    query?.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| value.replace("%3A", ":").replace("%3a", ":").replace("%2B", "+").replace("%2b", "+"))
    })
}

async fn route(api: &Api, request: Request<Incoming>) -> Result<Response<Full<Bytes>>, Refusal> {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let query = request.uri().query().map(str::to_string);
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();

    // A browser only holds an answer under the tag if it was given one that
    // will never change, and the tag is still this api's and this config's:
    // so there is nothing to read to know that what it holds still stands.
    if let Some(tag) = api.kept_as.as_deref()
        && of_the_past(&method, &parts, query.as_deref())
        && holds(request.headers(), tag)
    {
        return Ok(not_changed(tag));
    }

    match (&method, parts.as_slice()) {
        (&Method::POST, ["api", "v1", "ingest", "environments", environment, "reports"]) => {
            let environment = environment.to_string();
            ingest(api, &environment, request).await
        }
        (&Method::GET, ["api", "v1", "config"]) => Ok(json(StatusCode::OK, &api.config)),
        (&Method::GET, ["api", "v1", "overview"]) => {
            let (at, strategy) = moment_and_rule(api, query.as_deref()).await?;
            let named = query_value(query.as_deref(), "at").is_some();
            let environments: Vec<String> = api.config.environments.iter().map(|(name, _)| name.clone()).collect();
            let tag = keep_as(api, query.as_deref(), "at", &environments, at).await;
            Ok(kept(overview(api, at, strategy, named).await?, tag))
        }
        (&Method::GET, ["api", "v1", "history"]) => {
            // Asked for its own sake: it is where a database with no schema
            // is found out.
            moment_and_rule(api, None).await?;
            let made = grid::HistoryAnswer {
                api_version: grid::HISTORY_API_VERSION,
                history: history(api).await?,
            };
            Ok(json(StatusCode::OK, &made))
        }
        (&Method::GET, ["api", "v1", "pipelines", pipeline, "grid"]) => {
            let (at, strategy) = moment_and_rule(api, query.as_deref()).await?;
            let (scope, environments) = pipeline_scope(api, pipeline)?;
            let tag = keep_as(api, query.as_deref(), "at", &environments, at).await;
            let made = grid_of(api, scope, &environments, at, strategy).await?;
            Ok(kept(json(StatusCode::OK, &made), tag))
        }
        (&Method::GET, ["api", "v1", "environments", environment, "grid"]) => {
            let (at, strategy) = moment_and_rule(api, query.as_deref()).await?;
            let (scope, environments) = environment_scope(api, environment)?;
            let tag = keep_as(api, query.as_deref(), "at", &environments, at).await;
            let made = grid_of(api, scope, &environments, at, strategy).await?;
            Ok(kept(json(StatusCode::OK, &made), tag))
        }
        (&Method::GET, ["api", "v1", "pipelines", pipeline, "changes"]) => {
            let (from, to) = window(api, query.as_deref()).await?;
            let (scope, environments) = pipeline_scope(api, pipeline)?;
            let tag = keep_as(api, query.as_deref(), "to", &environments, to).await;
            let made = changes_over(api, scope, &environments, from, to, query.as_deref()).await?;
            Ok(kept(made, tag))
        }
        (&Method::GET, ["api", "v1", "environments", environment, "changes"]) => {
            let (from, to) = window(api, query.as_deref()).await?;
            let (scope, environments) = environment_scope(api, environment)?;
            let tag = keep_as(api, query.as_deref(), "to", &environments, to).await;
            let made = changes_over(api, scope, &environments, from, to, query.as_deref()).await?;
            Ok(kept(made, tag))
        }
        (&Method::GET, ["api", "v1", "pipelines", pipeline, "timeline"]) => {
            let (from, to) = window(api, query.as_deref()).await?;
            let (scope, environments) = pipeline_scope(api, pipeline)?;
            let tag = keep_as(api, query.as_deref(), "to", &environments, to).await;
            let made = timeline_over(api, scope, &environments, from, to, query.as_deref()).await?;
            Ok(kept(made, tag))
        }
        (&Method::GET, ["api", "v1", "environments", environment, "timeline"]) => {
            let (from, to) = window(api, query.as_deref()).await?;
            let (scope, environments) = environment_scope(api, environment)?;
            let tag = keep_as(api, query.as_deref(), "to", &environments, to).await;
            let made = timeline_over(api, scope, &environments, from, to, query.as_deref()).await?;
            Ok(kept(made, tag))
        }
        (&Method::GET, ["api", "v1", "environments", environment, "pods", pod, "use"]) => {
            let asked = usage::Asked::Pod { name: pod.to_string() };
            use_over(api, environment, asked, query.as_deref()).await
        }
        (&Method::GET, ["api", "v1", "environments", environment, "workloads", kind, name, "use"]) => {
            if !usage::WORKLOAD_KINDS.contains(kind) {
                return Err(refuse(StatusCode::NOT_FOUND, format!("no kind of workload called {kind}")));
            }
            let asked = usage::Asked::Workload {
                kind: kind.to_string(),
                name: name.to_string(),
            };
            use_over(api, environment, asked, query.as_deref()).await
        }
        _ => Err(refuse(StatusCode::NOT_FOUND, "the api has nothing at that path")),
    }
}

/// The moment asked about and the rule to judge by. Both have defaults: now,
/// and the config's default strategy. Also where a database with no schema
/// is found out, since every question that takes these reads the database.
async fn moment_and_rule<'a>(api: &'a Api, query: Option<&str>) -> Result<(Timestamp, &'a config::Strategy), Refusal> {
    let at = match query_value(query, "at") {
        Some(text) => text
            .parse::<Timestamp>()
            .map_err(|_| refuse(StatusCode::BAD_REQUEST, format!("at is not a time: {text}")))?,
        None => Timestamp::now(),
    };
    let strategy = api.config.strategy(query_value(query, "strategy").as_deref());
    match api.store.schema_ready().await {
        Ok(true) => Ok((at, strategy)),
        Ok(false) => Err(refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "the dashboard's database does not have the schema this api needs yet",
        )),
        Err(error) => Err(unavailable(error)),
    }
}

/// The window asked about: from, which has to be given, and to, which is
/// now if it is not. Also where a database with no schema is found out.
async fn window(api: &Api, query: Option<&str>) -> Result<(Timestamp, Timestamp), Refusal> {
    let moment = |name: &str| -> Result<Option<Timestamp>, Refusal> {
        query_value(query, name)
            .map(|text| {
                text.parse::<Timestamp>()
                    .map_err(|_| refuse(StatusCode::BAD_REQUEST, format!("{name} is not a time: {text}")))
            })
            .transpose()
    };
    let from = moment("from")?.ok_or_else(|| refuse(StatusCode::BAD_REQUEST, "from is needed: the start of the window"))?;
    let to = moment("to")?.unwrap_or_else(Timestamp::now);
    if from >= to {
        return Err(refuse(StatusCode::BAD_REQUEST, "from has to be before to"));
    }
    match api.store.schema_ready().await {
        Ok(true) => Ok((from, to)),
        Ok(false) => Err(refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "the dashboard's database does not have the schema this api needs yet",
        )),
        Err(error) => Err(unavailable(error)),
    }
}

/// What one pod or one workload of one environment used over a window.
async fn use_over(
    api: &Api,
    environment: &str,
    asked: usage::Asked,
    query: Option<&str>,
) -> Result<Response<Full<Bytes>>, Refusal> {
    let (from, to) = window(api, query).await?;
    if api.config.environment(environment).is_none() {
        return Err(refuse(StatusCode::NOT_FOUND, format!("no environment called {environment}")));
    }
    let tag = keep_as(api, query, "to", &[environment.to_string()], to).await;
    let made = api
        .store
        .use_over(environment, &asked, from, to, api.config.out_of_date_after_periods())
        .await
        .map_err(unavailable)?;
    Ok(kept(json(StatusCode::OK, &made), tag))
}

async fn grid_of(
    api: &Api,
    scope: derive::Scope,
    environments: &[String],
    at: Timestamp,
    strategy: &config::Strategy,
) -> Result<grid::Grid, Refusal> {
    let stood = api
        .store
        .environments_at(environments, at, api.config.out_of_date_after_periods(), true)
        .await
        .map_err(unavailable)?;
    Ok(derive::grid(&api.config, strategy, scope, &stood, store::format_time(at)))
}

/// What a pipeline's tab covers, or the tab the api supplies for
/// environments that no pipeline lists: the scope, and its environments in
/// column order.
fn pipeline_scope(api: &Api, id: &str) -> Result<(derive::Scope, Vec<String>), Refusal> {
    let unassigned = api.config.unassigned();
    if id == config::UNASSIGNED && !unassigned.is_empty() {
        return Ok((
            derive::Scope {
                kind: "pipeline",
                id: config::UNASSIGNED.to_string(),
                display_name: "Unassigned".to_string(),
                description: Some("Expected environments that no pipeline lists.".to_string()),
                ordered: false,
            },
            unassigned,
        ));
    }
    let pipeline = api
        .config
        .pipelines
        .iter()
        .find(|pipeline| pipeline.id == id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, format!("no pipeline called {id}")))?;
    Ok((
        derive::Scope {
            kind: "pipeline",
            id: pipeline.id.clone(),
            display_name: pipeline.display_name.clone().unwrap_or_else(|| pipeline.id.clone()),
            description: pipeline.description.clone(),
            ordered: true,
        },
        pipeline.environments.clone(),
    ))
}

/// What one environment by itself covers.
fn environment_scope(api: &Api, environment: &str) -> Result<(derive::Scope, Vec<String>), Refusal> {
    if api.config.environment(environment).is_none() {
        return Err(refuse(StatusCode::NOT_FOUND, format!("no environment called {environment}")));
    }
    Ok((
        derive::Scope {
            kind: "environment",
            id: environment.to_string(),
            display_name: api.config.display_name(environment),
            description: None,
            // One environment by itself is compared with nothing.
            ordered: false,
        },
        vec![environment.to_string()],
    ))
}

async fn pipeline_grid(
    api: &Api,
    id: &str,
    at: Timestamp,
    strategy: &config::Strategy,
) -> Result<grid::Grid, Refusal> {
    let (scope, environments) = pipeline_scope(api, id)?;
    grid_of(api, scope, &environments, at, strategy).await
}

/// Walk a tab through a window: its grid at the window's start, then its
/// grid at each moment in the window that it changes, oldest first. Each is
/// handed to `each` with the grid before it, which the first has none of.
///
/// The grid is worked out afresh at each such moment. Only the environments
/// that changed at it are read again. The rest stand as they were.
///
/// No more than `most` moments are walked. Gives back the last grid, and
/// the moment the walk stopped at if it stopped short of the window's end.
#[allow(clippy::too_many_arguments)]
async fn walk(
    api: &Api,
    scope: derive::Scope,
    environments: &[String],
    from: Timestamp,
    to: Timestamp,
    strategy: &config::Strategy,
    most: usize,
    mut each: impl FnMut(Option<&grid::Grid>, &grid::Grid, Timestamp),
) -> Result<(grid::Grid, Option<Timestamp>), Refusal> {
    let quiet_after = api.config.out_of_date_after_periods();
    let stretches = api
        .store
        .stretches_over(environments, from, to, quiet_after)
        .await
        .map_err(unavailable)?;
    let moments = changes::moments(&stretches, from, to);

    let mut stood = api
        .store
        .environments_at(environments, from, quiet_after, false)
        .await
        .map_err(unavailable)?;
    let mut before = derive::grid(&api.config, strategy, scope.clone(), &stood, store::format_time(from));
    each(None, &before, from);

    let mut stopped_at = None;
    let mut last = from;
    for (walked, (at, changed)) in moments.into_iter().enumerate() {
        if walked == most {
            stopped_at = Some(last);
            break;
        }
        let changed: Vec<String> = changed.into_iter().collect();
        let again = api
            .store
            .environments_at(&changed, at, quiet_after, false)
            .await
            .map_err(unavailable)?;
        for fresh in again {
            if let Some(standing) = stood.iter_mut().find(|standing| standing.name == fresh.name) {
                *standing = fresh;
            }
        }
        let after = derive::grid(&api.config, strategy, scope.clone(), &stood, store::format_time(at));
        each(Some(&before), &after, at);
        before = after;
        last = at;
    }
    Ok((before, stopped_at))
}

/// What changed on a tab over a window: each moment its grid differs from
/// the moment before, and what differs.
async fn changes_over(
    api: &Api,
    scope: derive::Scope,
    environments: &[String],
    from: Timestamp,
    to: Timestamp,
    query: Option<&str>,
) -> Result<Response<Full<Bytes>>, Refusal> {
    let strategy = api.config.strategy(query_value(query, "strategy").as_deref());
    let mut found = Vec::new();
    let (last, stopped_at) = walk(
        api,
        scope,
        environments,
        from,
        to,
        strategy,
        changes::MOST_CHANGES,
        |before, after, at| {
            if let Some(before) = before {
                found.push(changes::between(before, after, store::format_time(at)));
            }
        },
    )
    .await?;

    let made = changes::Changes {
        api_version: changes::CHANGES_API_VERSION,
        from: store::format_time(from),
        to: store::format_time(to),
        scope: last.scope,
        strategy: strategy.id.clone(),
        next: stopped_at.map(store::format_time),
        changes: found,
    };
    Ok(json(StatusCode::OK, &made))
}

/// The shape of a tab over a window: its pods and its score each time
/// either changed, and its deploys.
async fn timeline_over(
    api: &Api,
    scope: derive::Scope,
    environments: &[String],
    from: Timestamp,
    to: Timestamp,
    query: Option<&str>,
) -> Result<Response<Full<Bytes>>, Refusal> {
    let strategy = api.config.strategy(query_value(query, "strategy").as_deref());
    let mut gathered = timeline::Gathered::over(from, to);
    let (last, stopped_at) = walk(
        api,
        scope,
        environments,
        from,
        to,
        strategy,
        timeline::MOST_MOMENTS,
        |before, after, at| gathered.take(&api.config, before, after, at),
    )
    .await?;

    let made = timeline::Timeline {
        api_version: timeline::TIMELINE_API_VERSION,
        from: store::format_time(from),
        to: store::format_time(to),
        scope: last.scope,
        strategy: last.strategy,
        environments: environments.to_vec(),
        next: stopped_at.map(store::format_time),
        points: gathered.points,
        deploys: gathered.deploys,
    };
    Ok(json(StatusCode::OK, &made))
}

/// How far back there is anything to show, as it is now.
async fn history(api: &Api) -> Result<grid::History, Refusal> {
    Ok(grid::History {
        earliest: api.store.earliest().await.map_err(unavailable)?,
        latest: now_text(),
    })
}

/// The frame around the grid at a moment. `named` says the caller named the
/// moment: everything in the answer is then of that moment, and how far
/// history goes, which is of now, is left out of it.
async fn overview(
    api: &Api,
    at: Timestamp,
    strategy: &config::Strategy,
    named: bool,
) -> Result<Response<Full<Bytes>>, Refusal> {
    let names: Vec<String> = api.config.environments.iter().map(|(name, _)| name.clone()).collect();
    let stood = api
        .store
        .environments_at(&names, at, api.config.out_of_date_after_periods(), false)
        .await
        .map_err(unavailable)?;

    let environments = stood
        .iter()
        .map(|environment| {
            let report = match &environment.state {
                derive::State::Reporting(report) => Some(report),
                _ => None,
            };
            grid::OverviewEnvironment {
                name: environment.name.clone(),
                display_name: api.config.display_name(&environment.name),
                cluster: api
                    .config
                    .environment(&environment.name)
                    .map(|entry| entry.cluster.clone())
                    .unwrap_or_default(),
                cluster_parent: api
                    .config
                    .environment(&environment.name)
                    .and_then(|entry| entry.cluster_parent.clone()),
                state: environment.state.name(),
                version: match &environment.state {
                    derive::State::Reporting(report) => Some(report.environment.version.clone()),
                    derive::State::OutOfDate { version } => version.clone(),
                    derive::State::NoData => None,
                },
                deploying: report.map(|report| {
                    report.deploy.as_ref().and_then(|deploy| deploy.state.as_deref()) == Some("deploying")
                }),
                last_report_at: environment.last_report_at.clone(),
            }
        })
        .collect();

    let mut ids: Vec<String> = api.config.pipelines.iter().map(|pipeline| pipeline.id.clone()).collect();
    if !api.config.unassigned().is_empty() {
        ids.push(config::UNASSIGNED.to_string());
    }
    let mut pipelines = Vec::new();
    for id in ids {
        let made = pipeline_grid(api, &id, at, strategy).await?;
        let (worst_status, workloads) = derive::summary(&api.config, strategy, &made);
        pipelines.push(grid::OverviewPipeline {
            id,
            display_name: made.scope.display_name.clone(),
            description: made.scope.description.clone(),
            ordered: made.scope.ordered,
            environments: made.columns.iter().map(|column| column.environment.clone()).collect(),
            worst_status,
            workloads,
        });
    }

    let made = grid::Overview {
        api_version: grid::OVERVIEW_API_VERSION,
        at: store::format_time(at),
        history: if named { None } else { Some(history(api).await?) },
        strategy: strategy.id.clone(),
        strategies: api
            .config
            .scoring
            .strategies
            .iter()
            .map(|strategy| grid::OverviewStrategy {
                id: strategy.id.clone(),
                display_name: strategy.display_name.clone().unwrap_or_else(|| strategy.id.clone()),
                description: strategy.description.clone(),
                default: strategy.default,
            })
            .collect(),
        statuses: config::STATUSES
            .iter()
            .map(|status| grid::StatusBand {
                id: status,
                band: api.config.scoring.statuses.get(*status).cloned().unwrap_or_default(),
            })
            .collect(),
        environments,
        pipelines,
    };
    Ok(json(StatusCode::OK, &made))
}

/// Two digests compared without stopping at the first difference, so that
/// how long it takes says nothing about how nearly right a token was.
fn same_digest(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |difference, (x, y)| difference | (x ^ y.to_ascii_lowercase())) == 0
}

/// Something a caller sent, made fit to write in the log: nothing that could
/// start a line of its own, and not much of it.
fn for_the_log(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(120).collect()
}

/// One header as the caller sent it, for the log.
fn header_for_the_log(request: &Request<Incoming>, name: &str) -> String {
    request
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(for_the_log)
        .unwrap_or_else(|| "none".to_string())
}

/// Turn away a caller that has not shown it is an environment's agent.
///
/// Whatever was wrong, the caller is told the same thing: nothing. So an
/// answer never says which environments there are, which of them can
/// report, or how nearly right a token was. The log says what happened and
/// who asked, as far as the request said. The address is the one the
/// gateway passed on, and is only as true as the gateway makes it. The
/// token is never written.
///
/// Only agents call this, so the answer is a teapot's. Whatever stands in
/// front of the api refuses with the usual codes, which makes this one a
/// sign that the request got as far as the api.
fn turned_away(request: &Request<Incoming>, environment: &str, why: &str) -> Refusal {
    say(&format!(
        "report refused: {why}; environment asked for: {}; caller: {}; agent: {}",
        for_the_log(environment),
        header_for_the_log(request, "x-forwarded-for"),
        header_for_the_log(request, "user-agent"),
    ));
    refuse(StatusCode::IM_A_TEAPOT, "I'm a teapot")
}

/// Take a report from an agent. The agent says which environment it is by
/// the token it presents, and the report has to be for that environment.
async fn ingest(api: &Api, environment: &str, request: Request<Incoming>) -> Result<Response<Full<Bytes>>, Refusal> {
    if api.config.environment(environment).is_none() {
        return Err(turned_away(&request, environment, "not an environment the dashboard expects"));
    }
    let Some(wanted) = api.digests.get(environment) else {
        return Err(turned_away(&request, environment, "the dashboard holds no token digest for it"));
    };
    let presented = request
        .headers()
        .get(hyper::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(|token| store::sha256_hex(token.trim().as_bytes()));
    let Some(presented) = presented else {
        return Err(turned_away(&request, environment, "no token was presented"));
    };
    if !same_digest(&presented, wanted) {
        return Err(turned_away(&request, environment, "the token is not this environment's"));
    }

    let body = Limited::new(request.into_body(), LARGEST_REPORT_BYTES)
        .collect()
        .await
        .map_err(|_| refuse(StatusCode::PAYLOAD_TOO_LARGE, "the report is too large, or did not arrive whole"))?
        .to_bytes();
    let pushed: serde_json::Value = serde_json::from_slice(&body)
        .map_err(|error| refuse(StatusCode::BAD_REQUEST, format!("that is not a report: {error}")))?;
    if let Err(error) = api.schemas.check_report(&pushed) {
        // Said here as well as to the agent: whoever runs the dashboard
        // should not have to go to each agent's log to learn of it.
        say(&format!("refused a report pushed as {}: {error}", for_the_log(environment)));
        return Err(refuse(StatusCode::BAD_REQUEST, error.to_string()));
    }
    let report: report::Report = serde_json::from_value(pushed)
        .map_err(|error| refuse(StatusCode::BAD_REQUEST, format!("that is not a report: {error}")))?;
    if !report.api_version.starts_with("kaptain.org/dashboard-report/1.") {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            format!("the api does not read reports of version {}", report.api_version),
        ));
    }
    if report.environment.name != environment {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            format!("the report is for {}, and was pushed as {environment}", report.environment.name),
        ));
    }

    match api.store.schema_ready().await {
        Ok(true) => {}
        Ok(false) => {
            return Err(refuse(
                StatusCode::SERVICE_UNAVAILABLE,
                "the dashboard's database does not have the schema this api needs yet",
            ));
        }
        Err(error) => return Err(unavailable(error)),
    }
    let outcome = api
        .store
        .ingest(&report, api.config.out_of_date_after_periods())
        .await
        .map_err(|error| {
            // A report whose own time cannot be read is the agent's fault,
            // not the database's.
            if error.to_string().contains("observedAt") {
                refuse(StatusCode::BAD_REQUEST, error.to_string())
            } else {
                unavailable(error)
            }
        })?;
    let said = match outcome {
        store::Ingested::Extended => "unchanged",
        store::Ingested::Began => "changed",
        store::Ingested::Older => "older than one already kept",
    };
    Ok(json(StatusCode::OK, &serde_json::json!({ "kept": said })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_gives_up_its_values() {
        let query = Some("at=2026-12-10T09%3A30%3A00Z&strategy=out-of-sequence-higher");
        assert_eq!(query_value(query, "at").as_deref(), Some("2026-12-10T09:30:00Z"));
        assert_eq!(query_value(query, "strategy").as_deref(), Some("out-of-sequence-higher"));
        assert_eq!(query_value(query, "other"), None);
        assert_eq!(query_value(None, "at"), None);
    }

    #[test]
    fn only_an_answer_about_a_named_moment_may_be_kept() {
        let at = Some("at=2026-12-10T09%3A30%3A00Z");
        assert!(of_the_past(&Method::GET, &["api", "v1", "pipelines", "shop", "grid"], at));
        assert!(of_the_past(&Method::GET, &["api", "v1", "environments", "run-shop-dev", "grid"], at));
        // With no moment it is of now, which moves on.
        assert!(!of_the_past(&Method::GET, &["api", "v1", "pipelines", "shop", "grid"], None));
        assert!(!of_the_past(&Method::GET, &["api", "v1", "pipelines", "shop", "grid"], Some("strategy=default")));
        // An overview of a named moment, too, and not one of now.
        assert!(of_the_past(&Method::GET, &["api", "v1", "overview"], at));
        assert!(!of_the_past(&Method::GET, &["api", "v1", "overview"], None));
        // How far history goes is of now, whatever is sent with it.
        assert!(!of_the_past(&Method::GET, &["api", "v1", "history"], at));
        // The config and anything pushed are not kept.
        assert!(!of_the_past(&Method::GET, &["api", "v1", "config"], at));
        assert!(!of_the_past(&Method::POST, &["api", "v1", "pipelines", "shop", "grid"], at));

        // A window that names its end, of any of the three kinds.
        let window = Some("from=2026-12-10T06%3A00%3A00Z&to=2026-12-10T09%3A30%3A00Z");
        assert!(of_the_past(&Method::GET, &["api", "v1", "pipelines", "shop", "timeline"], window));
        assert!(of_the_past(&Method::GET, &["api", "v1", "environments", "run-shop-dev", "timeline"], window));
        assert!(of_the_past(&Method::GET, &["api", "v1", "pipelines", "shop", "changes"], window));
        assert!(of_the_past(&Method::GET, &["api", "v1", "environments", "run-shop-dev", "changes"], window));
        assert!(of_the_past(&Method::GET, &["api", "v1", "environments", "run-shop-dev", "pods", "web-0", "use"], window));
        assert!(of_the_past(
            &Method::GET,
            &["api", "v1", "environments", "run-shop-dev", "workloads", "Deployment", "web", "use"],
            window
        ));
        // One with no end runs up to now, whatever else it names.
        let open = Some("from=2026-12-10T06%3A00%3A00Z");
        assert!(!of_the_past(&Method::GET, &["api", "v1", "pipelines", "shop", "timeline"], open));
        assert!(!of_the_past(&Method::GET, &["api", "v1", "environments", "run-shop-dev", "pods", "web-0", "use"], open));
        // A window is not about a moment, nor a grid about an end.
        assert!(!of_the_past(&Method::GET, &["api", "v1", "pipelines", "shop", "timeline"], at));
        assert!(!of_the_past(&Method::GET, &["api", "v1", "pipelines", "shop", "grid"], window));
        // Only an environment has use to ask about.
        assert!(!of_the_past(&Method::GET, &["api", "v1", "pipelines", "shop", "pods", "web-0", "use"], window));
    }

    #[test]
    fn a_caller_holds_an_answer_if_it_names_the_tag() {
        let tag = "\"0123abcd\"";
        let sent = |value: &'static str| {
            let mut headers = hyper::HeaderMap::new();
            headers.insert(hyper::header::IF_NONE_MATCH, hyper::header::HeaderValue::from_static(value));
            headers
        };
        assert!(holds(&sent("\"0123abcd\""), tag));
        assert!(holds(&sent("W/\"0123abcd\""), tag), "a tag weakened on the way is still the tag");
        assert!(holds(&sent("\"other\", \"0123abcd\""), tag));
        assert!(!holds(&sent("\"other\""), tag), "the tag of another version or config");
        assert!(!holds(&sent("0123abcd"), tag));
        assert!(!holds(&hyper::HeaderMap::new(), tag));

        // What goes out under a tag says so, and may be kept by the browser alone.
        let marked = kept(json(StatusCode::OK, &serde_json::json!({})), Some(tag));
        assert_eq!(marked.headers()[hyper::header::ETAG], tag);
        assert_eq!(marked.headers()[hyper::header::CACHE_CONTROL], "private, no-cache");
        let plain = kept(json(StatusCode::OK, &serde_json::json!({})), None);
        assert!(plain.headers().get(hyper::header::ETAG).is_none());
        assert_eq!(plain.headers()[hyper::header::CACHE_CONTROL], "no-store");
        let same = not_changed(tag);
        assert_eq!(same.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(same.headers()[hyper::header::ETAG], tag);
    }

    #[test]
    fn what_a_caller_sent_is_made_fit_for_the_log() {
        assert_eq!(for_the_log("run-shop-test"), "run-shop-test");
        assert_eq!(for_the_log("one\ntwo\r\n\tthree"), "onetwothree");
        assert_eq!(for_the_log(&"x".repeat(500)).len(), 120);
    }

    #[test]
    fn digests_are_compared_whole() {
        let digest = store::sha256_hex(b"a token");
        assert!(same_digest(&digest, &digest));
        assert!(same_digest(&digest, &digest.to_uppercase()));
        assert!(!same_digest(&digest, &store::sha256_hex(b"another token")));
        assert!(!same_digest(&digest, "short"));
    }
}
