---
authors: André Ahlert <andre@aex.partners>
state: published
---

# RFD 1 Tessera: a miniature control plane

## Summary

Tessera is a small control plane that schedules workloads across a fleet of
nodes. It exists to demonstrate one idea end to end: a fleet kept converged by
a declarative reconciliation loop rather than by imperative commands. This RFD
states what Tessera is, what it deliberately is not, and how its pieces fit.

## Motivation

Most "run my process on a machine" tools are imperative: a client connects to a
host and says *start this now*. That works until something fails between the
command and the outcome. The command is gone; the discrepancy is not.

A control plane inverts this. The operator declares a *desired state*; the
system continuously observes the *actual state* and does the work to close the
gap. A failure is just another gap the next pass will close. This is the model
behind Kubernetes and behind Oxide's Omicron, and it is the model Tessera
implements at a size one person can read in an afternoon.

## The control plane / data plane split

Tessera has two halves.

The **control plane** (`tessera-control`) owns the desired state. It persists
workloads and nodes, serves the HTTP API, and runs the reconciliation loop. It
never touches a process directly.

The **data plane** (`tessera-agent`) is one agent per node. It registers with
the control plane, heartbeats so the control plane knows it is alive, pulls the
workloads assigned to its node, runs them as local processes, and reports back
what it observes.

The split matters because the two have different failure modes. The control
plane failing should not kill running workloads; an agent failing should not be
mistaken for the workloads themselves failing. Keeping them separate keeps each
failure contained.

```
            desired state  ──┐
                             ├──▶  reconciler  ──▶  actions
            observed state ──┘
```

## Components

Tessera is one Cargo workspace, three binaries and a shared types crate:

| Crate             | Role          | Responsibility                                       |
|-------------------|---------------|------------------------------------------------------|
| `tessera-control` | control plane | HTTP API, store, reconciliation loop                 |
| `tessera-agent`   | data plane    | Heartbeat, run workloads, report observed state      |
| `tesseractl`      | CLI           | Operator client over the HTTP API                    |
| `tessera-types`   | shared        | Domain types and the workload state machine          |

`tessera-types` holds no I/O and no async on purpose: it is the vocabulary all
three binaries speak, and the place the workload state machine is enforced.

## Scope and non-goals

Tessera is a teaching-sized system. It deliberately omits:

- **Containers and images.** A workload is a command line and an environment,
  not an image reference. The executor stays honest and testable.
- **Authentication and multi-tenancy.** Every caller is trusted.
- **A real scheduler.** Placement is least-loaded-node, nothing more.
- **High availability of the control plane.** It is a single process over a
  single SQLite file.

These are not oversights. Each one is a layer that would obscure the one idea
the project is built to show. The decisions that *are* in scope get their own
RFDs: the workload state machine ([RFD 2](0002-workload-state-machine.md)), the
reconciliation loop ([RFD 3](0003-reconciliation-loop.md)) and node health and
failure detection ([RFD 4](0004-node-health-and-failure-detection.md)).
