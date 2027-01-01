# `create-dir`

Creates one directory where nothing is.

```text
[<id>:] create-dir <dest>
```

| Parameter | How to write it | Description |
| --- | --- | --- |
| Destination (`dest`), required | 1st value | The directory to create. A [template](../variables.md#templates); `~` is the home. |

Any action also takes an ID, a group, and a condition: see
[common action fields](../repoformat.md#actions).

```conf
[actions]
create-dir ~/.local/share/zsh-plugins
```

It is for a directory whose contents come from somewhere else: a plugin root
another tool clones into, or a cache a program expects to find already there.

`dest` follows [Sources and destinations](../repoformat.md#sources-and-destinations). Missing
directories and parents are created; existing directory contents are preserved.
The [directory-container policy](../safety.md#directory-containers) specifies
symlink handling and what happens to a non-directory in the way.

Every platform batfiles builds for creates directories, so unlike the two
symlink actions there is no platform on which this one is refused by name.
