# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- `GET /health` endpoint for liveness probes.
- `Display` implementation for `WorkloadState`.
- `Default` implementation for `WorkloadSpec`.
- Exponential backoff on agent heartbeat failures.
- Structured tracing spans on all store operations.
- Architecture diagram and observability notes in README.

### Changed
- Improved error context messages in the process executor.
- Expanded rustdoc for API handlers.
- Debug logging for missing store records.

### Security
- Dependabot configuration for automated cargo dependency updates.

## [0.1.0] - 2025-07-05

### Added
- Initial release: control plane, agent, CLI, and shared types.
- SQLite-backed store with in-memory fallback.
- Workload state machine with enforced transitions.
- Reconciliation loop: node health detection, workload placement, eviction.
- HTTP API using Dropshot with OpenAPI generation.
- End-to-end HTTP tests and OpenAPI drift detection.
- GitHub Actions CI for fmt, clippy, test, and OpenAPI diff.
