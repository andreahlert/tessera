---
authors: André Ahlert <andre@aex.partners>
state: published
---

# RFD 2 The workload state machine

## Summary

A workload in Tessera moves through an explicit state machine. The legal
transitions are enforced in one place, in `tessera-types`, and an illegal
transition is a rejected error rather than a silently applied write. This RFD
explains the states, the edges and why the machine is enforced where it is.

## The states

```
Pending ─▶ Scheduled ─▶ Provisioning ─▶ Running
                             │             │
                             ▼             ▼
                          Failed ◀───▶  Stopping ─▶ Stopped
```

- **Pending** — accepted by the control plane, not yet placed on a node.
- **Scheduled** — the reconciler has assigned it to a node; the node's agent
  has not picked it up yet.
- **Provisioning** — the agent has accepted the assignment and is starting the
  process.
- **Running** — the process is up.
- **Stopping** — a stop was requested; the agent is terminating the process.
- **Stopped** — the process exited cleanly or was stopped. Terminal.
- **Failed** — the workload could not run, or its process exited non-zero.

## Who drives the machine

No single actor owns every edge, and that is deliberate.

- The **reconciler** drives `Pending -> Scheduled`: placement is a control-plane
  decision.
- The **agent** drives `Scheduled -> Provisioning -> Running` and the stop and
  failure edges: those reflect what the agent observes of a real process.

Crucially, the agent does not *command* the control plane through the machine.
It reports the state it observes; the control plane advances the workload
toward that observation along legal edges. A report that would rewind the
lifecycle, say `Running` arriving for a workload already `Stopped`, is refused.
This keeps a slow or duplicated report from corrupting state.

## Why enforce it in `tessera-types`

The transition rules live in `tessera-types`, the crate with no I/O, next to
the data they govern, not in the API handler or the store.

If the rule lived in the HTTP handler, the store would still expose a way to
write any state. If it lived in the store, an in-process caller could bypass
it. Putting it on the type means *every* path that mutates a workload, the API,
the reconciler, a future caller not yet written, goes through the same check.
An illegal transition becomes unrepresentable rather than merely discouraged.

## `Failed` is not terminal

`Stopped` is the only terminal state. `Failed` is not: a workload that failed
because its node went offline ([RFD 4](0004-node-health-and-failure-detection.md))
should be rescheduled, not abandoned.

The distinction the reconciler draws is *why* it failed. A workload that failed
with its node still assigned, meaning its own process exited non-zero, stays
put: rescheduling it would just fail again. A workload failed *and* unbound from
its node lost its node, and is eligible for placement again. The `fail` versus
`fail_node_lost` pair on the workload type encodes exactly this difference.
