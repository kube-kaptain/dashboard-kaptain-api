#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Copyright (c) 2025-2026 Kaptain contributors (Fred Cooke)
#
# What the integration checks run on. Sourced by run and by every check, on
# the host, so nothing here that bash 3.2 does not have.
# shellcheck disable=SC2034 # Every one of these is read by what sources this

# Where the api answers, on this machine alone.
PORT="${INTEGRATION_PORT:-8871}"

# The schema image. It is the database as well: it is built on the database's
# own image, so the one image runs the server, applies the migrations, and
# has the psql the checks look into the tables with.
SCHEMA_IMAGE="${INTEGRATION_SCHEMA_IMAGE:-ghcr.io/kube-kaptain/dashboard/dashboard-kaptain-db-schema:1.5}"

# The api image under test. Left empty, it is the one the last build here
# made for this machine's kind of processor, which that build wrote down.
API_IMAGE="${INTEGRATION_API_IMAGE:-}"

# true leaves the database and the api up when a check ends, with what the
# check put in them, to be asked things by hand. "run down" removes them.
KEEP="${INTEGRATION_KEEP:-false}"

# What "run measure" fills the database with: one environment of so many
# Deployments of two pods each, reporting every minute for so many days, with
# a change of state every so many minutes. And the memory the api is held to
# while it is asked, as a container runtime takes it (256m, say), or none.
MEASURE_DEPLOYMENTS="${INTEGRATION_DEPLOYMENTS:-40}"
MEASURE_DAYS="${INTEGRATION_DAYS:-7}"
MEASURE_EVERY="${INTEGRATION_EVERY:-10}"
MEASURE_LIMIT="${INTEGRATION_LIMIT:-}"
