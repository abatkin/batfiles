# `copy`

Copies one file or directory to a destination where nothing is, or keeps the
copy there current.

```text
[<id>:] copy <source> <dest> [include=<glob>] [exclude=<glob>] [trigger=<trigger>]
```

| Parameter | How to write it | Description |
| --- | --- | --- |
| Source (`source`), required | 1st value | The file or directory to copy: a [repository path](../repoformat.md#sources-and-destinations). |
| Destination (`dest`), required | 2nd value | Where the copy goes, exactly. A [template](../variables.md#templates); `~` is the home. |
| Include | `include=` | A glob or list: the entries of a directory source to copy. Without it, every entry. See [entry filters](../repoformat.md#entry-filters). |
| Exclude | `exclude=` | A glob or list: the entries of a directory source not to copy. |
| Trigger | `trigger=` | When the destination is checked; see [triggers](../triggers.md#triggers). Defaults to `missing`, which seeds only a vacant one. |

Any action also takes an ID, a group, and a condition: see
[common action fields](../repoformat.md#actions).

```conf
[actions]
gitconfig-local: copy seed/gitconfig.local ~/.gitconfig.local
```

Installs an editable copy of a file or directory, under the
[seed policy](../safety.md#seeds-do-not-replace-and-so-do-not-refuse): editing it
does not change the repository, and later runs keep it. Another
[trigger](../triggers.md#what-a-due-file-action-does), such as `always`,
compares and refreshes it instead. A directory is installed whole, never merged;
use `copy-dir` to seed missing children.
[Refresh](../safety.md#refreshing-seeds) also replaces the whole tree.
Paths, [permissions](../safety.md#installed-permissions), and
[containment](../safety.md#installing-into-what-you-install-from) follow shared rules.

Only regular files and directories may occur within the copied tree; nested
symlinks, sockets, FIFOs, and devices fail naming the path. The source itself
may resolve through a symlink.

[Filters](../repoformat.md#entry-filters) match paths relative to `source` at any depth.
Unselected entries are not inspected, so an excluded symlink does not fail.
Selecting nothing seeds an empty directory. Filters on a file source fail,
regardless of the destination. Selection reads the source of a due action in
both modes before considering the destination; refresh compares against the
filtered tree.
