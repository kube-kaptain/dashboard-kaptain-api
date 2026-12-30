# Dashboard Kaptain Api

The dashboard's API and backend service. It receives reports from environment
agents, stores them, and feeds the data to the UI.


## Secrets

What lets agents in, and the api into its database.

| Token                                   | Description                                           |
|-----------------------------------------|-------------------------------------------------------|
| `DashboardKaptainApi/AgentTokenDigests` | Each environment and the SHA-256 of its agent's token |
| `DashboardKaptainApi/DatabaseUser`      | The database user the api reads and writes as         |
| `DashboardKaptainApi/DatabasePassword`  | Its password                                          |

The digests are one JSON object on one line, environment name as key and digest
as value, for example:

```json
{"run-away":"c7e218591e229ecfa1023699d33821ca3644cf9ffcf319924feeba86b94267f8"}
```

An environment with no digest cannot receive data, but it's columns are still
shown but with either "No data" stripes or "ouf of date" stripes if there was
some data in the past but the digest was removed while keeping the env in the
pipeline config.


## Configuration

| Token                                                       | Default                  | Description                               |
|-------------------------------------------------------------|--------------------------|-------------------------------------------|
| `DashboardKaptainApi/Config`                                | No default, **required** | The dashboard's config, see below         |
| `DashboardKaptainCommon/Hostname`                           | No default, **required** | The host name the dashboard is at         |
| `DashboardKaptainCommon/GatewayNamespace`                   | No default, **required** | The namespace of the Gateway to attach to |
| `DashboardKaptainCommon/GatewayName`                        | No default, **required** | That Gateway's name                       |
| `DashboardKaptainApi/DatabaseHost`                          | `dashboard-kaptain-db`   | The database's Service                    |
| `DashboardKaptainApi/BrowserCaching`                        | `true`                   | Whether a client may cache some responses |
| `DashboardKaptainApi/CpuRequest`                            | `30m`                    | CPU requested                             |
| `DashboardKaptainApi/Memory`                                | `50Mi`                   | Memory requested, and the limit           |
| `DashboardKaptainApi/EphemeralStorage`                      | `60Mi`                   | Scratch disk requested, and the limit     |
| `DashboardKaptainApi/EnvironmentDockerRegistryAndNamespace` | `ghcr.io/kube-kaptain`   | Where the image is pulled from            |

The three `DashboardKaptainCommon` tokens are shared with the standalone UI,
whose route is on the same host name and Gateway. The api has two routes of
its own there: `/api` for the page, and `/api/v1/ingest` for agents.

With `BrowserCaching` at `true`, a response about the past that can no longer
change may be cached by the client that asked, and by nothing in between. The
client still checks with the api before each use. A new api version or a
changed config makes everything cached stale. At `false` nothing is cached:
for where what the dashboard shows is not to be left on the disk of whoever
looked at it.

The config says which environments are expected and the pipelines they form.
How rows are scored can be left out: the api has its own scoring, and a
config need only say what it wants different. It is given as JSON on one
line, and must say `kaptain.org/dashboard-config/1.5`: the api reads that
version and no other.
Its schema and examples are in
[spec-dashboard-kaptain-api](https://github.com/kube-kaptain/spec-dashboard-kaptain-api).
