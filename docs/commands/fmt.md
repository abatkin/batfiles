# `fmt`

```text
batfiles fmt [--width <columns>] [--check | --dry-run]
```

Format the `batfiles.conf` of the
[selected repository](../environment.md#location-selection) in place.
[Layout](../format.md#layout) says how records are aligned and wrapped, and what
else may change.

| Option | Purpose |
| --- | --- |
| `--width <columns>` | Wrap to this many columns, a positive integer; 120 by default |
| `--check` | Write nothing; exit 1 if formatting would change the file, and 0 if not |
| `--dry-run` | Write nothing; report whether formatting would change the file |

The file is reported only if it changes, as `formatted <path>`, or as
`would format <path>` in a dry run, which adds a note if the file is a
[symlink](#what-it-reads-and-writes). `-v` also reports one that is `unchanged`.
`--check` fails with an error that names the file, which `--quiet` keeps.

The width is not remembered. A repository that uses another one passes the same
`--width` every time, to `--check` too.

## Line endings

Git can check files out with Windows line endings, which `--check` reports as not
formatted. This line in the repository's `.gitattributes` keeps line feeds on
every machine:

```text
batfiles.conf text eol=lf
```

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
[atomically](../state.md#writing), keeping its permissions, apart from any setuid,
setgid, or sticky bit on Unix. If they cannot be read or applied, the file is left
as it was. Until it takes the file's place, the replacement can be read only by its
owner on Unix.

`batfiles.conf` must be a regular file, or a symlink to one. A symlink can be read
with `--check` and `--dry-run`, but is never replaced: formatting it in place fails
if it would change anything.

Just before replacing the file, `fmt` reads it again, and fails if it changed in
the meantime, such as by an editor saving it. The replacement then takes the
permissions the file has at that point. Only a change in the instant between these
steps and the replacement can be lost.

See [global options](../cmdline.md#global-options) and
[output conventions](../cmdline.md#output-streams).
