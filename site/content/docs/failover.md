+++
title = "Failover"
description = "Run fmsd monitor on three nodes that share one journal: the loss of one node costs a few seconds, loses no decision and sends no order twice."
weight = 14

[extra]
seo_title = "Failover for § 14a control on three nodes"
group = "operate"
+++

A single `fmsd monitor` stops deciding when its machine fails. Limits already sent end at their own end time, and nothing answers a new overload until the process is back. With `--cluster FILE`, three nodes share one journal, and another node takes over within seconds.

## What the group guarantees

| When | Then |
|---|---|
| One of three nodes fails | Another node leads after about five seconds. It has every measurement, decision, order and answer that counted. |
| The leader fails after an order left, before the answer | The new leader repeats the order and names the first transaction as `initialTransactionId`. The MSB recognises the same order. |
| The MSB answers during the change | It gets a 202 only once a majority has kept the answer, otherwise a 503, and delivers again. |
| A node is cut off from the others | It decides nothing and sends nothing. |
| Two of three nodes fail | Nobody decides or sends. Limits already sent end at their own end time. The nodes go on by themselves once two of them see each other. |

The journal holds the ordered inputs: measurements, decision ticks and the receipts of each order. A row counts once a majority has it on disk. Every node runs the same decision core on the same rows and so writes the same evidence log with the same head. The evidence records and their hash chain are those of a single node.

## Rehearse it

The lab makes three nodes on loopback with 24-hour identities. The group needs a station, as in [Live feeder telemetry](@/docs/telemetry.md#follow-an-overload-in-the-lab).

```sh
read -rs FMS_REVIEW_TOKEN && export FMS_REVIEW_TOKEN    # the desk password
target/release/fms-lab cluster-identities --out nodes
target/release/fms-lab iec104-station --port 24040 --hold-secs 600 &
target/release/fmsd example telemetry-model --out model.json
target/release/fmsd example telemetry-map --out points.json
node() { target/release/fmsd monitor --model model.json --map points.json \
  --station 127.0.0.1:24040 --cluster "nodes/node-$1/cluster.json" --port "878$1" "${@:2}"; }
node 2 & node 3 &
node 1 --form-cluster
```

Stop node 1 with Ctrl-C and watch the desks on ports 8782 and 8783: one of them reads **Node 2 of 3 · leading** or **Node 3 of 3 · leading**, the other **Standby**.

## Set up three machines

Give each node its own `cluster.json`. The files differ in `node`, `data`, `listen` and `tls_dir`; `members` is the same everywhere.

```json
{
  "node": 1,
  "data": "/var/lib/fmsd/north",
  "listen": "10.0.0.1:9441",
  "tls_dir": "/etc/fmsd/north",
  "members": {
    "1": "fms-1.example.de:9441",
    "2": "fms-2.example.de:9441",
    "3": "fms-3.example.de:9441"
  }
}
```

- **Number of nodes.** Three nodes outlive the loss of one, five the loss of two. An even number is refused, because it adds a machine and no safety. Put the nodes where they do not fail together; with two sites, the site that holds the majority must survive.
- **Identities.** `tls_dir` holds `ca.pem`, `cert.pem` and `key.pem` (`chmod 600`). Use an issuer for this group alone. Each certificate names its node's host in `members` and serves both directions of TLS 1.3. A caller without a certificate of this issuer that names a member is refused.
- **The same commissioning.** Give every node the same model, point map, `--msb` file and fmsd version; only its last number may differ, so that an update can go node by node. A node with another one is refused by name. The clocks of all nodes need NTP.
- **Form the group once.** Start the other nodes, then one node with `--form-cluster`. The option has no effect afterwards, so it can stay in the unit file of that one node. Never give it to two nodes.
- **The recording** is the directory `recording` in each node's `data`, so `--recording` is not needed. A node that starts again goes on from it and reads only the rest from the journal. [Recording](@/docs/telemetry.md#recording)

### Reach the leader

Only the leader reads the station and opens `callback.listen` for the MSB. The station must accept a connection from each node. The MSB must reach whichever node leads: put a TCP load balancer in front of the three callback addresses and let it check whether the port is open, or let an address follow the leader. The certificate names `callback.origin`, so all nodes use the same one. Do not end TLS on the load balancer; fmsd checks the MSB's certificate itself.

### Watch it

| Metric | Alarm when |
|---|---|
| `fms_cluster_leading` | the sum over all nodes is not 1 for a minute |
| `fms_cluster_spare_nodes` | the leader reports 0: the next failure stops all decisions |

`/readyz` is 503 while a node knows no leader. The desk names the leading node and how many nodes may still fail.

## Replace a machine

1. Stop the remaining nodes, give each the new `members` and start them again. In `members`, the new machine replaces the lost node under a **new number**. Never use a number again: the old journal under it has already voted.
2. Start the new machine with an empty `data` directory and without `--form-cluster`. It receives the whole journal from the others, however long it is.
3. Wait until `fms_cluster_spare_nodes` is 1 again.

## Update to a version that decides otherwise {#renew-the-journal}

A group's journal belongs to one way of deciding. A version that decides otherwise refuses it and says so. Give the group a new journal that goes on from its recording:

1. Stop all nodes with SIGTERM and update fmsd on each. Limits in force stay in force and keep their end.
2. Find the node with the most rows: the first line of its last file in `recording` states them as `start.position.rows`. Replace `recording` on the other nodes with a copy of that directory.
3. Delete `journal` in every `data`, but never `recording`.
4. Start the nodes, that one with `--form-cluster`. The group goes on with the same evidence log. A node whose recording is not the same is refused by name.

## Limits

- If a leader stands still for seconds while a request is on its way, that one request can still reach the MSB after another node has taken over. It carries the same order, so the MSB sees a repetition.
- `fmsd market` and the webhooks of `fmsd serve` run on one node each. Their senders deliver again after a failure.
