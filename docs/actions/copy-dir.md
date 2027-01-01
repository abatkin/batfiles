# `copy-dir`

Copies each direct child of a directory into one destination directory.

```text
[<id>:] copy-dir <source-dir> <dest-dir> [dot-prefix=true] [include=<glob>]
  [exclude=<glob>] [trigger=<trigger>]
```

| Parameter | How to write it | Description |
| --- | --- | --- |
| Source directory (`source-dir`), required | 1st value | The directory whose direct children are copied: a [repository path](../repoformat.md#sources-and-destinations). |
| Destination directory (`dest-dir`), required | 2nd value | The directory the copies are made in, created if it is missing. A [template](../variables.md#templates); `~` is the home. |
| Dot prefix | `dot-prefix=` | `true` adds a leading `.` to each installed name. Defaults to `false`. |
| Include | `include=` | A glob or list: the entries under the source directory to copy, at any depth. Without it, every entry. See [entry filters](../repoformat.md#entry-filters). |
| Exclude | `exclude=` | A glob or list: the entries under the source directory not to copy, at any depth. |
| Trigger | `trigger=` | When each child's destination is checked; see [triggers](../triggers.md#triggers). Defaults to `missing`, which seeds only vacant ones. |

Any action also takes an ID, a group, and a condition: see
[common action fields](../repoformat.md#actions).

```conf
[actions]
seeds: copy-dir seed ~ dot-prefix=true
```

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
