---
authors: André Ahlert <andre@aex.partners>
state: published
---

# RFD 3 Reconciliation: declarative convergence and idempotence

## Summary

The reconciliation loop is the core of the control plane. It does not issue
imperative commands. It reads the desired state and the observed state,
computes the gap, and applies the actions that close it. This RFD describes one
pass, the idempotence property it must hold, and why the pass is structured the
way it is.

## One pass

`reconcile` is a single function over the store. It is deliberately plain: no
async, and no clock except the `now` passed into it. That is what makes it
testable without a server and safe to run both on a timer and on demand.

A pass does three things, in order:

1. **Reclassify node health** from heartbeat age (see
   [RFD 4](0004-node-health-and-failure-detection.md)).
2. **Evict** workloads off nodes that have just gone offline, failing each one
   and unbinding it from its lost node.
3. **Place** workloads that need a node: every `Pending` workload, and every
   workload that was evicted this pass and now has nowhere to be.

The order is not arbitrary. Eviction runs before placement so that a workload
knocked off a dead node can be placed onto a healthy one *in the same pass*,
rather than waiting a full interval to be noticed as unplaced.

## Idempotence

The loop must be idempotent: running `reconcile` twice with no change in
between has to make the second run a no-op. This is the property that makes a
control loop safe to run on a timer forever.

Tessera gets it structurally. Every action the pass takes is conditioned on a
gap that the action itself closes. Placing a `Pending` workload moves it to
`Scheduled`, so the next pass does not see it as pending. Evicting a workload
off an offline node unbinds it, so the next pass does not evict it again. There
is no action whose precondition survives its own effect.

The `ReconcileOutcome` a pass returns counts what it changed, and
`is_noop()` is true exactly when nothing was. Tests assert that a second pass
over an unchanged store is a no-op directly, rather than trusting the argument
above.

`unschedulable` is reported but is *not* counted as a change: it is a gap the
pass could not close, with the store left exactly as found. A fleet with a
pending workload and no healthy node is stable, not churning.

## Why a pass, not an event stream

Tessera reconciles by polling the whole state on an interval, not by reacting
to a stream of events. A poll is more work per pass, but it has one decisive
property: it is self-correcting. A missed event is lost forever; a missed poll
is simply caught by the next one. The control plane never has to be right about
*what changed*, only about *what is*. For a system whose entire purpose is
converging after failure, that trade is the right one.

## The loop around the pass

`run_loop` is the only async in the reconciler: it ticks an interval and calls
`reconcile`. A failed pass is logged and the loop continues, because the next
pass sees the same state and gets another chance. The pass is pure; the loop is
the thin shell that gives it a clock and a heartbeat.
