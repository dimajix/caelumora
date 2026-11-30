# 637 — Every kind carries the store's bookkeeping in fields and methods of its own

**Status:** done
**Type:** refactoring
**Priority:** medium
**Area:** Persistence
**Epic:** [632](632-epic-architecture-of-the-core.md)
**Summary:** `Stored` asks every kind for six methods of the store's bookkeeping - deletion mark, revision, purge flag -, which each of 15 kinds implements alike over three fields of its own, so that every new concern of the store touches every kind and plugin.

## The problem

`Stored` (`caelumora-domain/src/store/mod.rs:254-273`) requires `deleted`, `set_deleted`,
`revision`, `set_revision`, `purging`, `set_purging`; 21 implementations carry `deleted:
Option<Removal>`, `revision: Revision` and `purging: bool` with their serde attributes. `Document`
copies the values again (`caelumora-store/src/documents.rs:57-86`, built twice by `of` and
`read`), and `Deleted<T>` carries the mark a third time (`caelumora-store/src/lib.rs:99-116`).
STORAGE.md says "the mark is the storage's, not a field of the kind's", which the code contradicts.

Every new concern of the store fanned out: issue
[492](492-a-document-is-written-under-two-locks.md) touched 70 files, issue
[498](498-the-mark-of-a-participant-who-left-says-whether-it-is-purged.md) added the same 13 lines
to 13 kinds; 456, 469 and 478 alike.

## Why it matters

The width of a change of the store is the number of kinds, plugins included.

## Decided

With the maintainer on 2026-11-29 (answer 11 of the architecture review): **step A only**. Each
kind holds one field `record: Record` (revision, removal, purging), flattened so that the stored
form does not change; `Stored` asks `record()` and `record_mut()`. The record travels with the
document through read-modify-write, as the revision check needs - the entity is not freed of it
(step B was weighed and not chosen: every load and write would have to carry the record beside
the entity). `Deleted<T>` stays, the typed promise of a mark, read from the record.

## Considerations

- `unique_name` and `address` boilerplate can fold into defaults at the same time (every `Scoped`
  kind writes `Some(self.scoped_name())`, every `NoEntity` kind `self.id()`).
- STORAGE.md says "the store's record travels with the document, in one field the store owns".

## Done when

- The store's bookkeeping is one `Record` per kind, asked by two methods of `Stored`; no stored
  data changes; STORAGE.md describes it.

## History

- **2026-11-29** — Opened from the architecture review of the core
  ([work/2026-11-29-architecture-review.md](../work/2026-11-29-architecture-review.md), T1.1),
  with the maintainer's answer to its question 11.
- **2026-11-30** — Done. Decided with the maintainer: the type is named
  `StoreRecord`, not `Record`, since "record" names the record of what happened in the review's
  vocabulary (`Recorded`, `AgentRecord`); its fields are private, with `deleted`, `set_deleted`,
  `revision`, `set_revision`, `purging` and `begin_purge` (was `Stored::set_purging`); `Stored`
  asks `record()` and `record_mut()` and offers no defaults that read the record again. Each kind
  holds it as `#[serde(flatten)] pub record`, the stored form unchanged
  (`a_record_is_stored_as_three_fields`, `a_kind_stores_its_record_among_its_fields`);
  `Document::of` and `Document::read` share one constructor. The defaults for `unique_name` and
  `address` were left out: Rust cannot write them as defaults of `Stored` - one depends on
  `Scoped`, the other on `Within` - without specialization.
