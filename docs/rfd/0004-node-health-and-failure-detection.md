---
authors: André Ahlert <andre@aex.partners>
state: published
---

# RFD 4 Node health and failure detection

## Summary

A node is healthy when its agent is heartbeating and silent when it is not.
Tessera turns silence into a verdict through a two-threshold health policy, and
the reconciler uses that verdict to reschedule workloads off nodes that have
gone away. This RFD describes how health is classified and why there are two
thresholds rather than one.

## Health is observed, never set

`NodeState` has three variants: `Online`, `Unhealthy`, `Offline`. None of them
is ever set directly by an operator. They are *derived* from how recently the
node's agent last heartbeat. Health is an observation, not a setting, so there
is no way for the recorded state and reality to disagree by configuration.

The agent heartbeats on an interval. Each heartbeat stamps an arrival time on
the node record. Classification is a function of the age of that timestamp.

## Two thresholds, not one

`HealthPolicy` carries two durations:

- Silent longer than `unhealthy_after` (default 15s): the node is `Unhealthy`.
- Silent longer than `offline_after` (default 45s): the node is `Offline`.

A single threshold would force one decision to do two jobs. Set it low and a
brief network blip costs a node all of its workloads; set it high and a genuine
failure takes a long time to be acted on.

Two thresholds separate the *suspicion* from the *verdict*. `Unhealthy` is a
grace window: the node is not heartbeating, the reconciler stops scheduling new
workloads onto it, but its existing workloads stay assigned. `Offline` is the
verdict: the node is written off and its workloads are rescheduled elsewhere.
A handful of missed beats is tolerated; a sustained outage is acted on.

The policy enforces `offline_after > unhealthy_after`. If they crossed, a node
would jump straight to `Offline` and the grace window would never apply; the
control plane refuses such a policy at startup rather than behave oddly.

## Clock skew

Classification measures age as `now - last_heartbeat`. If an agent's clock runs
ahead of the control plane's, that heartbeat is stamped in the *future* and the
age is negative. Tessera reads a future timestamp as "just seen": the node is
`Online`. Skew should never cost a node its workloads, and a node beating from
the future is clearly not the failure case the detector is for.

## From verdict to action

The reconciler is what acts on the verdict (see
[RFD 3](0003-reconciliation-loop.md)). On each pass it reclassifies every node,
then for any node that is now `Offline` it evicts the workloads placed there:
each is failed and unbound from the lost node, which makes it eligible for
placement on a healthy node in the same pass.

Only `Online` nodes are schedulable. An `Unhealthy` node receives no new
workloads but keeps the ones it has, which is the whole point of the grace
window: a node that recovers before crossing `offline_after` never lost
anything.
