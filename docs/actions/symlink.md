# `symlink`

Links a destination to one file or directory of the repository.

```text
[<id>:] symlink <source> <dest>
```

| Parameter | How to write it | Description |
| --- | --- | --- |
| Source (`source`), required | 1st value | What the link leads to: a [repository path](../repoformat.md#sources-and-destinations). |
| Destination (`dest`), required | 2nd value | Where the link goes, exactly. A [template](../variables.md#templates); `~` is the home. |

Any action also takes an ID, a group, and a condition: see
[common action fields](../repoformat.md#actions).

```conf
[actions]
zshrc: symlink shell/zshrc ~/.zshrc
```

The shared [path rules](../repoformat.md#sources-and-destinations), [destination policy](../safety.md#replacing-what-is-already-there),
and [source-containment check](../safety.md#installing-into-what-you-install-from) apply.

Symlink actions require Unix. On unsupported platforms, the action fails by type
before inspecting its destination; it never substitutes a copy.
