# `git-clone`

Clones one Git repository at a destination, and keeps it up to date there.

```text
[<id>:] git-clone <source> <dest> [ref=<ref>]
```

| Parameter | How to write it | Description |
| --- | --- | --- |
| Source (`source`), required | 1st value | The repository for Git to clone, not a repository path. A [template](../variables.md#templates). |
| Destination (`dest`), required | 2nd value | The clone directory, exactly. A [template](../variables.md#templates); `~` is the home. |
| Ref | `ref=` | The [branch, tag, or commit](#ref-following-one-branch-tag-or-commit) to follow. A [template](../variables.md#templates), never empty. |

Any action also takes an ID, a group, and a condition: see
[common action fields](../repoformat.md#actions).

```conf
[actions]
oh-my-zsh: git-clone https://github.com/ohmyzsh/ohmyzsh.git ~/.oh-my-zsh
```

`source` is passed unchanged to Git: HTTPS, SSH/scp-style, `git://`, or a local
path. Only empty sources are rejected by the manifest; repository path rules
do not apply. `dest` follows the shared [destination syntax](../repoformat.md#sources-and-destinations).

Batfiles uses Git from `PATH` with the [documented environment](../environment.md#variables-passed-on-to-git).
It does not initialize or update submodules; use
`git submodule update --init --recursive` if needed.

## `ref`: following one branch, tag, or commit

Without `ref`, a clone follows its current branch and updates from its upstream.
With `ref`, every run fetches all remotes, then resolves the requested target:

1. For a valid branch name, search remote-tracking branches, preferring `origin`.
   Check out a local branch of that name, create tracking when needed, and
   fast-forward on later runs.
2. Otherwise resolve a tag, commit, full `refs/…` name, or expression such as
   `main~1`, and check it out detached. `HEAD` is resolved this way too.
3. An unresolved ref fails naming the request. A detached checkout already at
   the requested object is unchanged.

[Git updates](../safety.md#git-updates) defines worktree protection and failure
handling. [Clone validation](../safety.md#clone-validation) defines usable existing
checkouts; other destinations are [conflicts](../safety.md#conflicts-and-backups).
Existing clones retain their configured remotes.
