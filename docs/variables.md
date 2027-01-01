# Variables, conditions and templates

Use variables to name values, conditions to choose what runs, and templates
to insert values into [manifest fields](#template-fields). For a worked
example, see [Configure a machine](guides/machines.md).

[Variables](#variables) · [Dynamic variables](#dynamic-variables) ·
[Cases](#variables-chosen-by-case) · [Data](#data) · [Conditions](#conditions) ·
[Expressions](#the-expression) · [Identifiers](#identifiers) · [Templates](#templates)

## Variables

Each record of `[vars]` is a [variable name](repoformat.md#names-and-ids) and a
string, a dynamic declaration, or a block of cases:

```conf
[vars]
work:    false
profile: personal
rank:    3
email:   command=[git, config, user.email] cache=1d
shell: {
  zsh when="facts.os == 'macos'"
  bash
}
```

Variables feed `when`, `unless`, and [templates](#templates). Every value is a
string, which may be empty: `work: false` holds the text `false`, and `rank: 3` the
text `3`. A list is a load error; one goes in [`[data]`](#data). A record without a
value must match the [dynamic-variable](#dynamic-variables) schema, or hold
[cases](#variables-chosen-by-case).

Every string value is a [template](#templates), so a variable can be built from
host facts, the environment, dynamic variables, and other variables:

```conf
[vars]
email:     me@${profile}.example.com
is_mac:    ${facts.os == 'macos'}
arch_name: ${{'x86_64': 'amd64', 'aarch64': 'arm64'}[facts.arch]}
```

A reference names a variable, not a position: `email` may read `profile`
wherever either is declared. A value without `${` is plain text, and `$${`
writes a literal `${`. A value that does not parse is a load error naming the
variable. Values given by `vars.toml`, `BATFILES_VAR_*`, and `--var` are never
templates.
[When a template is evaluated](#when-a-template-is-evaluated) covers when a
value is computed, what it reads, and what happens when it cannot be.

See [variable precedence](environment.md#variable-precedence) for machine
values, environment and CLI overrides, and inclusion scopes. Dynamic
declarations in force are captured even when no condition uses them; see
[evaluation](state.md#when-declarations-are-evaluated).

### Variables with no value

A declared variable can have **no value**: a template that cannot be evaluated,
such as one naming an undeclared variable or one that reads a variable with no
value; a [dynamic declaration](#dynamic-variables) with nothing captured or
cached; or [cases](#variables-chosen-by-case) that choose none, or whose chosen
case has no value. It still declares the variable and overrides lower layers. Reading it
as a bare name is an [evaluation failure](#when-a-condition-cannot-be-evaluated);
reading it as `vars.<name>` gives the empty string, as for an undeclared name.
[`vars list`](commands/vars.md#vars-list) shows it as `no value` with the
reason.

### Dynamic variables

A record of `[vars]` with a `command` declares a variable whose value is captured
rather than written, by running a [command](#command-declarations). A field the
schema does not name is a load error, and so is a dynamic declaration's field
beside a value. Every declaration takes `cache`:

| Field   | Type     | Required | Default | Description                                                          |
|---------|----------|:--------:|---------|----------------------------------------------------------------------|
| `cache` | duration |    no    | `1d`    | How long a captured value is reused before it is captured again.     |

[Cache rules](state.md#dynamic-varstoml-dynamic-variable-cache) define reuse,
refresh, and failure fallback.

A declaration with no captured or cached value has
[no value](#variables-with-no-value), with no warning from batfiles: a
condition reading it by its bare name closes for both `when` and `unless`, and
says why, such as `command exited with status 127`. A command's own standard
error still [shows](environment.md#how-dynamic-commands-are-run) unless
`--quiet` is given.

#### Templated fields

A declaration's `command` is a [template](#templates), as a string or each
element of a list. `capture`, `cache`, and `command-timeout` are literal.

```conf
[vars]
repo_mail: command=[git, -C, ${dotdir}, config, user.email]
has_vault: command=[op, vault, get, ${vault}] capture=status
```

The fields are evaluated in the scope of the manifest that declares them, like a
`[vars]` value: after the variables they name, against that scope's values; see
[when a template is evaluated](#when-a-template-is-evaluated). A leaf
declaration resolves once, in the leaf, and every inclusion uses its result,
whatever the inclusion overrides. A remote's declaration resolves in each
inclusion of the remote, against the values visible there. What the fields
resolve to decides what runs, and which
[cache entry](state.md#dynamic-varstoml-dynamic-variable-cache) holds the
value: each distinct resolution has its own entry, and equal resolutions share
one capture per command.

The fields are evaluated in order: `command`, or each of its elements in order.
When one fails to evaluate, the declaration has
[no value](#variables-with-no-value): nothing runs, no cached value is used, and batfiles prints no warning. The reason, shown where the
variable is read by its bare name and in
[`vars list`](commands/vars.md#vars-list), starts with the field. A field that
read a variable with no value gives that variable's reason, such as
``command reads `vault`: not cached``. Any other failure gives the error and
the variables the field read itself, such as
``command cannot be evaluated at character 10: cannot use string as number (reads `secret`)``,
naming `secret` even when it is a literal. A reason never quotes a field's
template or what it resolved to.

As in any template, a bare name with no value fails, while `vars.<name>` reads
it as the empty string, so the field resolves and the command runs with an
empty argument. A command should read each input it needs by its bare name, so
that a missing input stops it.

#### Command declarations

A `command` declaration's value is what a command produces:

```conf
[vars]
email: command=[git, config, user.email] cache=24h

has_op: command="command -v op >/dev/null" capture=status cache=1h command-timeout=5s
```

| Field             | Type                               | Required | Default    | Description                                                                     |
|-------------------|------------------------------------|:--------:|------------|---------------------------------------------------------------------------------|
| `command`         | template, or non-empty list of templates |   yes    |            | A shell command line, or a program and its arguments run without a shell.       |
| `capture`         | `stdout` or `status`               |    no    | `stdout` | The trimmed standard output, or `true`/`false` from the exit status.        |
| `command-timeout` | duration                           |    no    | `5s`       | How long the command may run before it is killed. Greater than zero.            |

Unknown fields, empty command lists, invalid capture modes or durations, and
zero timeouts are load errors.

[Execution](environment.md#how-dynamic-commands-are-run) defines shell selection,
working directory, streams, limits, and capture semantics. Remote command
declarations require [`allow-dynamic-vars`](remotes.md#git).

Each list element is one argument, whatever its value holds. A string command
hands its resolved text to a shell, so a variable written into it is exposed
as one in a [`run` action's command](actions/run.md#how-the-command-runs) is:
a value holding a quote, `;`, or `$(...)` changes what the shell runs. Prefer
the list form for interpolated values. A value another dynamic variable
captured is only as trustworthy as the command that captured it.

In a string command, `${...}` is batfiles' and `$NAME` is the shell's; `$${`
hands the shell a literal `${`. On Unix:

```conf
[vars]
HOME: /srv/dotfiles
seen: command="printf '%s %s %s' \"${HOME}\" \"$HOME\" \"$${HOME}\""
```

`${HOME}` is the batfiles variable, `/srv/dotfiles`. The shell receives `$HOME`
and `${HOME}` and expands both from its own environment.

#### Duration values

`cache` and `command-timeout` hold a number and a unit, optionally repeated:
`30s`, `5m`, `1h`, `1d`, `1w`, `1h 30m`. Units may be
abbreviated or spelled out (`2 hrs`, `90 minutes`), separated by whitespace or
commas, and sub-second units are accepted (`500ms`). A clock-style `HH:MM:SS`
form is accepted too (`01:30:00`). A fraction is allowed on the last unit
written, and only for hours or smaller: `1.5h` and `1m 30.5s` are durations,
`1.5d` and `1.5h 30m` are not. ISO 8601 durations such as `PT1H` are not.

A day is exactly 24 hours and a week exactly 7 days. Months and years have no
fixed length, so they are not durations. A negative duration, written `-1h` or
`1h ago`, is invalid. Zero is a valid `cache`, where it means a value is never
fresh, and an invalid `command-timeout`, which would stop every capture before
it could answer.

### Variables chosen by case

A block of cases, one on each line, declares a variable whose value comes from
the first case that matches:

```conf
[vars]
editor: {
  code when="facts.os == 'macos'"
  gvim when="env.DISPLAY != ''"
  vim
}
```

Each case has an optional `when` and either a value or a `command`:

| Field     | Type                           | Required | Description                                                                                         |
|-----------|--------------------------------|:--------:|-----------------------------------------------------------------------------------------------------|
| `when`    | [condition](#conditions)       |    no    | Whether the case matches. A case without one always matches.                                        |
| value     | [template](#templates)         | one of   | The variable's value, written without a key.                                                        |
| `command` | template, or list of templates | one of   | A [command declaration](#command-declarations), with its `capture`, `command-timeout`, and `cache`. |

A `command` case takes a command declaration's fields and defaults, so each
command carries its own capture and cache settings. Cases may overlap, so
a specific case can precede a general one. On a machine that declares a `work`
variable:

```conf
[vars]
email: {
  command=[corp-profile, email] when="work && facts.os == 'macos'" cache=1h
  command=[git, config, --get, user.email] when=work
  me@example.org
}
```

The block holds at least one case, and the variable's record nothing else. A case
without `when` must be the last, since no case after it could be chosen; none is
required. A case takes no `unless`. A case with neither a value nor `command`,
with a value beside any other field but `when`, or with a
dynamic declaration's [errors](#dynamic-variables) is a load error naming the
case by its position, as in ``variable `email` case 2``. Every case is checked as
the manifest loads, whatever its guard would decide: its guard and templates
parse, its literal fields satisfy their rules, and its kind's fields are
valid.

#### How a case is chosen

Guards are evaluated in order, with the [condition](#the-expression) syntax and
[truthiness](#truthiness) rules, against the scope that declares the variable.
A false guard moves on to the next case. The first true guard, or the first
case without one, chooses its case, and only that case's payload is evaluated:
a value as any other `[vars]` value is, and a `command` as a
[dynamic declaration](#dynamic-variables) is, with its
[templated fields](#templated-fields), [permissions](#cases-in-an-included-manifest),
and [cache](#the-cache-of-a-chosen-case). An unchosen case's command never runs.

The variable has [no value](#variables-with-no-value) when:

- no guard is true. [`vars list`](commands/vars.md#vars-list) says
  `no case matched`.
- a guard cannot be evaluated, for any reason a
  [condition](#when-a-condition-cannot-be-evaluated) cannot. Selection stops
  there; it does not move on. In the example above, a machine that declares no
  `work` does not get the personal address; the reason names the case and why:
  ``case 1 when cannot be evaluated: `work` is not declared``.
- the chosen case's payload has no value: a template that cannot be evaluated,
  or a command that leaves
  [nothing usable](state.md#freshness-and-refresh-behavior). Selection never
  resumes after a case is chosen. The reason starts with the case, as in
  `case 1: command exited with status 127`.

As for any variable with no value, batfiles prints no warning; the reason shows
where the variable is read by its bare name, and in `vars list` and `-vv`. The
variable is still declared and still overrides lower layers.

#### Dependencies and overrides

A case variable's text is every guard and payload template, chosen or not. It
is evaluated after every variable they name, as described in
[when a template is evaluated](#when-a-template-is-evaluated), so a name in a
case that is never chosen still orders evaluation and can still form a cycle.
A variable named only by a guard that is never evaluated, or by a payload that
is never chosen, may have no value without affecting selection. A separately
declared dynamic variable is captured by its own rules, even if only an
unchosen case reads it.

A higher layer, such as `vars.toml` or `--var email=x`, replaces the whole
declaration before evaluation is ordered, as it does any manifest value: none
of its guards is evaluated and none of its commands runs.

#### Cases in an included manifest

An included remote's cases follow its
[permissions](actions/include-remote.md#variables-an-included-remote-declares):

- A chosen `command` case runs only if the leaf sets `allow-dynamic-vars` on
  the remote. Without it, the command does not run and the variable has no
  value, with a reason naming the permission. A chosen case with a value needs no
  permission. A remote's standalone command
  declaration without the permission is not declared at all; a case variable
  is declared either way.
- A guard is a condition, so it reads `env` without permission, as a
  condition on a remote's records does. A chosen case's value or `command`
  is a template, so it reads `env` only if the leaf sets
  [`allow-env-templates`](actions/include-remote.md#templates-and-the-host-environment)
  on the remote.

#### The cache of a chosen case

A chosen `command` case is
[cached](state.md#dynamic-varstoml-dynamic-variable-cache) under its
variable's key, its entry recording what its fields resolved to. A case that
resolves to a different command or capture mode never serves another case's
entry, including under `--no-refresh`, which reports
`cached for a different declaration` rather than another case's value. Cases
that resolve alike share an entry, as equal resolutions of one declaration
do. Within one command they also share a capture, but only if their `cache`
durations and `command-timeout`s agree, defaults included; otherwise each judges the
entry by its own `cache` and captures within its own timeout, so a `0s` case
captures again even after another case captured the same command.
[`vars refresh <name>`](commands/vars.md#vars-refresh) marks every case's
entries.

## Data

`[data]` holds structured values, written as [TOML](https://toml.io): lists,
tables, numbers, and booleans, where a [variable](#variables) holds one string.
Every [expression](#the-expression)
reads them under the name `data`:

```conf
[data]
models = ["model-a", "model-b"]
debug = false
timeout = 30

[[data.providers]]
name = "local"
enabled = true
models = ["model-a"]

[actions]
create-dir ~/.cache/${data.providers[0]['name']} when="data.models.contains('model-a')"
```

A value is a string, a boolean, a signed 64-bit integer, a finite float, or an
array or table of these. Empty arrays and tables are kept. A date, a time,
`nan`, or `inf` anywhere in it is a load error naming its key. Data is literal:
`"${env.TOKEN}"` in it is that text, not a [template](#templates), and it takes
no commands or cases.

#### Nesting limit

Each top-level entry in manifest data, [inclusion
data](actions/include-remote.md#data-for-one-inclusion), or this machine's
[`data.toml`](state.md#datatoml-machine-local-data), and each literal assigned
by [`edit-config`](actions/edit-config.md), may contain up to 128 nested arrays
and tables. A scalar has depth 0. An array or table adds 1 to the
depth of its deepest child. An empty array or table has depth 1. Tables implied
by dotted keys and headers count the same as inline tables. An array of tables
counts both the array and each element's table along that path.

For example, `a.b = 1` under `[data]` gives `a` depth 1, as `a = { b = 1 }`
does. `[[data.a]]` with `b = 1` below it gives `a` depth 2, as
`a = [{ b = 1 }]` does.

One value can have at most 80 brackets and braces within one another. Tables
from dotted keys and headers do not count toward that, so data that nests deeper
needs some of those. A literal of `edit-config` and inclusion data have dotted
keys but no headers.

This machine's `data.toml` and an inclusion can replace a top-level key; see
[data precedence](environment.md#data-precedence).

### Reading data

| Expression | Reads |
| --- | --- |
| `data.models`, `data["models"]`, `data[name]` | A top-level key: by name, quoted, or as the string an expression gives |
| `data.models[0]` | An array's item, counted from 0 |
| `data.providers[0]["name"]` | A nested table's entry, always by a key in brackets |
| `data.models.length`, `data.models.contains("model-a")` | A property or method of an array |

After the first name, `.` reaches an array's or a table's own properties and
methods, so `data.providers[0].name` fails evaluation and
`data.providers[0]["name"]` reads the entry. The methods are
[Simple Expressions'](https://github.com/abatkin/expressions-rs).

A key that is missing fails evaluation where it is read; there is no reading it
as empty, as `vars.<name>` does. A `[data]` key is never a variable: `models`
alone is the variable of that name. An array, a table, or `data` itself has no
[truth value](#truthiness) and cannot be written into a template's text.

### Choosing data with a variable

A variable can choose between entries, and is then overridden like any other:

```conf
[vars]
MODEL_PROFILE: {
  lightweight when="facts.arch == 'aarch64'"
  standard
}

[data.models]
lightweight = ["model-a", "model-b"]
standard = ["model-a", "model-b", "model-c"]
experimental = ["model-d", "model-e"]
```

`data.models[MODEL_PROFILE]` is the chosen list. `batfiles vars set
MODEL_PROFILE experimental`, `BATFILES_VAR_MODEL_PROFILE`, or
`--var MODEL_PROFILE=experimental` chooses another. Only `MODEL_PROFILE` is a
variable here, so only it affects
[the order values are evaluated in](#when-a-template-is-evaluated).

## Conditions

Actions, clone-list entries, remotes, and default-disabled candidates may carry
one condition, and each [case](#variables-chosen-by-case) of a variable may
carry a `when`:

| Field | The record applies when |
| --- | --- |
| `when` | True |
| `unless` | False |

Writing both is a load error.

```conf
[actions]
gitconfig-work: symlink git/gitconfig.work ~/.gitconfig when="work && facts.os == 'macos'"
```

### The expression

Values use [Simple Expressions](https://github.com/abatkin/expressions-rs).
Every expression is parsed during document loading, even if never evaluated;
a syntax error names the file, the record or clone-list line, and the position
in the expression.

User variables are string-valued bare identifiers. Reserved namespaces
[`facts`](environment.md#host-facts),
[`env`](environment.md#host-environment), and `vars` also return
strings, while [`data`](#data) returns values of any type it holds. Use member
syntax for identifier-compatible keys (`facts.os`) or
index syntax for any key (`env["XDG_CURRENT_DESKTOP"]`). `vars` is always
followed by a name; see [identifiers](#identifiers).

#### Strings in an expression

A string in an expression is in single or double quotes, which mean the same.
Either takes these escapes, and any other is a syntax error:

| Escape | Character |
| --- | --- |
| `\n` | A line feed |
| `\\` | A backslash |
| `\'` in single quotes, `\"` in double quotes | The quote |
| `\uXXXX` | The one with that code, in exactly four hexadecimal digits: `\u2192` is `→`, and `\u000D` a carriage return. `\uD800` to `\uDFFF` are not characters. |

In a manifest, an expression inside a value in double quotes is read after
[TOML's own escapes](format.md#interpolation).

### Identifiers

| Lookup | Declared/set | [No value](#variables-with-no-value) | Missing |
| --- | --- | --- | --- |
| Bare user variable | Its string value, including empty | Evaluation error | Evaluation error |
| `vars.<name>` | Same user value | Empty string | Empty string |
| `facts.<key>`, `env.<key>` | Host value | | Empty string |
| [`data.<key>`](#reading-data) | Its value, of any type | | Evaluation error |

Use a bare identifier to catch undeclared names, or `vars` for optional ones:

```text
when=work                          # error if undeclared
when=vars.work                     # false if undeclared
when="vars.work || vars.school"
```

`vars` must be followed by a variable's name, as `vars.<name>` or with the name
quoted, `vars['<name>']`, in every condition and template. Anything else after
`vars` is a load error reported like a syntax error, at the position of `vars`:
an index computed by an expression or an integer (`vars[which]`, `vars[0]`), or
`vars` used as a value (`f(vars)`, `[vars][0]`, `vars` alone). The variables a
value reads must be named in its text, since that decides
[the order values are evaluated in](#when-a-template-is-evaluated). To choose
among variables, name each candidate in a dictionary:

```text
pick: ${ {'a': vars.opt_a, 'b': vars.opt_b}[which] }
```

`env`, `facts`, and `data` accept any index that evaluates to a string,
including a computed one (`env[name]`); an integer index fails evaluation.
[Precedence](environment.md#variable-precedence) chooses each user value.

### Truthiness

The condition result and every `&&`, `||`, and `!` operand use this table:

| Value | Boolean interpretation |
| --- | --- |
| Boolean | Itself |
| Number | False at zero, otherwise true |
| The strings `true`, `1`, `yes`, `on` | True |
| The strings `false`, `0`, `no`, `off`, and the empty string | False |
| Anything else | Evaluation error |

Comparison and `+` retain the expression language's rules. For example,
`profile: personal` needs a comparison, not `when=profile`.

### When a condition cannot be evaluated

Undeclared bare identifiers, bare identifiers with
[no value](#variables-with-no-value), invalid truthiness, arithmetic overflow,
and other evaluation failures close the gate for **both `when` and `unless`**. The record
is skipped, with [a warning](cmdline.md#exclusion-reporting) that permits
[continuation](cmdline.md#execution-failures). Diagnostics include the condition
and remedy but never the offending value.

Variables that
[refer to each other in a cycle](#when-a-template-is-evaluated) fail the command
when their scope is built, before any condition reading them is evaluated.
[Selection](cmdline.md#selection-by-command) determines when action conditions
are evaluated or waived. Bootstrap conditions are evaluated only when their
candidates are offered.

## Templates

A **template string** is a field in which each `${...}` is an
[expression](#the-expression) whose value is written into the text:

```conf
[remotes]
tool: file url=https://downloads.example.com/tool/${facts.os}-${facts.arch}/tool.gz decompress=true
```

`$${` writes a literal `${`; any other `$` is ordinary text. In a manifest, single
quotes keep `${...}` as text too: see
[what quotes and `$${` do](format.md#interpolation).

### Template fields

| Record | Template fields |
| --- | --- |
| [`git`](remotes.md#git) remote | `url`, `ref` |
| [`file`](remotes.md#file) and [`archive`](remotes.md#archive) remotes | `url`, `sha256`; a `release`'s `repo`, `tag`, `asset`, `libc`, `glibc-min`, and `checksums` |
| [`fetch-file`](actions/fetch-file.md#fetch-file), [`fetch-archive`](actions/fetch-archive.md#fetch-archive) | `source`, `dest`, `sha256` |
| [`git-clone`](actions/git-clone.md#git-clone) | `source`, `dest`, `ref` |
| [`symlink`](actions/symlink.md#symlink), [`copy`](actions/copy.md#copy), [`template`](actions/template.md#template), [`create-dir`](actions/create-dir.md#create-dir) | `dest` |
| [`edit-config`](actions/edit-config.md#edit-config) | `dest`; an [assignment](actions/edit-config.md#assignments) in double quotes |
| [`symlink-dir`](actions/symlink-dir.md#symlink-dir), [`copy-dir`](actions/copy-dir.md#copy-dir), [`git-clone-list`](actions/git-clone-list.md#git-clone-list) | `dest-dir` |
| [`run`](actions/run.md#run) | `command`: the shell string, or each list element; `cwd`; each `env` value |
| [`[vars]`](#variables) | Every value |
| [`include-remote`](actions/include-remote.md#variables-for-one-inclusion) | Each `vars` value |
| [Dynamic variable](#templated-fields) | `command`: the shell string, or each list element |
| [Case](#variables-chosen-by-case) | Its value, or its `command`, as for a dynamic variable |

No other field is a template. The file a `template` action's `source` names is a
[template file](#template-files), which can do more. An `edit-config` assignment
of [`${...}` alone](actions/edit-config.md#assignments) is an expression, which may
also give a list or dictionary.

### Template files

The file a [`template`](actions/template.md#template) action renders takes the
same `${...}` as a field, in the same scope, and these besides:

| Syntax | Meaning |
| --- | --- |
| `{% if x %}`, `{% elif y %}`, `{% else %}`, `{% endif %}` | Write the first branch whose expression is [true](#truthiness), as a condition would read it |
| `{% for item in list %}`, `{% endfor %}` | Write the body once for each item of a list |
| `{% for i, item in list %}` | The same, with the item's position, counted from 0 |
| `{% for key, value in table %}` | Write the body once for each entry of a table, in key order |
| `{# ... #}` | A comment, which may span lines |
| `$${`, `{%%`, `{##` | A literal `${`, `{%`, `{#` |

```text
{% if work %}
proxy = ${data.proxies["work"]}
{% endif %}
{% for name, port in data.ports %}
${name} = ${port}
{% endfor %}
```

- A directive or comment alone on its line, apart from spaces and tabs, removes
  the whole line. All other text is written as it is: line endings, a missing
  final newline, and a byte-order mark at the start included. Nothing is added,
  and a file that renders to nothing is empty.
- A loop's names hide variables and namespaces of the same name inside its body
  only.
- A branch that is not taken, and a loop over nothing, read nothing.
- A value that is written is never read as a template again.

Blocks may nest 256 deep, and one file may run 100,000 loop iterations and
produce 16 MiB of text. The last limit covers the result only: it bounds neither
the size of the template file nor the memory one `${...}` uses while it is
evaluated. None of these can be changed.

An error names the file, line, and column, and shows no other part of the file;
see [what errors show](#when-a-template-cannot-be-used).

### When a template is evaluated

A template reads what a [condition](#identifiers) on the same record reads.
Remotes and leaf actions use the leaf's variables; an
[inclusion's](actions/include-remote.md#variables-for-one-inclusion) actions use
the inclusion's. A template in an included manifest, including a `[vars]` value
it declares and an `edit-config` assignment's expression, reads `env` only with
its remote's
[permission](actions/include-remote.md#templates-and-the-host-environment),
however the lookup is reached; one in an operand that `&&` or `||` skips is not made.
Each `${...}` must give a string, number, or boolean.

Templates are parsed when the manifest loads, so a syntax error is a load error
naming the record and field.
Each is evaluated once, including in dry runs:

- a `[vars]` value when the [scope](environment.md#variable-precedence) of
  the manifest declaring it is built: the leaf's once, when a command starts,
  before remotes are materialized, and an included remote's when each
  inclusion of it opens, as described below;
- an `include-remote` `vars` value when its inclusion opens, in the leaf's
  scope; see
  [variables for one inclusion](actions/include-remote.md#variables-for-one-inclusion);
- a [dynamic declaration's](#templated-fields) fields when the scope of the
  manifest declaring it is built, as a `[vars]` value is;
- a [case's](#variables-chosen-by-case) guards, and then its chosen payload,
  when the scope of the manifest declaring it is built, as a `[vars]` value is;
- a remote's when `sync` or `clone` [materializes](remotes.md#materialization) it;
- an action's when the action is dispatched, including by
  [`apply-action`](commands/apply-action.md#apply-action); one with a
  [trigger](triggers.md#triggers) only when that fires. A
  [template file](#template-files) is parsed and evaluated then too, and only
  [where its destination may change](actions/template.md#when-the-file-is-rendered),
  and an `edit-config` assignment's expression or template only
  [where its path may be assigned](actions/edit-config.md#when-a-value-is-assigned).

Output shows resolved values, except a `run` action's command, which is shown as
written, and a template file's text and an `edit-config` assignment's value,
which are never shown. A literal value is
checked when the manifest loads; a templated one is checked by the same rule
once it resolves.

Building a scope works out every variable in it, templates and
[dynamic declarations](#dynamic-variables) alike, whether or not anything reads
them. Conditions, remotes, and actions then read those finished values. A
variable that cannot be worked out has [no value](#variables-with-no-value),
which matters only to what reads it.

A `[vars]` value reads the **final** value of each variable it names, after
[precedence](environment.md#variable-precedence), and a value a higher layer
overrides is never evaluated: with `--var b=x`, `b: ${a}` does not run. A
value is evaluated in the scope where it is declared, against that scope's
values. An inclusion's scope keeps every leaf value the leaf scope worked out, so
inside an inclusion that overrides `profile`, the leaf's
`email: me@${profile}` keeps the leaf's value while the remote's
`label: team-${profile}` reads the override; see
[variable precedence](environment.md#variable-precedence).

Within a scope, each value is evaluated after every variable its text names.
A [case variable's](#variables-chosen-by-case) text is every guard and payload
of every case, chosen or not.
A dynamic declaration's text is its [templated fields](#templated-fields), so
whatever they name, another dynamic variable included, is worked out before the
declaration captures. Batfiles takes the scope's variables in name
order; for each not yet evaluated, it first evaluates, the same way, each
variable its value names, in name order, and then the value itself. With
`a: ${z}`, `y: 1`, and `z: 2`, the order is `z`, `a`, `y`. The order
comes from the text, not from what an evaluation happens to read, so a name in
an operand that `&&` or `||` would skip still counts. A chain of values may be
any length.

A value that names itself, directly or through other variables, fails every
command whose scope holds it, before anything in that scope is evaluated,
naming the variables in a chain:

```text
error: variables refer to each other in a cycle: path -> path; a variable's value cannot read itself, directly or through other variables, even in an operand that && or || would skip
```

Only the values in force count: `a: ${false && b}` with `b: ${a}` is a
cycle, and so is `a: ${b}` with `b: ${a}`, unless `--var b=x` overrides
`b`. So is `a: command=[printf, ${b}]` with `b: ${a}`, and so is
a case variable `a` with `b: ${a}` whose unchosen case reads `b`. An included manifest's own variables can refer to each other in a cycle in
its inclusion's scope (remote `a: ${b}` and `b: ${a}`); its error starts
with the inclusion's label:

```text
error: include-remote `corp`: variables refer to each other in a cycle: a -> b -> a; ...
```

A remote's value that reads a leaf value is not a cycle even if the leaf value
names the remote's variable: with remote `a: ${b}` and leaf `b: ${a}`,
the leaf's `b` has no value (`` `a` is not declared ``), and so does the
remote's `a`, which reads it. A remote declaration whose field reads `b` has no
value either, and runs nothing.

A cycle stops its scope before any of its
[dynamic variables](#dynamic-variables) is captured. Values the leaf or an
earlier inclusion captured before a later inclusion's cycle fails the command
are still [saved](state.md#lifecycle).

### When a template cannot be used

A template that fails to evaluate, or resolves to an invalid value, fails its
record instead of skipping it as a [condition](#when-a-condition-cannot-be-evaluated)
does: an [execution failure](cmdline.md#execution-failures) for an action, a
[materialization failure](remotes.md#materialization) for a remote. Reading a variable
with [no value](#variables-with-no-value) by its bare name is such a failure.
A variable's own template is the exception: the variable has no value, and only
what reads it fails. So is a dynamic declaration's field: nothing is captured,
and the variable [has no value](#templated-fields).

```text
error: create-dir action 2: dest "~/${nope}" cannot be evaluated at character 5: `nope` is not declared. ...
```

Errors never show a variable's value or anything computed from it, including
an invalid resolved value. A syntax error may quote the part of the expression
or template it is about, as written: it can name `env.TOKEN` but never shows
what `TOKEN` holds.
