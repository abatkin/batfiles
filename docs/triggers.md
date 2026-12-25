# Triggers

An action's `trigger` says when it does its work. [`run`](actions/run.md#run)
takes one for its command; [`copy`](actions/copy.md#copy),
[`copy-dir`](actions/copy-dir.md#copy-dir),
[`template`](actions/template.md#template),
[`edit-config`](actions/edit-config.md#edit-config),
[`fetch-file`](actions/fetch-file.md#fetch-file), and
[`fetch-archive`](actions/fetch-archive.md#fetch-archive), the file actions
below, take one for checking their destinations.

```toml
[[actions]]
type = "fetch-file"
id = "theme"
source = "https://downloads.example.com/editor/theme.toml"
dest = "~/.config/my-editor/theme.toml"
trigger = { every = "24h" }
```

An action is [selected](cmdline.md#selecting-what-a-run-does) first, and then
its trigger decides whether it is due:

| `trigger` | The action is due when | Needs `id` |
| --- | --- | :---: |
| `"missing"` | Every run that admits it, for vacant destinations only. The default for file actions but `edit-config`, and a load error on `run`. | no |
| `"always"` | Every run that admits it. The default for `run` and `edit-config`. | no |
| `"bootstrap"` | The run is [`clone`](commands/clone.md#clone) or [`sync --bootstrap`](commands/sync.md#sync) | no |
| `"once"` | It has never [succeeded](#success) | yes |
| `{ every = "24h" }` | It has never succeeded, or its last success is at least that old | yes |
| `{ after = "mise" }`, `{ after = ["mise", "@tools"] }` | It has never succeeded, or a target it names [changed](#what-changed-means) since its last success | yes |

`once`, `every`, and `after` record each success in
[`runs.toml`](state.md#runstoml-action-history), keyed by the action's
[address](cmdline.md#addresses). They need an `id`, and a contributed action
also needs its inclusion to have one, as in `corp.rebuild-cache`. A missing
action `id` is a load error; a missing inclusion `id` fails the run that opens
the inclusion, naming both.

Any other trigger string, an empty `after` list, a table writing both or neither
of `every` and `after`, or an invalid [duration](variables.md#duration-values)
is a load error. A zero `every` behaves like `always` with a record kept.

A trigger that does not fire is not a failure. The action evaluates none of its
[template fields](variables.md#when-a-template-is-evaluated), checks no source,
and downloads nothing; [remotes](remotes.md#materialization) are materialized as
usual. `-v` gives the reason:

```text
run mise-install
not run: nothing it follows changed
```

The reasons are `not a bootstrap run`, `already ran`, `ran 3h ago`, and
`nothing it follows changed`.

## What a due file action does

A vacant destination is always seeded. The trigger decides what happens to an
occupied one:

- `missing` [keeps it](safety.md#seeds-do-not-replace-and-so-do-not-refuse),
  so local edits survive and a deleted seed returns.
- Any other trigger compares it with the source and replaces it if it differs,
  as [`--refresh-content`](safety.md#refreshing-seeds) does, under the run's
  [conflict policy](safety.md#conflicts-and-backups). Content that matches is
  left alone, with no backup.

[`edit-config`](actions/edit-config.md#when-a-value-is-assigned) applies the
same rule to each path it assigns: `missing` assigns the paths an existing file
does not have, and any other trigger every path that differs.

So `trigger = "always"` keeps a generated file current on every sync, and
`trigger = "once"` installs a file that is not put back after you delete it.

## Commands that override a trigger

| Trigger | `sync`, `clone`, `apply-group` | `apply-action` | With `--refresh-content` |
| --- | --- | --- | --- |
| `missing` | Seed vacant destinations | Seed vacant destinations | Compare and refresh occupied ones too |
| `always` | Due | Due | No further effect |
| `bootstrap`, `once`, `every`, `after` | Honor the trigger | Due, whatever the trigger says | No further effect |

[`apply-action`](commands/apply-action.md#apply-action) records a success as
usual. It waives the schedule, not the
[conflict policy](safety.md#conflicts-and-backups), and does not refresh a
`missing` seed. `--refresh-content` never makes an action due.

## Success

| Action | Succeeds when |
| --- | --- |
| `run` | Its command exits 0 |
| `copy`, `template`, `fetch-file`, `fetch-archive` | It installed or replaced its destination, or compared the destination and found a match |
| `edit-config` | It created or edited the file, or read it and found nothing to assign |
| `copy-dir` | Every selected child was installed, replaced, or matched. Adding a child to the source later does not make `once` due again. |

A failure, a dry run, a [skipped conflict](safety.md#conflicts-and-backups), or
a destination `--no-overwrite` kept without comparing is not a success: `once`
and `every` try again on the next run, and `after` stays due.

A success belongs to the action's address. Changing the action's other fields
resets nothing: to make it due again, use `apply-action` or rename the `id`.

## `after` targets

- A bare ID names an action declared earlier in the same manifest: any type,
  including another action with a trigger or an `include-remote`.
- `@id` names a [remote](remotes.md#remotes) the manifest declares, as a
  repository path's `@remote` does. An included manifest cannot name one.

An unknown target, a target declared later, or the action itself is a load
error.

## What "changed" means

A target changed when, in this run, it created, replaced, refreshed, or updated
something:

| Target | Changed when |
| --- | --- |
| Seed and link actions | It installed or replaced at least one node, or created the directory a directory-wide action installs into |
| `edit-config` | It created or edited the file |
| `create-dir` | It created the directory. An existing usable directory is unchanged. |
| `git-clone`, `git-clone-list` | It cloned, or an update moved a checkout to a different commit |
| `run` | Its command ran and succeeded |
| `include-remote` | Any record it contributed changed, by this table |
| File or archive remote | It was fetched or refetched |
| Git remote | It was cloned, or an update moved it to a different commit |

Unchanged, excluded, disabled, skipped, and failed targets are not changes. A
file action that compared its destination and found a match has succeeded, but
not changed. A `copy-dir` that installed one child has changed, even if it
skipped another. Remotes change only in commands that
[materialize](remotes.md#materialization) them: `sync` and `clone`. A target
containing an `always` command changes on every run, so an `after` naming it is
due on every run.

Every change by an action or remote with an ID is recorded in `runs.toml`,
whether or not anything follows it, as is every success under `once`, `every`,
or `after`, each with the [generation](state.md#generations) of the run that
made it. An `after` action is due when a target changed in a later
generation than its last success. A change earlier in the same run, before the
success, is one it has handled. So:

- An action that is disabled, skipped, excluded, or fails, or that a run stops
  before reaching, stays due until a run admits it and it succeeds.
- An action that several changes passed by catches up once.
- A failure during materialization, assembly, or preparation still records the
  remotes and actions that changed before it, so their followers are due once
  the failure is fixed, even though nothing changes on that run.

`core` and `@core` ask different questions when both exist:

```toml
[remotes.core]
type = "git"
url = "https://git.example.com/dotfiles-core.git"

[[actions]]
type = "include-remote"
id = "core"
remote = "core"

[[actions]]
type = "run"
id = "reload"
command = "tmux source-file ~/.tmux.conf"
trigger = { after = "core" }

[[actions]]
type = "run"
id = "rebuild"
command = ["make", "-C", "remotes/core"]
trigger = { after = "@core" }
```

`reload` runs when something the inclusion installed changed; `rebuild` when
the remote's checkout moved, whether or not anything it installs changed.

Following a remote is what makes an upgrade run: a file remote fetched again
for a new release changes the remote, while the symlink to it reports
unchanged.

```toml
[vars]
mise_version = "2026.6.0"

[remotes.mise]
type = "file"
url = "https://github.com/jdx/mise/releases/download/v${vars.mise_version}/mise-v${vars.mise_version}-${facts.os}-${facts.arch}"
executable = true

[[actions]]
type = "symlink"
id = "mise"
source = "@mise"
dest = "~/.local/bin/mise"

[[actions]]
type = "run"
id = "mise-install"
command = ["~/.local/bin/mise", "install"]
trigger = { after = "@mise" }
```

## Dry runs

A [dry run](cmdline.md#dry-run-behavior) launches no command, downloads no
action content, and leaves `runs.toml` untouched. A due action reports what it
would do. An `after` action that nothing has made due since its last success
reports what would, without evaluating its fields, because a dry run does not
know what its targets would change:

```text
run mise-install: would run if `@mise` changes
```

Other triggers that do not fire report their usual reason.
