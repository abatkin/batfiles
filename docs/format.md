# The `batfiles.conf` format

How a manifest is written: its sections, records, quotes, and layout.
[Manifest and actions](repoformat.md) says what each section may declare, and
each [action](repoformat.md#actions) and [remote type](remotes.md#remotes) lists
its own parameters.

[Sections](#sections) · [Records](#records) · [Continuation lines](#continuation-lines) ·
[Lists](#lists) · [Quotes](#quotes) · [Interpolation](#interpolation) ·
[Blocks](#blocks) · [Data](#data) · [Layout](#layout)

```conf
[remotes]
core: git https://git.example.com/me/core.git ref=main

[vars]
work: false

# Installed in this order.
[actions]
zshrc: symlink shell/zshrc ~/.zshrc group=shell
-      copy    @core/git   ~/.config/git when=work # An action without an ID

theme: fetch-file https://downloads.example.com/editor/theme.toml ~/.config/editor/theme.toml
  group=editor
  trigger.every=24h
```

## Sections

A section starts with its name in brackets, at the left margin. Each is optional
and written at most once, and their order means nothing.

| Section | Each record |
| --- | --- |
| `[remotes]` | `<id>: <type> ...`, a [remote](remotes.md#remotes) |
| `[forges]` | `<id>: <origin> <api> ...`, a [forge](remotes.md#forges) |
| `[actions]` | `[<id>:] <type> ...`, an [action](repoformat.md#actions). They run in the order they are written. |
| `[vars]` | `<name>: <value>`, `<name>: command=<command> ...`, or `<name>: {` and a [block](#blocks) of cases; a [variable](variables.md#variables) |
| `[default-disabled]` | `action <address> ...` or `group <address> ...`, a [bootstrap default](repoformat.md#default-disabled-bootstrap-entries) |
| `[data]` | None: it holds [TOML](#data) |

## Records

```text
[<id>:] [<type>] [<value> ...] [<key>=<value> ...] [# <comment>]
```

- **The ID** is the first word and ends with a colon, before a space or a line
  break. A record of `[remotes]`, `[forges]`, or `[vars]` needs one. An action
  without one may have `-` in its place, which only aligns the columns.
- **The type** comes next, in `[remotes]`, `[actions]`, and `[default-disabled]`.
- **Values without a key** are the required fields, in the order the record's
  reference gives. They come before every field with a key, and are never written
  as `name=value`.
- **Other fields** are written `key=value`, in any order, with no space around the
  `=` and each at most once.
- **A field with parts of its own** is written one part at a time, with dots:
  `trigger.every=24h`, `env.PREFIX=/usr`. A part that holds anything but ASCII
  letters, digits, `-`, and `_` needs quotes, as in `env."A.B"=1`.
- **A comment** starts with a `#` at the start of a word. Inside a word it is text,
  so `https://example.com/a.git#part` keeps `#part`.
- Extra spaces between words mean nothing.

## Continuation lines

A record starts at the left margin, and an indented line continues it. Blank
lines and comments may come between. There is no backslash form.

```text
tools: run "make install"
  cwd=~/src/tools
  # Where `make` installs them.
  env.PREFIX=${env.HOME}/.local
```

Batfiles refuses a line at the left margin that is not a record or a header, and
an indented one that continues nothing, and asks whether the indentation is a
mistake.

Indentation inside a [list](#lists) means nothing beyond keeping its lines off the
margin. In a [block](#blocks) of cases, a line indented further than the first
case continues the case above it. In a string that spans lines, it belongs to
the value.

## Lists

A list is written in brackets with commas, on one line or several. Its items
follow the same [quoting rules](#quotes) as any value:

```text
exclude=[private, **/*.bak, "*.{log,tmp}"]
```

A field that takes one value or a list takes `a` and `[a]` alike. `exclude=a,b` is
an error, rather than one pattern with a comma in it.

## Quotes

Text needs no quotes, whatever a field holds: `true`, `24h`, and `0600` are
written as they are. The field decides what the text means, so `work: false`,
`work: "false"`, and `work: 'false'` declare the same string, and a condition in
quotes is still a condition.

Put quotes around all of a value that:

- has a space, a comma, or a quote character in it, outside of a `${...}`;
- starts with a bracket, a brace, or `#`;
- has a square bracket in it, if it is an item of a list;
- would otherwise read as a field, as `command=whoami` does.

| Written | Escapes | `${...}` |
| --- | --- | --- |
| No quotes | None: `C:\src\tools` keeps its backslashes | Evaluated in a template field |
| `"Double quotes"` | TOML's, such as `\"`, `\\`, `\n`, and `\u00E9` | Evaluated in a template field |
| `'Single quotes'` | None | Always plain text |

Three quotes, `"""` or `'''`, hold text that spans lines, as in TOML.

These quotes belong to the manifest. A shell still reads quotes of its own in the
command it is given.

## Interpolation

In a [template field](variables.md#template-fields), `${...}` outside single quotes
is an [expression](variables.md#the-expression) that Batfiles evaluates. It is one
unit: spaces and quotes inside it need no quotes around the value, as in
`~/${data.paths["notes"]}/today`.

`$${` writes a literal `${`. Use it beside an interpolation or an apostrophe, and
single quotes otherwise. In a field that is not a template, a `${` must be written
one of these two ways, as in `copy 'files/${name}' ~/example`, and is an error
otherwise.

With `env.HOME` set to `/home/alex`:

| Where | What you write | What Batfiles expands | What arrives |
| --- | --- | --- | --- |
| Variable | `${env.HOME}/src` | `${env.HOME}` | `/home/alex/src` |
| Variable | `"${env.HOME}/my src"` | `${env.HOME}` | `/home/alex/my src` |
| Variable | `'${env.HOME}/src'` | Nothing | `${env.HOME}/src` |
| Variable | `$${env.HOME}/src` | Nothing | `${env.HOME}/src` |
| Variable | `"${env.HOME}, not $${HOME}"` | `${env.HOME}` | `/home/alex, not ${HOME}` |
| Variable | `'command=whoami'` | Nothing | `command=whoami`, which is not run |
| Shell | `command="echo ${env.HOME}"` | `${env.HOME}` | `echo /home/alex` |
| Shell | `command='echo ${HOME}'` | Nothing | `echo ${HOME}` |
| Shell | `command="echo $${HOME}"` | Nothing | `echo ${HOME}` |
| Shell | `command="echo $HOME"` | Nothing | `echo $HOME` |
| `edit-config` | `root = "${env.HOME}/src"` | `${env.HOME}` | `"/home/alex/src"` |
| `edit-config` | `root = '${workspace}/src'` | Nothing | `"${workspace}/src"` |
| `edit-config` | `roots = { all = ['${a}', "$${b}"] }` | Nothing | `{ all = ["${a}", "${b}"] }` |
| `edit-config` | `roots = ${[`<br>`env.HOME + "/src",`<br>`env.HOME + "/work"`<br>`]}` | All of it, as a list | `["/home/alex/src", "/home/alex/work"]` |
| `[data]` | `root = "${env.HOME}/src"` | Nothing | `"${env.HOME}/src"` |
| Inclusion data | `data.root="${env.HOME}/src"` | Nothing | `"${env.HOME}/src"` |

A shell then expands `${HOME}` and `$HOME` itself. `cmd`, on Windows, does not.

A string inside an expression has the
[expression language's escapes](variables.md#strings-in-an-expression), such as `\u2192`. In double
quotes, TOML's escapes are read first, so a backslash for the expression is
written twice:

| What you write | What the expression is | What arrives |
| --- | --- | --- |
| `${'\u2192'}` | `'\u2192'` | `→` |
| `"${'\\u2192'}"` | `'\u2192'` | `→` |
| `"${'\u2192'}"` | `'→'` | `→` |

## Blocks

Two kinds of record end their first lines with `{` and hold one entry to a line,
each indented, up to a closing `}`:

```conf
[vars]
editor: {
  code when="facts.os == 'macos'"
  gvim when="env.DISPLAY != ''"
  vim
}

[actions]
agent: edit-config ~/.config/my-agent/settings.json trigger=missing {
  editor.fontSize = 14
  workspace = '${workspaceFolder}'
  projects = ${[
    {"name": "frontend", "path": env.HOME + "/src/frontend"},
    {"name": "backend", "path": env.HOME + "/src/backend"}
  ]}
}
```

- **A variable's [cases](variables.md#variables-chosen-by-case)** are written like
  records without an ID or a type.
- **The [assignments](actions/edit-config.md#assignments) of `edit-config`** are
  `<path> = <value>`. The value is TOML, where text needs quotes, or a `${...}`
  alone. An expression ends at its closing `}`, however its lines are indented.

Every other field of the record goes before the `{`.

## Data

`[data]` holds [TOML](https://toml.io) up to the next section. It can start with any
header of TOML's for the table: `[data]`, a subtable such as `[data.ports]`, or an
array of tables such as `[[data.servers]]`. Assignments outside it, such as
`data.port = 8080`, are errors.

```conf
[data]
models = ["model-a", "model-b"]

[data.ports]
web = 8080
```

An [inclusion's `data.` values](actions/include-remote.md#data-for-one-inclusion)
are TOML too. In both, the number `8080` and the string `"8080"` differ, and nothing
is evaluated at any depth: `"${env.HOME}"` stores that text, and `"$${env.HOME}"`
keeps both dollar signs. See [data](variables.md#data) for the values it takes, and
the [nesting limit](variables.md#nesting-limit), which `edit-config` shares.

## Layout

[`fmt`](commands/fmt.md#fmt) writes a manifest in one layout, to 120 columns unless it
is given another width. No other command changes a manifest.

- Records with no blank line between them share their columns: the ID, the type,
  and the first value are aligned. A first value of more than 40 columns does not
  widen its column. If any of them has an ID, `-` stands in for a missing one.
- A record that does not fit has each field with a key on a line of its own, and
  then each value after the first if it still does not fit. A list that does not
  fit has each item on a line of its own. Comments, `[data]`, and values that
  cannot be split may pass the width.
- Quotes, spacing, and equivalent spellings may change. Sections, records, and
  fields keep their order, and every comment is kept. A comment on a value
  without a key may move above its record.
- `[data]` keeps its own layout, apart from whitespace at the ends of lines and
  before headers.
- Line endings become line feeds, except within a multiline string in `[data]`,
  and a byte order mark is removed.

Formatting a formatted file at the same width changes nothing.
