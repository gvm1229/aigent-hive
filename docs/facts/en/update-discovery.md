---
schema_version: 1
pair_id: update-discovery
topic_slug: update-discovery
language: en
counterpart: ../ko/update-discovery.md
title: "Update Discovery"
summary: "Opt-in update discovery checks once per successful day without installing."
tags: [discovery, update]
aliases: ["Daily update check"]
sources:
  - "repo:crates/hive-cli/src/update_discovery.rs#sha256:e950d5a8b879f7a39a70eb380980fe843454dc6c47c8856437bdaeb0a350b11b"
links: [global-onboarding, test-distribution]
reviewed_revision: "git:bd6d9249b8641590269d32deb97d13b2816ba75e"
status: active
---

# Update Discovery

Daily update discovery is explicit opt-in. A successful check throttles the next registry
request for 24 hours; offline or malformed results write no success time and retry in the next
host session. When the record cannot be written, or an interrupted replacement of it is left, the
check still answers, writes no success time and so does not throttle. A test install compares with the npm test release and reports its full version
with the test number. Discovery reports availability but never installs.
