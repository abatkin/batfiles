# `run`

Runs a command, as often as its trigger says.

```text
[<id>:] run <command> [cwd=<directory>] [env.<name>=<value>]
  [command-timeout=<duration>] [allow-failure=true] [trigger=<trigger>]
```

| Parameter | How to write it | Description |
| --- | --- | --- |
| Command (`command`), required | 1st value | A shell command line, or a non-empty list of a program and its arguments, run without a shell. Each is a [template](../variables.md#templates). |
| Working directory | `cwd=` | Where the command runs. A [template](../variables.md#templates); `~` is the home, and a relative path starts from the declaring repository's root, which is the default. Never empty. |
| Environment | `env.<name>=` | A variable set for the command, on top of the environment it inherits. A [template](../variables.md#templates). |
| Timeout | `command-timeout=` | How long the command may run before it is killed: a [duration](../variables.md#duration-values) greater than zero. Defaults to `1m`. |
| Allow failure | `allow-failure=` | `true` makes a failed command a warning instead of failing the run. Defaults to `false`. |
| Trigger | `trigger=` | When the command runs; see [triggers](../triggers.md#triggers). Defaults to `always`. |

Any action also takes an ID, a group, and a condition: see
[common action fields](../repoformat.md#actions).

```conf
[actions]
mise:         fetch-file https://downloads.example.com/mise/mise-${facts.os}-${facts.arch} ~/.local/bin/mise
  executable=true
mise-install: run        [~/.local/bin/mise, install] trigger.after=mise
```

A `run` action installs nothing. It is [selected](../cmdline.md#selecting-what-a-run-does)
like any other action, and then its trigger decides whether the command runs.

The [trigger](../triggers.md#triggers) may be any but `missing`, which is a
load error: a command has no destination that could be missing. A success is
exit status 0. [`apply-action`](../commands/apply-action.md#apply-action) runs
the command whatever its trigger says.

## How the command runs

A command runs as the invoking user without a sandbox, like a
[dynamic variable's](../environment.md#how-dynamic-commands-are-run), with these
differences:

| Aspect | Rule |
| --- | --- |
| Launch | String: `sh -c` on Unix, `cmd /S /C` on Windows. List: program and arguments, no shell, with a relative program such as `./bin/setup` found from the working directory. |
| Working directory | `cwd`, or the declaring repository's root: the leaf, or the remote's materialization. A `cwd` that does not reach a directory, including a dangling symlink, is a failure to start. |
| Environment | Inherited, with `env` added over it. Variables batfiles resolves are not exported otherwise. |
| Standard input | Closed. |
| Standard output and error | Inherited, so the command sees the terminal and keeps its own colors and progress output. Under `--quiet`, standard output is disconnected and standard error kept. |
| Timeout | `command-timeout` bounds the whole run. Expiry kills only the directly started process, and is a failure. |
| Success | Exit status 0. |

Before launching, batfiles names the action and the command as written, with
its templates unresolved:

```text
run mise-install: ~/.local/bin/mise install
```

The command and each list element, `cwd`, and each `env` value are
[templates](../variables.md#templates), evaluated only when the command is about
to run; a trigger that does not fire evaluates nothing. The string form hands resolved text to a shell, so prefer the
list form for interpolated values.

In the string form, template syntax meets shell syntax. `$HOME` passes through
untouched, but `${HOME}` and `${VAR:-default}` are templates. Write
`${env.HOME}` to have batfiles resolve it. To hand the shell a literal `${`, put the
command in single quotes or write `$${VAR:-default}`; see
[interpolation](../format.md#interpolation).

### Where it runs, and with what

`cwd` resolves like a `dest` when it begins with `~`, under the
[selected home](../environment.md#location-selection); an absolute path is used
as written, and a relative one starts from the declaring repository's root. A
dry run does not check that it exists, since an earlier action may be what
creates it.

`env` names follow the platform's rules, except that a name is never empty and
holds neither `=` nor NUL. A value is a template, so it can extend what the
command inherits:

```conf
[actions]
tools: run "make install" cwd=~/src/tools env.PREFIX=${env.HOME}/.local env.PATH=${env.HOME}/.local/bin:${env.PATH}
```

`~` is not expanded in an `env` value; write `${env.HOME}`. In an included
manifest, reading `env` needs [`allow-env-templates`](include-remote.md#templates-and-the-host-environment)
as in any template.

### Reaching a program installed in the same run

A program installed earlier in the run, say into `~/.local/bin`, may not be on
`PATH`. In the list form, a first element beginning `~/` expands to the
selected home, as a `dest` does; other elements are passed as written. The
string form leaves `~` to the shell, whose home may differ from a selected
`--home-dir`. To find more than one program there, add the directory to `PATH`
with `env`.

### Failure

A nonzero exit, a timeout, or a failure to start fails the action, stopping the
run with status 1, as any [execution failure](../cmdline.md#execution-failures)
does:

```text
error: run mise-install: the command exited with status 1
```

With `allow-failure=true` it is a warning instead, and the run continues with
its exit status unaffected. Either way it is not a
[success](../triggers.md#success), so the trigger stays due.

### Dry runs

A dry run launches nothing. When the command is due, including under
`apply-action`, its templates are checked and it reports `would run`. A command
that is not due reports as [any triggered action](../triggers.md#dry-runs) does.

## In an included manifest

A `run` action an [inclusion](include-remote.md#include-remote) contributes runs
only if the leaf sets [`allow-commands`](../remotes.md#git) on the remote:

```conf
[remotes]
corporate: git git@git.example.com:it/dotfiles.git allow-commands=true
```

Without it, the action is excluded with a warning naming the remote and the
field, and the run continues:

```text
warning: run corp.setup - skipped: remote `corporate` does not set `allow-commands=true`, so the `run` actions it contributes do not run
```

`apply-action` naming it fails with that reason; the permission is not waived.
Leaf `run` actions need no permission. The permission applies only to a checkout
of the repository the remote's `url` names; see
[permissions follow the origin](../safety.md#permissions-follow-the-origin).
