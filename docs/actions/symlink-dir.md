# `symlink-dir`

Links each direct child of a directory of the repository into one destination
directory.

```text
[<id>:] symlink-dir <source-dir> <dest-dir> [dot-prefix=true] [include=<glob>]
  [exclude=<glob>]
```

| Parameter | How to write it | Description |
| --- | --- | --- |
| Source directory (`source-dir`), required | 1st value | The directory whose direct children are linked: a [repository path](../repoformat.md#sources-and-destinations). |
| Destination directory (`dest-dir`), required | 2nd value | The directory the links are made in, created if it is missing. A [template](../variables.md#templates); `~` is the home. |
| Dot prefix | `dot-prefix=` | `true` adds a leading `.` to each installed name. Defaults to `false`. |
| Include | `include=` | A glob or list: the children to link. Without it, every child. See [entry filters](../repoformat.md#entry-filters). |
| Exclude | `exclude=` | A glob or list: the children not to link. |

Any action also takes an ID, a group, and a condition: see
[common action fields](../repoformat.md#actions).

```conf
[actions]
rcfiles: symlink-dir files ~ dot-prefix=true
```

Each direct child is linked, in sorted order, without descending into
directories: a `config/` child becomes one link to everything below it. Adding a
source child requires no manifest change.

`source-dir` and `dest-dir` follow the [path rules](../repoformat.md#sources-and-destinations).
The destination is a [directory container](../safety.md#directory-containers);
each child follows the [symlink policy](../safety.md#replacing-what-is-already-there).
The [containment check](../safety.md#installing-into-what-you-install-from) runs
before creating the container or enumerating children. Child failures follow
[execution failures](../cmdline.md#execution-failures).

- `dot-prefix` fails on an already-dotted child, naming it.
- An empty source still creates `dest-dir`; `-v` reports no children.
- A source that is not a directory fails.
- Unsupported platforms fail before reading the source directory, as for `symlink`.

[Filters](../repoformat.md#entry-filters) match direct child names before `dot-prefix`.
Patterns containing `/` are load errors. Unselected destinations are untouched;
selecting no children still creates `dest-dir` and reports that fact at `-v`.
