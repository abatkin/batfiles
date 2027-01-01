# `git-clone-list`

Clones every repository that a list names, under one directory.

```text
[<id>:] git-clone-list <source> <dest-dir>
```

| Parameter | How to write it | Description |
| --- | --- | --- |
| Source (`source`), required | 1st value | The list: a [repository path](../repoformat.md#sources-and-destinations) to a file in the [clone list format](../repoformat.md#the-clone-list-format). |
| Destination directory (`dest-dir`), required | 2nd value | The directory the clones are made in. A [template](../variables.md#templates); `~` is the home. |

Any action also takes an ID, a group, and a condition: see
[common action fields](../repoformat.md#actions).

```conf
[actions]
zsh-plugins: git-clone-list manifests/zsh-plugins.txt ~/.oh-my-zsh/custom/plugins
```

Each entry's repository is passed to Git unchanged, regardless of where the list lives. Diagnostics identify the
list by its declared source, including any remote qualifier.

Selected lists must exist during [preparation](../cmdline.md#clone-list-preparation).
The destination container is created even for an empty list. Entries run in
list order with `git-clone` behavior and [entry-specific failures](../cmdline.md#clone-list-entry-failures).
An entry with an ID, as in `p10k: <repository>`, can be [addressed](../cmdline.md#addresses) individually.
