# `copy-dir`

Declares one copy per direct child of a directory, all of them in one
destination directory.

```toml
[[actions]]
type = "copy-dir"
id = "seeds"
source-dir = "seed"
dest-dir = "~"
dot-prefix = true
```

| Field        | Type    | Required | Description                                                          |
|--------------|---------|:--------:|------------------------------------------------------------------------|
| `source-dir` | repository path  |   yes    | The directory whose direct children are copied. |
| `dest-dir`   | [template string](../variables.md#templates)  |   yes    | The directory the copies are made in. Created if it is missing.       |
| `dot-prefix` | boolean |    no    | Prefix each installed name with `.`. Defaults to `false`.             |
| `include`    | glob or list | no  | Entries under `source-dir` to copy, at any depth; absent, every entry. See [entry filters](../repoformat.md#entry-filters). |
| `exclude`    | glob or list | no  | Entries under `source-dir` not to copy, at any depth.                 |
| `trigger` | [trigger](../triggers.md#triggers) | no | When each child's destination is checked. Defaults to `"missing"`, which seeds only vacant ones. |

Each direct child is seeded separately. With the default `missing` trigger, an
occupied child destination is kept, and its siblings are still seeded. Under any
other trigger when due, or `--refresh-content`, an occupied child that differs is a
[conflict](../safety.md#refreshing-seeds): by default it is backed up and replaced.

A directory child is one whole seed; nothing merges into an existing child
directory. Replacing one replaces the whole directory, so files that exist only at
the destination move to the backup with it. The [trigger](../triggers.md#triggers) and its
[success](../triggers.md#success) belong to the action as a whole.

Paths, sorted order, `dot-prefix`, empty/non-directory sources, and destination
containers follow [`symlink-dir`](symlink-dir.md#symlink-dir). Permissions and allowed node
types follow [`copy`](copy.md#copy).

[Filters](../repoformat.md#entry-filters) match paths relative to `source-dir` at any depth,
before `dot-prefix`. A child is seeded if it or something beneath it is
selected, and contains only selected entries. A wholly unselected child's
destination is not inspected. Other filter rules are `copy`'s.

See [common action fields](../repoformat.md#actions) for `id`, `group`, and
conditions.
