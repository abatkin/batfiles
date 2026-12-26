# Troubleshooting

Start with verbose output from the command you were running. For a preview:

```sh
batfiles sync --dry-run -v
```

This reports selected roots, actions, and exclusions. Dynamic-variable commands
can still run during dry-run; use `batfiles vars list --no-refresh` to inspect
cached values without running them.

## The command printed nothing

An ordinary `sync` is quiet when it changes nothing. Add `-v` to distinguish
correct destinations from skipped actions. Copies, generated files, and
downloads keep existing destinations; use
[refresh-content](content.md#refresh-deliberately) when you want to replace an
editable seed from its source.

## An action did not run

Check the reason printed at `-v`: a condition, persistent disable, run-only skip,
or inclusion filter may exclude it. Use `vars list --no-refresh` to inspect leaf
values, `vars eval` to evaluate a template or variable among them, and
`sync --dry-run -vv` to inspect values used by opened inclusions.
A condition that cannot be evaluated prints a warning and skips its action,
whether it is written as `when` or `unless`.

Enabling a group does not override its members' conditions. Conversely,
`apply-action` deliberately bypasses the named action's own condition and
persistent disable. See [selection](../cmdline.md#selection-by-command).

## A command did not run

A selected action whose [trigger](../triggers.md#triggers) did not fire prints
`not run:` and the reason at `-v`: `not a bootstrap run`, `already ran`,
`ran 3h ago`, or `nothing it follows changed`. Run it regardless with
`batfiles apply-action --id <id>`. An `after` target counts only what changed in
the run, so a change made outside batfiles does not fire it. A contributed
command that warns about `allow-commands` needs that permission on its remote.

## Batfiles selected the wrong repository

Run from the directory containing `batfiles.toml`, or provide
`--batfiles-dir /path/to/dotfiles`. Discovery does not walk up from subdirectories.
`BATFILES_DIR`, if set, takes priority over discovery. `-v` shows the roots used.
See [locations](../environment.md#location-selection).

## There is something at the destination

The default conflict policy backs up unmanaged content beside its destination.
Use `--no-overwrite` to skip conflicts or `--interactive` to decide
individually. Copied, generated, and downloaded seeds normally keep an occupied
destination without replacing it. See [destination
safety](../safety.md#replacing-what-is-already-there).

Backups have names such as `settings.toml.batfiles-backup-20261006T142233Z`.
To restore one, inspect both versions, move the current destination aside, and
move the chosen backup back to its original name. Disable or change the action
first if the next synchronization would otherwise replace it again. Batfiles
never automatically deletes backups.

## An edit to an installed file was undone

The file's action has a [trigger](content.md#choose-when-a-file-is-checked) other
than `missing`, or is an `edit-config` that assigns the setting you changed. Your
version is in the backup beside the file. To keep local edits, change the value
in the repository, or use `trigger = "missing"`.

Actions with `once`, `every`, and `after` triggers also run again if
[`runs.toml`](../state.md#runstoml-action-history) was deleted.

## A settings file was not edited

[`edit-config`](../actions/edit-config.md#formats) changes nothing when it cannot
be sure of the result. The error names the line or setting:

| Problem | What to do |
| --- | --- |
| A `.json` file has comments or trailing commas | Set `format = "jsonc"` on the action |
| The file is malformed or empty | Correct it, or restore a backup. An empty JSON file needs at least `{}`. |
| The destination is a symlink | Name the file it leads to in `dest`, or remove the link |
| Something on the way to the setting is not an object, such as `null` | Remove or correct it in the file |
| TOML dotted keys, such as `server.port = 1`, write a table you assign whole | Assign the keys inside it by their own paths, or give the table a `[server]` header |
| YAML has an anchor, alias, tag, or merge key | Write the values out, or manage that file whole |
| The file changed while batfiles was working | Close the program that writes it, and sync again |

## A template or expression has no entry for a key

```text
a dictionary has no entry for the key looked up in it
```

An expression such as `data.models[MODEL_PROFILE]` chose a key the table does not
have. Check the variable, and then whether this machine's `data.toml` replaces
the table: it replaces whole top-level keys, so entries it leaves out are gone.

```sh
batfiles vars list
batfiles vars eval '${data.models[MODEL_PROFILE].length}'
```

The first shows the variable's value and where it came from. The second prints
how many entries the chosen list has, or the same error.

`--var` lasts for one command, so neither shows a value the failing command was
given that way. Repeat the option to look up the same key:

```sh
batfiles vars eval '${data.models[MODEL_PROFILE].length}' --var MODEL_PROFILE=worst
```

`vars list` does not take `--var`.

See [replace the lists on one machine](settings.md#replace-the-lists-on-one-machine).

## The preview says its plan is partial

An included remote has not been materialized, so its actions cannot be read.
Review that repository, then use `sync` to fetch it and apply the configuration.
Repeat your preview to see the full set. A partial plan can exit successfully;
it does not mean every potential action was inspected.
See [plan completeness](../cmdline.md#plan-completeness).

## A Git checkout did not update

Read the warning, then inspect that checkout with `git status` and Git's branch
and remote tools. Batfiles preserves local modifications and diverged branches
rather than resetting them. Resolve the Git situation and retry.
A normal `sync` also does not pull the leaf repository itself.
See [Git update policy](../safety.md#git-updates).

## A dynamic value is stale

```sh
batfiles vars list --no-refresh
batfiles vars refresh email
batfiles vars list
```

The first shows cached values and how old they are. The second marks the cached
`email` stale, running nothing; with no names it marks every cached value. The
third captures marked leaf values at once. Use `batfiles sync` instead for
values a run evaluates, including remote ones. A capture that fails keeps the
older value and the mark, warns, and tries again next time. For a remote
variable, the name is `remote-id.name`, not an inclusion's address. See
[refreshing variables](../commands/vars.md#vars-refresh).

## A dynamic value is missing

```sh
batfiles vars list
batfiles sync --dry-run -vv
```

A capture that fails with nothing cached leaves the variable with no value and
prints no warning, since every declaration is resolved, even one nothing reads.
The first command lists the leaf's variables, showing `no value` and why, such
as `command exited with status 127`. A remote's variables appear only in the
second, in the [block](../commands/vars.md#vars-list) of each inclusion that
opens, once the remote has been synced. A condition that reads the variable by
its bare name says the same when it skips its action. See
[cache rules](../state.md#freshness-and-refresh-behavior).

## Another run holds the lock

Wait for the other run using the same cache directory to finish. The presence
of `run.lock` alone does not mean a process holds it; the operating-system lock
is released when the process exits. Do not delete or replace the file while a
run is active. See [run lock](../state.md#run-lock).

## A run failed partway through

Earlier completed work remains. Fix the reported cause and retry; the whole run
is not rolled back. Exit status 0 can still include warnings, including failed
clone-list entries. Read [failure behavior](../cmdline.md#execution-failures)
and [exit statuses](../cmdline.md#exit-statuses) when scripting batfiles.

## Windows says symlinks are unsupported

Symlink actions require Unix. Use copies for Windows where appropriate, or
condition Unix-only actions on host facts. See [machine configuration](machines.md).
