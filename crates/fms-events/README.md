# fms-events

The events fms emits about itself, with types: each one's name, `dataschema`,
classification and personal-data category, and its closed JSON Schema. Without features the
crate is `no_std` and has no dependencies, so a station controller can name them too.

```rust
let t = fms_events::find("de.fms.incident.opened").unwrap();
assert_eq!(t.classification, fms_events::Classification::Internal);
```

With the feature `envelope`, `envelope::Envelope` builds a CloudEvent of a declared type on
[cloudevents-kit](https://crates.io/crates/cloudevents-kit): the subject is the partition
key, the classification is never below the type's, and who caused it is named.
`envelope::open_as` reads one within cloudevents-kit's limits and refuses another type, a
missing time or partition key, or a lower classification. Declare your own types the same
way, as `EventType` constants.

[Build a service](https://hupe1980.github.io/fms/docs/build-a-service/)
