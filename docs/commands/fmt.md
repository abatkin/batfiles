# `fmt`

```text
batfiles fmt [--width <columns>] [--check] [--dry-run]
```

Format the `batfiles.conf` of the
[selected repository](../environment.md#location-selection) in place.

| Option | Purpose |
| --- | --- |
| `--width <columns>` | Wrap to this many columns, a positive integer; 120 by default |
| `--check` | Write nothing; exit 1 if formatting would change the file, and 0 if not |
| `--dry-run` | Write nothing; report whether formatting would change the file |

The file is reported only if it changes, as `formatted <path>`, or as
`would format <path>` in a dry run. `-v` also reports one that is `unchanged`.
`--check` fails with an error that names the file, which `--quiet` keeps. With
both options, the dry run's line is printed and `--check` decides the exit
status.

The width is not remembered. A repository that uses another one passes the same
`--width` every time, to `--check` too.

## The layout

```conf
[actions]
# Records with no blank line between them share their columns.
zshrc:   symlink shell/zshrc       ~/.zshrc group=shell
aliases: symlink shell/aliases.zsh ~/.config/zsh/aliases.zsh group=shell

theme: fetch-file https://downloads.example.com/editor/theme.toml ~/.config/editor/theme.toml
  group=editor
  trigger.every=24h
```

- The ID, the type, and the first value are aligned among neighboring records. A
  first value of more than 40 columns does not widen its column.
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

## What it reads and writes

`fmt` works from the manifest's text alone, so the same file and width give the
same result on every machine. It runs no command, evaluates no variable,
condition, or template, contacts no network, and opens no included manifest or
clone list. It reads and writes no [machine state](../state.md) and does not take
the [run lock](../state.md#run-lock).

A manifest with a syntax error, a malformed `${...}` included, is
[reported](../repoformat.md#reading-the-manifest) and left alone. One that breaks
any other rule, such as an unknown field or a duplicate ID, is still formatted.

Before replacing the file, `fmt` reads its own output back and compares it with
the original. If the meaning or the comments differ, it reports a bug in batfiles
and leaves the file as it was.

A file that would not change is not written. Otherwise it is replaced
[atomically](../state.md#writing), keeping its permissions; if they cannot be read
or applied, the file is left as it was. A `batfiles.conf` that is a symlink can be
read with `--check` and `--dry-run`, but is never replaced: formatting it in place
fails if it would change anything.

See [global options](../cmdline.md#global-options) and
[output conventions](../cmdline.md#output-streams).
