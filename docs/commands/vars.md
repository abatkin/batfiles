# Machine variables

## `vars set`

```text
batfiles vars set <key> <value>
```

Store a machine-local string verbatim, including an empty string. Output names
only the key:

| Change | Report |
| --- | --- |
| New key | ``set `editor` `` |
| Different value | ``changed `editor` (it had a different value)`` |
| Same value | ``` `editor` was already set to that value ``` |

## `vars get`

```text
batfiles vars get <key>
```

Print the persisted machine-local string on standard output. No other variable
layers or host facts are resolved. An absent key exits 1, names the key on
standard error, and prints nothing on standard output.

## `vars unset`

```text
batfiles vars unset <key>
```

Remove a machine-local value. An absent key succeeds and reports
``` `editor` was not set ```.

## What the three of them share

These commands operate on [`vars.toml`](../state.md#varstoml-machine-local-variables)
without loading a repository. Invalid [variable names](../repoformat.md#names-and-ids)
exit 1 before the document is opened. See the state reference for idempotence,
empty documents, and writes, and [output streams](../cmdline.md#output-streams) for quiet mode.

## `vars list`

```text
batfiles vars list [--machine-only] [--no-refresh]
```

Print effective leaf variables, their origins, and shadowed origins to standard
output. Resolve `[vars]`, `vars.toml`, and `BATFILES_VAR_*` using
[variable precedence](../environment.md#variable-precedence). `--var` is not
accepted. Host `facts`/`env` and inclusion-local scopes are not listed.

```text
editor  = "nvim" (vars.toml; over batfiles.toml)
profile = "work" (vars.toml; over batfiles.toml)
rank    = "9" (BATFILES_VAR_*; over batfiles.toml)
```

| Option | Effect |
| --- | --- |
| `--machine-only` | List only persisted `vars.toml` values; read no repository, variable environment layer, or dynamic cache |
| `--no-refresh` | Run no dynamic commands, make no release lookups, and write no cache; report cached values |

Dynamic-variable evaluation follows the [cache rules](../state.md#when-declarations-are-evaluated).
`--no-refresh` adds nothing to `--machine-only`. A normal listing requires a
manifest; `--machine-only` works without one.

Names are sorted and aligned. Values are quoted, including `""`, with control
characters escaped to keep each entry on one line. Shadowed origins run from
highest to lowest precedence. An empty set writes nothing to standard output
and reports that there is nothing to list on standard error.

Action commands at `-vv` use this format on standard error, indented under
`variables:` and including the run's `--var` overrides. Opened inclusions add a
block naming only variables declared by their overrides or included manifest:

```text
variables:
  profile = "personal" (batfiles.toml)
include-remote `corp` variables:
  editor  = "vim" (batfiles.toml of include-remote `corp`)
  profile = "work" (include-remote `corp`; over batfiles.toml)
```

Blocks appear during assembly, before action output. An unopened inclusion or
one declaring no variables has no block. An unnamed inclusion uses its
[reporting name](../actions/include-remote.md#include-remote). Values overridden by a higher
layer still appear with the winning origin:

```text
profile = "lab" (vars.toml; over include-remote `corp`, batfiles.toml)
```

A winning dynamic declaration includes its capture state, naming its source by
kind, `command` or `github-release`:

```text
email   = "me@corp.example" (batfiles.toml, command)
fzf_tag = "v0.65.2" (batfiles.toml, github-release)
has_op  = "false" (batfiles.toml, command could not start)
rg_tag  = "14.1.1" (batfiles.toml, github-release failed, cached 2d ago)
shell   = "zsh" (batfiles.toml, cached 3h ago)
team    = "platform" (batfiles.toml, command failed, cached 2d ago)
token   = no value (batfiles.toml, command exited with status 127)
```

A declaration left with no value shows why its capture failed, such as
`command exited with status 127` or `github-release failed: ...`. This is where
to find it: batfiles prints no warning when a capture leaves
[no value](../state.md#freshness-and-refresh-behavior). A declaration whose
[field](../repoformat.md#templated-fields) failed captures nothing, and shows
the field and why, never the field's template or values:

```text
has_vault = no value (batfiles.toml, command reads `vault`: not cached)
tool_tag  = no value (batfiles.toml, github-url resolves to a value that is not a valid URL (reads `host`))
```

A winning [template](../repoformat.md#variables) shows its value, then the
template as written after its origin. A template that could not be evaluated
shows `no value` with the reason, which names variables but never values. A
value with no `${` shows as it is:

```text
email   = "me@personal.example.com" (batfiles.toml, template "me@${profile}.example.com")
fzf_ver = no value (batfiles.toml, template "${fzf_tag.substring(1)}", reads `fzf_tag`: not cached)
profile = "personal" (batfiles.toml)
work    = no value (batfiles.toml, template "${nope}", `nope` is not declared)
```

A variable [chosen by case](../repoformat.md#variables-chosen-by-case) names
the chosen case by its position, then describes that case as a template or
dynamic declaration in its place is described. One that chose no case says why:

```text
editor     = "gvim" (batfiles.toml, case 2)
email      = "me@corp.example" (batfiles.toml, case 1, cached 3h ago)
pager      = "less -R" (batfiles.toml, case 3, template "less ${less_flags}")
shell      = no value (batfiles.toml, case 1, command exited with status 127)
team       = no value (batfiles.toml, no case matched)
work_email = no value (batfiles.toml, case 1 when cannot be evaluated: `work` is not declared)
```

An inclusion's override shows the same way under its block. A listing or `-vv`,
like any other command, fails on
[variables that refer to each other in a cycle](../repoformat.md#when-a-template-is-evaluated),
even when nothing reads them, and prints none of that scope's variables.

`command` and `github-release` mean captured now; cache ages use the largest
whole unit. Under `--no-refresh`, stale entries say `stale, cached 2d ago`,
entries [`vars refresh`](#vars-refresh) marked say
`marked stale, cached 2d ago` whatever their age, missing entries say `no value (batfiles.toml, not cached)`, and a key
whose entries were all captured by other resolutions says
`no value (batfiles.toml, cached for a different declaration)`; see
[cache provenance](../state.md#freshness-and-refresh-behavior). A template or a
declaration's field reading such a variable has no value, and lists as
`fzf_ver` or `has_vault` does above. A declaration's fields are still evaluated
under `--no-refresh`, since the cache entry it matches depends on them. Overridden declarations have no separate capture state. Listings explicitly expose values; mutation reports name only
keys, and `vars get` supplies a bare persisted value for scripts.

## `vars eval`

```text
batfiles vars eval <template> [--var <key=value>]... [--no-manifest-vars] [--no-refresh]
```

Evaluate `<template>` as a leaf [`[vars]` value](../repoformat.md#variables)
would be evaluated, and print the result alone on standard output. It reads the
leaf's variables after [precedence](../environment.md#variable-precedence),
`vars`, `facts`, and `env`, as [templates](../repoformat.md#templates) do. Text
outside `${...}` is kept as written, so quote the template for the shell:

```sh
batfiles vars eval 'me@${profile}.example.com' --var profile=work
```

```text
me@work.example.com
as a condition, this fails: it is not true, false, 1, 0, yes, no, on, off, or empty
```

The second line, on standard error, says how a `when` or `unless` reading a
variable that holds the value would take it, by the
[truthiness table](../repoformat.md#truthiness). `--quiet` suppresses it. A
value the table accepts says which way each condition goes:

```text
as a condition, this is true: `when` includes and `unless` skips
as a condition, this is false: `when` skips and `unless` includes
```

| Option | Effect |
| --- | --- |
| `--var <key=value>` | Set a one-shot variable, as [execution commands](../cmdline.md#shared-action-execution-options) do; repeatable, the last value for a key wins |
| `--no-manifest-vars` | Leave out the leaf's `[vars]`: read no repository and resolve no dynamic variable. `vars.toml`, `BATFILES_VAR_*`, `--var`, `facts`, and `env` remain |
| `--no-refresh` | Run no dynamic commands, make no release lookups, and write no cache; use cached values |

Without `--no-manifest-vars` a manifest is required, and its dynamic
declarations resolve as they do for `vars list`, under the
[cache rules](../state.md#when-declarations-are-evaluated), whether or not the
template reads them. `--no-refresh` adds nothing to
`--no-manifest-vars`. Only the leaf scope is evaluated; inclusion-local values
are not.

Under `--no-refresh`, each dynamic variable the template reads, directly or
through other variables or a declaration's fields, whose cache entry is stale,
missing, or
[another declaration's](../state.md#freshness-and-refresh-behavior) warns, naming
the variable and its cache state but not its value:

```text
warning: the template reads `fzf_tag`, which --no-refresh did not capture: stale, cached 2d ago
```

An entry [`vars refresh`](#vars-refresh) marked reads
`marked stale, cached 2d ago`, with its real age.

A stale value is still used; otherwise the variable has
[no value](../repoformat.md#variables-with-no-value). The warning is printed
whether or not the template can then be evaluated.

A template that does not parse fails before anything else is read, and so does
one that reads [`vars` without a name](../repoformat.md#identifiers), such as
`${vars[which]}`. One that cannot be evaluated exits 1 with the reason a template field would give, naming
variables but never values, and prints nothing on standard output. So does a
leaf whose
[variables refer to each other in a cycle](../repoformat.md#when-a-template-is-evaluated),
whether or not the template reads them, before any dynamic variable is
captured.

## `vars refresh`

```text
batfiles vars refresh [<key>...]
```

Mark entries of the [dynamic-variable cache](../state.md#dynamic-varstoml-dynamic-variable-cache)
stale, so that the next command to evaluate their declarations
[captures them again](../state.md#freshness-and-refresh-behavior), whatever
their age. With no keys, mark every entry, including entries whose declarations
have since been removed. With keys, mark every entry under each key named: one
for each [resolution](../state.md#dynamic-varstoml-dynamic-variable-cache) cached for it.

A leaf key is its variable name; a remote key is `<remote-id>.<name>` using the
leaf's `[remotes]` ID, not an inclusion ID. It selects the cache entry
`remote:<remote-id>.<name>`. Other syntax, including the cache's own
`remote:corporate.has_op`, is a usage error before any file is read.
`--var` is not accepted.

The command reads only the cache, under the [run lock](../state.md#run-lock). It
needs no repository, so it works anywhere, and reads no manifest, checks no
inclusion or [origin](../safety.md#permissions-follow-the-origin), runs no
command, and makes no release lookup. A value, its capture time, and the
declaration it records are kept; only the mark is added. A missing cache counts
as empty and is not created. A malformed one fails with exit status 1 and is
left untouched.

The cache is rewritten once, and only if a mark was added; entries already
marked leave the file as it was. A rewrite that fails exits 1 before anything
is reported. Then, on standard error:

| Request | Report |
| --- | --- |
| A named key with an entry, marked now or already | ``marked `email` stale`` |
| A named key with no entry | ``nothing cached for `email` `` |
| No keys | ``marked 3 dynamic variables stale``, counting keys that hold entries, including keys whose entries were already marked |
| No keys, empty or missing cache | `nothing to refresh` |

Named keys report once each, in key order: leaf keys by name, then each
remote's. A key with no entry is not an error: a typo and a declaration that has
never captured look the same, and both exit 0. Reports name keys or counts,
never values; `--quiet` suppresses them.

A mark is one more reason to capture, added to the ordinary
[cache policy](../state.md#freshness-and-refresh-behavior); it selects nothing.
To capture straight after marking, run [`vars list`](#vars-list) for leaf
declarations that `vars.toml` does not override, or `sync` for every
declaration it evaluates, under the usual
[selection](../state.md#when-declarations-are-evaluated) and override rules.
Either also captures any declaration it evaluates whose entry is missing,
expired, or another declaration's, marked or not. A capture that fails keeps the old value, as a
[stale entry](../state.md#freshness-and-refresh-behavior) would, and keeps the
mark, so the next command tries again. To capture every evaluated declaration
in one run whether or not it is marked, use
[`--refresh-vars`](../cmdline.md#shared-action-execution-options).

See [global options](../cmdline.md#global-options) and
[output conventions](../cmdline.md#output-streams).
