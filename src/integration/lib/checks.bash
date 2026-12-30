#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Copyright (c) 2025-2026 Kaptain contributors (Fred Cooke)
#
# What every check has to hand. A check is a script in checks/, run on the
# host by run. It sources this first, brings up a database and an api of its
# own, and says what it expects of them. A thing not as expected is said and
# counted and the check goes on, so one run says everything that is wrong.
#
# Runs on the host (macOS bash 3.2 up): no bash 4 features.
# Sources: do not execute directly.
# shellcheck disable=SC2034,SC2119,SC2120 # Read, and given arguments, by the checks
set -uo pipefail

integration="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="$(cd "${integration}/../.." && pwd)"
# shellcheck source=src/integration/config.bash
source "${integration}/config.bash"

CHECK="$(basename "${0}")"
# Where a check keeps what it was answered, for reading afterwards.
OUT="${INTEGRATION_OUT:-${repo}/kaptain-out/integration}/${CHECK}"
CONTAINER_RUNTIME="${CONTAINER_RUNTIME:-podman}"
DB="dashboard-kaptain-api-integration-db"
API="dashboard-kaptain-api-integration-api"
BASE="http://127.0.0.1:${PORT}"

# The released schemas, as this repo holds them, and the version they are.
SPEC_DIR="${repo}/src/schemas/dashboard-kaptain-api"
SPEC_VERSION="$(cat "${SPEC_DIR}/version")"

# A report as an agent sends it: a copy of the one the agent's own tests
# build and hold the agent to. It is of run-shop-test at 09:30 on the 10th.
REPORT="${integration}/fixtures/report.json"
# The one environment that has an agent token, and the token.
REPORTER="run-shop-test"
TOKEN="a-token-only-for-this-check"

# The database's two users: the one that makes schema changes, and the api's.
SCHEMA_USER="schema_changes_for_this_check"
SCHEMA_PASSWORD="the-schema-user-only-for-this-check"
API_USER="rows_only_for_this_check"
API_PASSWORD="only-for-this-check"

failures=0
mkdir -p "${OUT}"

# <what is held to> <what it is> <what it is expected to be>
check() {
  if [[ "$2" == "$3" ]]; then
    echo "  ok: $1"
  else
    echo "  FAILED: $1 (wanted [$3], got [$2])"
    failures=$((failures + 1))
  fi
}

# A figure worth reading that is not a pass or a fail. run shows these under
# a check that passed.
figure() {
  echo "      $*"
}

# The end of a check: its exit says whether everything held.
finish() {
  if [[ ${failures} -gt 0 ]]; then
    echo "--- the end of the api's log"
    "${CONTAINER_RUNTIME}" logs "${API}" 2>&1 | tail -15
    exit 1
  fi
  exit 0
}

down() {
  "${CONTAINER_RUNTIME}" rm -f "${API}" "${DB}" > /dev/null 2>&1 || true
}

leave() {
  if [[ "${KEEP}" == "true" ]]; then
    echo "      left up: the api at ${BASE}, the database in ${DB}"
  else
    down
  fi
}
trap leave EXIT

sha256_of() {
  if command -v sha256sum > /dev/null 2>&1; then
    printf '%s' "$1" | sha256sum | cut -d' ' -f1
  else
    printf '%s' "$1" | shasum -a 256 | cut -d' ' -f1
  fi
}

# A moment so many seconds ago, as an address takes it.
ago() {
  jq -rn --argjson seconds "$1" '(now - $seconds) | strftime("%Y-%m-%dT%H%%3A%M%%3A%SZ")'
}

# The api image under test.
api_image() {
  if [[ -n "${API_IMAGE}" ]]; then
    echo "${API_IMAGE}"
    return 0
  fi
  local kind
  case "$(uname -m)" in
    arm64 | aarch64) kind="arm64" ;;
    *) kind="amd64" ;;
  esac
  cat "${repo}/kaptain-out/docker-linux-${kind}/config/DockerImageFullUri" 2> /dev/null
}

# A database with nothing in it: the server alone, in a container whose
# network the api shares, so the api's port is published here.
database_up() {
  down
  "${CONTAINER_RUNTIME}" run -d --name "${DB}" -p "127.0.0.1:${PORT}:8080" --read-only --cap-drop ALL --shm-size 256m \
    --tmpfs "/var/lib/postgresql:rw,size=${1:-512m},mode=1777" --tmpfs /var/run/postgresql:rw,size=8m,mode=1777 --tmpfs /tmp:rw,mode=1777 \
    -e POSTGRES_DB=dashboard -e POSTGRES_USER="${SCHEMA_USER}" -e POSTGRES_PASSWORD="${SCHEMA_PASSWORD}" \
    --entrypoint docker-entrypoint.sh "${SCHEMA_IMAGE}" postgres > /dev/null || {
    echo "  FAILED: the database did not start"
    exit 1
  }
}

# Apply the schema, as the schema image's Job does. Any arguments go to the
# container runtime, before the image.
schema() {
  "${CONTAINER_RUNTIME}" run --rm --network "container:${DB}" \
    -e PGHOST=127.0.0.1 -e PGDATABASE=dashboard -e PGUSER="${SCHEMA_USER}" -e PGPASSWORD="${SCHEMA_PASSWORD}" \
    -e API_USER="${API_USER}" -e API_PASSWORD="${API_PASSWORD}" -e IF_NO_DATABASE=fail -e WAIT_SECONDS=60 \
    "$@" "${SCHEMA_IMAGE}" > "${OUT}/schema.log" 2>&1 || {
    echo "  FAILED: the schema was not applied"
    tail -5 "${OUT}/schema.log"
    exit 1
  }
}

# Apply only the migrations named, taken out of the schema image: the schema
# as it stood at an earlier release.
schema_only() {
  local only="${OUT}/only-these-migrations" migration
  mkdir -p "${only}"
  for migration in "$@"; do
    "${CONTAINER_RUNTIME}" run --rm --entrypoint cat "${SCHEMA_IMAGE}" "/migrations/${migration}.sql" > "${only}/${migration}.sql"
  done
  schema -v "${only}:/only-these-migrations:ro" -e MIGRATIONS_DIR=/only-these-migrations
}

# One query, as the schema's user, answered bare.
sql() {
  "${CONTAINER_RUNTIME}" exec -e PGPASSWORD="${SCHEMA_PASSWORD}" "${DB}" psql -h 127.0.0.1 -U "${SCHEMA_USER}" -d dashboard -Atc "$1"
}

# The api's ConfigMap and Secret, as a pod mounts them.
mounts() {
  mkdir -p "${OUT}/secret"
  printf '%s' "${API_USER}" > "${OUT}/secret/database-user"
  printf '%s' "${API_PASSWORD}" > "${OUT}/secret/database-password"
  printf '{"%s":"%s"}\n' "${REPORTER}" "$(sha256_of "${TOKEN}")" > "${OUT}/secret/agent-token-digests.yaml"
}

# Start the api, or start it again: the database keeps what it has. Any
# arguments go to the container runtime, before the image, so a setting can
# be given for one start.
api_up() {
  local image
  image="$(api_image)"
  if [[ -z "${image}" ]]; then
    echo "  FAILED: no api image to check. Build one here (kaptain build), or name one in INTEGRATION_API_IMAGE"
    exit 1
  fi
  mounts
  "${CONTAINER_RUNTIME}" rm -f "${API}" > /dev/null 2>&1 || true
  "${CONTAINER_RUNTIME}" run -d --name "${API}" --network "container:${DB}" --read-only --cap-drop ALL \
    -v "${integration}/fixtures/configmap:/configmap:ro" -v "${OUT}/secret:/secret:ro" \
    -e DASHBOARD_API_DATABASE_HOST=127.0.0.1 -e DASHBOARD_API_VERSION=under-check "$@" "${image}" > /dev/null
  local tries=0
  until curl -sf -o /dev/null "${BASE}/readiness"; do
    tries=$((tries + 1))
    if [[ ${tries} -ge 60 ]]; then
      echo "  FAILED: the api did not start"
      "${CONTAINER_RUNTIME}" logs "${API}" 2>&1 | tail -15
      exit 1
    fi
    sleep 0.5
  done
}

# The api run once to its end, for a start that is expected to fail: what it
# said, on stdout.
api_once() {
  mounts
  "${CONTAINER_RUNTIME}" run --rm --network "container:${DB}" --read-only --cap-drop ALL \
    -v "${integration}/fixtures/configmap:/configmap:ro" -v "${OUT}/secret:/secret:ro" \
    -e DASHBOARD_API_DATABASE_HOST=127.0.0.1 "$@" "$(api_image)" 2>&1
}

api_log() {
  "${CONTAINER_RUNTIME}" logs "${API}" 2>&1
}

# Ask the api: curl's arguments. The answer goes to last.json, and what is
# printed is the status.
code() {
  curl -s -o "${OUT}/last.json" -w '%{http_code}' "$@"
}

# The same, keeping the answer's headers as well, for header to read.
headers() {
  curl -s -D "${OUT}/last.headers" -o "${OUT}/last.json" -w '%{http_code}' "$@"
}

header() {
  grep -i "^$1:" "${OUT}/last.headers" | tr -d '\r' | sed 's/^[^:]*: *//'
}

# Keep the last answer under a name, for a later look or to hold to the spec.
keep() {
  cp "${OUT}/last.json" "${OUT}/$1"
}

# Report as an agent: <token> <environment> <file>. Prints the status.
push() {
  code -X POST -H "Authorization: Bearer $1" -H 'Content-Type: application/json' --data-binary "@$3" "${BASE}/api/v1/ingest/environments/$2/reports"
}

# Hold kept answers to the spec: <document> <kept name ...>
valid() {
  local document="$1" file
  shift
  for file in "$@"; do
    if check-jsonschema --schemafile "${SPEC_DIR}/spec-dashboard-kaptain-api-${document}-${SPEC_VERSION}.json" "${OUT}/${file}" > "${OUT}/validate-${file}.txt" 2>&1; then
      echo "  ok: ${file} is a valid ${document}"
    else
      echo "  FAILED: ${file} is not a valid ${document}"
      head -20 "${OUT}/validate-${file}.txt"
      failures=$((failures + 1))
    fi
  done
}

# A database with the schema and an api, with nothing reported.
all_up() {
  database_up
  schema
  api_up
}

# The reports most checks begin from. The one environment with a token
# reports four times, a minute apart, from 09:30 on the 10th:
#
#   09:30  the report as it is
#   09:31  the same state, with other use: more cpu and memory for one pod,
#          a volume read for it, and use for an orphan's pod
#   09:32  a changed state: that pod has restarted once more
#   09:33  that state again, with the pod left from the earlier revision no
#          longer saying its version
#
# So the api holds two stretches of state, and nine readings of use.
POD="shop-web-new-x2k8q"
OLD_POD="shop-web-old-m4t7z"
usual_reports() {
  local pod='(.units[].workloads[] | select(.name=="shop-web") | .pods[] | select(.name=="shop-web-new-x2k8q"))'
  local old='(.units[].workloads[] | select(.name=="shop-web") | .pods[] | select(.name=="shop-web-old-m4t7z"))'
  jq ".observedAt = \"2026-12-10T09:31:00Z\" | (${pod} | .resources) |= (.cpu.use = 222 | .memory.use = 311000000 | .disk.use = 31457280 | .disk.volumeUse = 4294967296) | (.orphans[] | select(.name==\"debug-shell\") | .pods[0].resources.memory.use) = 1048576" "${REPORT}" > "${OUT}/report-2.json"
  jq ".observedAt = \"2026-12-10T09:32:00Z\" | (${pod} | .restarts) = 5" "${REPORT}" > "${OUT}/report-3.json"
  jq ".observedAt = \"2026-12-10T09:33:00Z\" | (${pod} | .restarts) = 5 | del(${old} | .version)" "${REPORT}" > "${OUT}/report-4.json"
  local file answered
  for file in "${REPORT}" "${OUT}/report-2.json" "${OUT}/report-3.json" "${OUT}/report-4.json"; do
    answered="$(push "${TOKEN}" "${REPORTER}" "${file}")"
    if [[ "${answered}" != "200" ]]; then
      echo "  FAILED: the report ${file} was answered ${answered}, so nothing after it can be checked"
      cat "${OUT}/last.json"
      exit 1
    fi
  done
}
