# Configure a machine

Keep one dotfiles repository and select different content for each machine.
Use groups for manual choices and variables with conditions for reusable rules.

## Declare a default and a condition

Add this `[vars]` table at the top of `batfiles.toml`, before any `[[actions]]`:

```toml
[vars]
work = "false"
```

Add an action that should run only on a work machine:

```toml
[[actions]]
type = "create-dir"
id = "work-notes"
group = "work"
dest = "~/work-notes"
when = "work"
```

Variables are strings, including `"true"` and `"false"`. They control
conditions and [templates](#write-a-value-into-a-path).

## Choose locally or for one run

```sh
batfiles vars set work true
batfiles sync --dry-run
batfiles sync
```

The value is saved on this machine, without editing the repository. To override
it for one run:

```sh
batfiles sync --var work=false
```

To remove the machine override and return to the repository's default:

```sh
batfiles vars unset work
```

The condition prevents future execution; it does not remove `~/work-notes`
after that directory has been created. Use `sync --dry-run` to check conditions;
explicitly naming an action with `apply-action` bypasses its own condition.

## Inspect values

```sh
batfiles vars list --no-refresh
batfiles vars list --machine-only
batfiles vars get work
```

The first lists effective leaf variables and their origins without running
dynamic commands. The second lists only stored machine values. `vars get` reads
a stored machine value, not the effective value, and fails if none is stored.

To try a template or a condition's variable before writing it into the
manifest, evaluate it against this machine's values:

```sh
batfiles vars eval '${work}'
batfiles vars eval 'notes-${work}' --var work=true
```

`vars eval` prints the value, then says whether `when` and `unless` would
include or skip on a variable holding it: the first prints `false` and says
`when = "work"` skips. The second shows what `--var work=true` would make of a
template, `notes-true`, which a condition cannot take as true or false. It may run dynamic commands, as
`vars list` does; add `--no-refresh` to use cached values. See
[`vars eval`](../commands/vars.md#vars-eval).

For ordinary leaf variables, command-line overrides win over environment
values, which win over machine values, which win over manifest defaults.
See [the complete precedence](../environment.md#variable-precedence), including
inclusion-specific values.

## Select by operating system

Conditions can inspect built-in facts:

```toml
[[actions]]
type = "create-dir"
id = "linux-cache"
dest = "~/.cache/my-tools"
when = "facts.os == 'linux'"
```

Other OS values include `macos` and `windows`. Use `unless` for the inverse
condition; an action cannot declare both. For named profiles, compare strings:
`when = "profile == 'work'"`, with a declared `profile` variable.
`batfiles facts list` prints this machine's facts. See
[conditions](../variables.md#conditions) and [host facts](../environment.md#host-facts).

## Write a value into a path

Destinations, download URLs, and Git refs can be templates, with `${...}`
around an expression:

```toml
[[actions]]
type = "create-dir"
id = "os-cache"
dest = "~/.cache/my-tools-${facts.os}"
```

On Linux this creates `~/.cache/my-tools-linux`. A template that cannot be
resolved fails its action. Write `$${` for a literal `${`. See
[templates](../variables.md#templates).

A `[vars]` value is a template too, so a variable can be built from others,
such as `email = "me@${profile}.example.com"`, and a machine that sets
`profile` changes `email` with it. See [variables](../variables.md#variables).

A field takes only `${...}`. A file rendered by a
[`template`](../actions/template.md) action also takes conditionals, loops, and
comments:

```text
{# Not written to the installed file. #}
{% if work %}
proxy = proxy.example.com
{% endif %}
{% for name in data.hosts %}
host = ${name}
{% endfor %}
```

The [template file reference](../variables.md#template-files) covers the other
forms, including loops with positions or keys and the order they run in, along
with whitespace, escaping, encoding, and limits. See also
[what counts as true](../variables.md#truthiness) and
[reading nested data](../variables.md#reading-data). For a complete example, see
[keep a setting in sync across files](settings.md).

## Set bootstrap defaults

A repository can initially disable a group until a user opts into it:

```toml
[default-disabled]
groups = ["work"]
```

List actions under `actions` the same way. An entry can also be a record with
a [condition](../variables.md#conditions), such as
`{ id = "p10k", unless = "facts.os == 'windows'" }`.

`clone` and `sync --bootstrap` offer these defaults when no `disabled.toml`
exists. To bootstrap while opting into the work group:

```sh
batfiles sync --bootstrap --enable-group work
```

Enabling a group does not make a false action condition true; set `work` as well
if using the earlier example. Defaults do not reset existing machine choices.
See [bootstrap defaults](../repoformat.md#default-disabled-bootstrap-entries).

## Discover values with commands

[Dynamic variables](../variables.md#dynamic-variables) capture a command's
output or success and cache it. Use them when a static machine choice is not
enough. Their commands run with your permissions, including during dry-run.
Included repositories need explicit permission to run them. To track a
project's latest GitHub release instead, see
[install from GitHub releases](releases.md).

To have a value captured again before its cache expires, mark it with
`batfiles vars refresh <name>`, or every cached value with `batfiles vars refresh`;
marking runs nothing. The next command that evaluates a marked value captures
it: `batfiles vars list` for leaf values right away, or `batfiles sync` for
everything the run evaluates. `batfiles sync --refresh-vars` captures every
value that run evaluates, marked or not. See
[refreshing variables](../commands/vars.md#vars-refresh).

## Choose a value by case

When a value depends on the machine, a variable can list cases instead of every
action that uses it carrying its own condition. The first case whose `when` is
true decides the value, and a case without `when` matches whatever is left:

```toml
[vars.email]
cases = [
  { when = "work && facts.os == 'macos'", command = ["corp-profile", "email"], cache = "1h" },
  { when = "work", command = ["git", "config", "--get", "user.email"] },
  { value = "me@example.org" },
]
```

With `work = "false"`, from [the first example](#declare-a-default-and-a-condition),
`email` is `me@example.org` and no command runs. On a work Mac, the first case
runs `corp-profile` and caches its answer for an hour; on any other work
machine, the second asks Git. The specific case comes before the general one,
since the first match wins, and only the chosen case's command runs.
`batfiles vars list` shows which case was chosen:

```text
email = "me@example.org" (batfiles.toml, case 3)
work  = "false" (batfiles.toml)
```

If no layer declared `work`, the first guard could not be evaluated. Rather than
fall through to the personal address, `email` would then have no value, and
`vars list` would say why: ``case 1 when cannot be evaluated: `work` is not
declared``. Write `vars.work` in a guard to read an undeclared `work` as false
instead. See [variables chosen by case](../variables.md#variables-chosen-by-case).
