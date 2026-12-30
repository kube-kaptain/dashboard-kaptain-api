# Integration Checks

The api runs as it is shipped, in its image, against a real PostgreSQL with
the schema the schema image applies, and is reported to and asked things over
HTTP.

The unit tests in `src/rust` work out grids, changes and timelines from
reports held in memory. That is fast and is part of the build, but nothing in
it is a database, a query, a header or a start. Whether a migration and the
api agree about a table, what a report does to the rows, what a browser is
told it may keep, and what the api says when its schema is not there yet:
these checks are where that is found.

They are not part of the build. Run them by hand when a change touches what
the api stores, what it answers, or how it starts.


## What It Needs

- `podman` or `docker` on the host. Set `CONTAINER_RUNTIME` to choose between
  them.
- `curl`, `jq` and `check-jsonschema` on the host. The checks ask the api
  with the first, read its answers with the second, and hold them to the
  spec's schemas with the third.
- An api image to check. By default it is the one the last `kaptain build`
  here made, so build first. Name another in `INTEGRATION_API_IMAGE`.
- The schema image, pinned in `config.bash` and pulled on first use. It is
  the database as well: it is built on the database's own image, so the one
  image runs the server, applies the migrations, and has the `psql` the
  checks look into the tables with.

Nothing is installed for any of this, on the host or in the repo.


## Running It

From the root of the repo:

```bash
# Every check, each on a database and an api of its own
src/integration/run

# One check, or a few, by name, with or without the number in front
src/integration/run use
src/integration/run 30-grid browser-caching

# Days of history written into a database, and the memory each call reaches
src/integration/run measure

# The unit tests alone, with no network, in the image a build compiles in
src/integration/run unit
```

It exits 0 when everything passed and 1 when anything did not.

A full run of the checks takes about a minute. The first is longer by however
long the schema image takes to pull.

Each check prints `PASS` or `FAIL`, how long it took, and how many things it
held the api to. A failed one prints what did not hold, what it got instead,
and the end of the api's log. Some print figures as well, which are for
reading and are not a pass or a fail:

```
PASS  10-schema (12s, 24 held)
      the schema is at 0003-disk-readings
PASS  20-reports (4s, 23 held)
PASS  30-grid (9s, 30 held)
PASS  40-use (6s, 43 held)
PASS  50-changes-and-timeline (6s, 31 held)
PASS  60-browser-caching (13s, 69 held)
      the tag: "5a9703786fc0460ed0215607f126788b"
PASS  70-retention (6s, 9 held)

7 check(s), 0 failed.
```

`measure` prints a line for each call, asked of an api started afresh so
that the memory reached is that call's:

```
40 Deployments of two pods, 7 days, a change of state every 10 minutes
Kept: 1009 stretches, 806480 readings, each stretch a report of 41224 bytes; the database is 167 MB

overview                                 idle   7604 kB, peak    8672 kB, answered 200 in 0.012127s, 1593 bytes; the api is running
grid, one tab                            idle   7608 kB, peak    8444 kB, answered 200 in 0.041029s, 47129 bytes; the api is running
use, one pod, 7 days                     idle   7612 kB, peak   10456 kB, answered 200 in 0.218586s, 104798 bytes; the api is running
timeline, 7 days (a page of it)          idle   7620 kB, peak    9948 kB, answered 200 in 0.396769s, 775 bytes; the api is running
```

Idle is what the api held before it was asked, and peak the most it has ever
held, both by its own process's account. They move a little from run to run,
so read them across a few. To hold the api to a memory limit while it is
asked, as a pod's limit would:

```bash
INTEGRATION_LIMIT=32m src/integration/run measure
```

The end of each line says whether the api was still running after the call.


## What Is Checked

| Check | What it holds the api to |
|---|---|
| `10-schema` | It starts, passes its probes and serves its config with no schema at all, and answers 503 for the rest, saying why. The same with the schema of an earlier release. With its schema and nothing reported, every environment is no data. |
| `20-reports` | Who may report and as what: no token, a wrong one, an environment with none and one not expected are all refused. The same state reported again extends a stretch, a changed state begins one, an older report changes nothing. A pod that stops saying its version keeps the one it had. |
| `30-grid` | The grid and the overview at a moment, for a tab, for one environment and for the unassigned: statuses, order, names, the rule judged by. An earlier moment gives the earlier state. No data before the first report, out of date once quiet too long. |
| `40-use` | Use is kept as readings, apart from state. A pod's and a workload's use over a window, with bounds, in longer spans for a longer window. In the grid, the reading of the moment asked about, with the column saying when it was read and whether that is the moment. A moment reported again replaces its reading. |
| `50-changes-and-timeline` | What changed over a window, moment by moment, and the window's shape as points and deploys, for a tab and for one environment. |
| `60-browser-caching` | An answer about a moment that can no longer change goes out under a tag, and is "not changed", with nothing sent, to a browser that holds it: grids, overviews and windows. Now, a minute ago and the future are kept by nothing. Another version of the api honours no old tag. The setting turns all of it off, and a value that is neither true nor false stops the api. |
| `70-retention` | A report that asks for less history to be kept has the older stretches and readings removed, and history starts later. |

Every answer kept along the way is held to the spec's schema for its kind,
from `src/schemas/dashboard-kaptain-api`, at the version that directory says.

Most checks begin from the same four reports, a minute apart, which
`lib/checks.bash` describes at `usual_reports`. The report they are made from
is `fixtures/report.json`: a copy of the one the agent's own tests build and
hold the agent to. If the agent's changes, copy it across again.


## Working By Hand

```bash
src/integration/run up      # a database and an api with the usual reports, left up
src/integration/run down    # remove them
```

`up` says where the api is, the token to report with, and how to open `psql`
on the database.

To run a check and leave what it made up afterwards, to ask the api about it:

```bash
INTEGRATION_KEEP=true src/integration/run use
```

`run down` when done. A check always starts from nothing, so anything left up
is removed by the next one.


## What Is Kept

Under `kaptain-out/integration/`:

- `<check>.log`: every line the check said, passed or not
- `<check>/`: the answers it kept, by name, the reports it made, and what
  `check-jsonschema` said of each answer
- `measure/` and `unit.log`, from those two

`kaptain-out` is wiped by a build. Copy out anything worth keeping.


## If A Run Was Interrupted

`src/integration/run down` removes the two containers, whose names begin
`dashboard-kaptain-api-integration-`. It is safe to run when nothing is up.


## Settings

In `config.bash`, each with an environment variable to override it for one
run:

| Variable | What it is | Default |
|---|---|---|
| `INTEGRATION_PORT` | Where the api answers, on this machine alone | `8871` |
| `INTEGRATION_SCHEMA_IMAGE` | The schema image, which is the database too | `ghcr.io/kube-kaptain/dashboard/dashboard-kaptain-db-schema:1.5` |
| `INTEGRATION_API_IMAGE` | The api image under test | The one the last build here made |
| `INTEGRATION_KEEP` | `true` leaves the database and the api up when a check ends | `false` |
| `INTEGRATION_DEPLOYMENTS` | For `measure`: how many Deployments, of two pods each | `40` |
| `INTEGRATION_DAYS` | For `measure`: how many days of history | `7` |
| `INTEGRATION_EVERY` | For `measure`: minutes between changes of state | `10` |
| `INTEGRATION_LIMIT` | For `measure`: the memory the api is held to | None |

Move the schema image on when the api comes to need a later migration.


## How It Is Put Together

- `run` is the only thing to run, on bash 3.2 up. It runs each script in
  `checks/` in turn and says how each ended.
- A check is a bash script that sources `lib/checks.bash`, which gives it a
  database, the schema, an api, and a few ways to ask and to say what it
  expects.
- The database is the schema image run as a server, kept in memory and gone
  with its container. The api shares that container's network, as it shares
  a cluster with the database, and reads its config and its secret from
  mounted files as it does in a pod: the config from `fixtures/configmap`,
  the secret written for the run.
- The api and the database run as they do when deployed: read-only, with
  every capability dropped.
- `lib/measure` writes its history straight into the tables. It measures the
  api reading, not the api being reported to.


## Adding A Check

A check is an executable bash script in `checks/`, named with a number to
order it. It runs on the host, so keep it to bash 3.2.

```bash
#!/usr/bin/env bash
# What this holds the api to.
# shellcheck source=src/integration/lib/checks.bash
source "$(dirname "${BASH_SOURCE[0]}")/../lib/checks.bash"

all_up
usual_reports

check "a grid of that morning" "$(code "${BASE}/api/v1/pipelines/shop/grid?at=2026-12-10T09%3A32%3A30Z")" "200"
keep grid.json
check "has three columns" "$(jq -r '.columns | length' "${OUT}/grid.json")" "3"
valid grid grid.json

finish
```

`check` takes what is held to, what it is, and what it is expected to be.
Unlike a test, a check goes on after something does not hold, so one run says
everything that is wrong. `lib/checks.bash` says what the rest do.


## What It Does Not Do

- No agent reports here. The reports are files, pushed with `curl`.
- No UI asks here. What the components do with these answers is checked in
  their own repo, against a stand-in.
- It runs one api. Nothing is checked of several running at once.
- It runs the image for this machine's kind of processor only.
- The database is in memory and small. `measure` says what the api's memory
  does, not what the database's disk does.
