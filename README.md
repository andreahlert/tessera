# Tessera

A small control plane. Tessera schedules workloads (processes / containers)
across a fleet of nodes, splitting a **control plane** from a **data plane**,
and keeps the fleet converged through a **reconciliation loop** rather than
imperative commands.

The name: a *tessera* is a single tile in a mosaic. Every node and every
workload is one tile; the control plane assembles the whole picture.

## Model

Tessera does not tell nodes what to do step by step. The user declares a
**desired state** (which workloads should exist). Agents on each node report an
**observed state**. A reconciler diffs the two and emits the actions that close
the gap: schedule a pending workload, reschedule a workload off a dead node,
stop a workload that was removed.

The loop is idempotent. Running it twice yields the same result as running it
once.

```
            desired state  ──┐
                             ├──▶  reconciler  ──▶  actions
            observed state ──┘
```

## Components

Three binaries, one Cargo workspace:

| Crate             | Role        | Responsibility                                            |
|-------------------|-------------|-----------------------------------------------------------|
| `tessera-control` | control plane | HTTP API, SQLite store, reconciliation loop             |
| `tessera-agent`   | data plane  | Runs on each node: heartbeat, executes workloads, reports |
| `tesseractl`      | CLI         | `apply` / `get` / `describe` / `delete` against the API   |
| `tessera-types`   | shared      | Node and workload types, the workload state machine       |

## Workload lifecycle

A workload moves through an explicit state machine. Invalid transitions are
rejected, not silently applied.

```
Pending ─▶ Scheduled ─▶ Provisioning ─▶ Running
                             │             │
                             ▼             ▼
                          Failed ◀───▶  Stopping ─▶ Stopped
```

## Status

Work in progress. See `docs/rfd/` for the design records behind each decision.

## Building

```sh
cargo build
cargo nextest run   # or: cargo test
```

## License

MPL-2.0.
