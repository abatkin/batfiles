# `edit-config`

Declares the values of chosen settings in one JSON, JSONC, TOML, or YAML file,
and leaves the rest of the file to you and the programs that write it.

```toml
[data]
models = ["model-a", "model-b"]

[[actions]]
type = "edit-config"
id = "agent-settings"
dest = "~/.config/agent/settings.json"

[[actions.values]]
path = ["provider", "availableModels"]
expression = "data.models"

[[actions.values]]
path = ["editor.formatOnSave"]
value = true

[[actions.values]]
path = ["statusLine", "command"]
template = "bash ${env.HOME}/line.sh"
```

Every sync compares these three settings with the file. If one differs, only its
text is replaced:

```diff
 {
   "token": "kept as it is",
   "provider": {
-    "availableModels": ["model-a"]
+    "availableModels": ["model-a", "model-b"]
   },
   "editor.formatOnSave": true,
   "statusLine": {
     "command": "bash /home/alex/line.sh"
   }
 }
```

| Field    | Type   | Required | Description                                                     |
|----------|--------|:--------:|-------------------------------------------------------------------|
| `dest`   | [template string](../variables.md#templates) |   yes    | The file to edit, or to create where nothing is. `~` is the home. |
| `values` | list of assignments | yes | At least one [assignment](#assignments). |
| `format` | string | no | `"json"`, `"jsonc"`, `"toml"`, or `"yaml"`. See [formats](#formats). |
| `trigger` | [trigger](../triggers.md#triggers) | no | When the values are checked. Defaults to `"always"`. |

## Assignments

| Field    | Type   | Required | Description                                                     |
|----------|--------|:--------:|-------------------------------------------------------------------|
| `path` | list of strings | yes | The keys that lead to the value, from the top of the file. Never empty. |
| `value` | any TOML value but a date or time | one of these | The value, as written. |
| `expression` | [expression](../variables.md#the-expression) | one of these | What gives the value, with its type. |
| `template` | [template string](../variables.md#templates) | one of these | What gives the value, as a string. |

An assignment with none of `value`, `expression`, and `template`, or with more
than one, is a load error.

**A path is a list of literal keys** in every format. `["editor.formatOnSave"]`
is one key with a dot in it; `["editor", "formatOnSave"]` is a key inside an
object. A path leads through objects only: it cannot name a list's item, and
nothing in it is a wildcard. Objects that are missing on the way are created. A
file where something else is in the way, `null` included, is an error.

**The whole value at the path is replaced.** Assigning a table drops any key the
file has there and the table does not; to keep such keys, assign the inner ones
by their own paths. Assigning a list replaces the list.

**`value`** takes what [`[data]`](../variables.md#data) takes, nested tables and
empty lists included, up to the same [nesting
limit](../variables.md#nesting-limit). It is not a template: `"${env.TOKEN}"` is
assigned as it is written.

**`expression`** is the text inside a `${...}`, without the braces, and keeps the
type of its result: a list stays a list, and `8080` a number. It may give a
string, number, boolean, list, or dictionary with string keys, but not null.

**`template`** is text with `${...}` in it, and always gives a string: where
`expression = "data.port"` assigns the number `8080`, `template = "${data.port}"`
assigns `"8080"`. As in any template, `$${` writes a literal `${`. Each `${...}`
must evaluate to a string, number, or boolean.

An expression or template reads what a condition on the action reads, and `env`.
In an included manifest, that is the
[inclusion's](include-remote.md#data-for-one-inclusion) variables and data, and
`env` only with
[`allow-env-templates`](include-remote.md#templates-and-the-host-environment).
It cannot read the file being edited.

One action may not assign the same path twice, nor a path inside another it
assigns. Separate actions may edit one file; they run in order, each making its
own backup.

Removing an assignment, or the action, leaves the value in the file.

## When a value is assigned

An assigned value and the one in the file match if their types and contents do:
spacing, quoting, comments, and the order of an object's keys do not count, the
order of a list does, and the integer `1` is not the float `1.0`. If everything
matches, Batfiles leaves the file untouched, creates no backup and records
no change for `after` triggers.

With `trigger = "missing"`, only paths the file does not have are assigned, one
by one, so you can change a value once it is there. `false`, `0`, an empty
value, and `null` are there. An expression or template for a path that is there
is not evaluated. [`--refresh-content`](../safety.md#refreshing-seeds) assigns every
path that differs, as the other triggers do.

If any value is to change, the file is a
[conflict](../safety.md#conflicts-and-backups), settled once for the whole
action: it is backed up and replaced, asked about under `--interactive`, and
kept under `--no-overwrite`, which keeps an existing file without reading it.

All the values are worked out, and the edited text built in memory and read back
to check that no other setting changed, before anything is written; the file is then
replaced once. If any assignment fails, none is made. A
[dry run](../cmdline.md#dry-run-behavior) does all of this but the writing.

At `-v`, Batfiles lists the paths it assigns. Diagnostics may quote expressions
and templates as written in the manifest, so avoid putting secrets directly in
them. Batfiles never prints evaluated assignment values, values an expression or
template reads from the environment or data, or the contents of the destination
file.

## What is preserved

Batfiles makes targeted edits to the existing document and preserves the values
of settings it does not manage. It never reformats the entire document as a
fallback.

Existing formatting, comments, whitespace and line endings are preserved on a
best-effort basis. Comments and formatting associated with a replaced value may
be lost.

Some otherwise valid documents and edits are unsupported. If Batfiles cannot
safely determine or verify the effect of an edit, it refuses the edit and leaves
the original file unchanged.

New keys follow the last entry of their object, or of the closest object the file
has, in the layout of what is around them. In TOML, a new table gets a header,
unless the table it goes in is inline or written with dotted keys.

The file is replaced, not written in place. It keeps its permissions, apart from
any setuid, setgid, or sticky bit, and a new file gets those the umask gives
one, which usually let every user on the machine read it. To keep a new file
private, create it yourself first. Each [backup](../safety.md#conflicts-and-backups)
is a whole copy of the file as it was, secrets included, and is never deleted.

`dest` must be a regular file or vacant. A symlink there is refused, wherever it
leads: name the file it leads to instead.

**Close the program that owns the file first**, if it rewrites its settings while
running. Batfiles checks that the file has not changed just before replacing it,
and stops if it has, but a write after that check goes to the backup, or is lost
if you chose to overwrite. See [concurrent
writers](../safety.md#concurrent-writers).

## Formats

Without `format`, the end of the destination's name decides: `.json`, `.jsonc`,
`.toml`, `.yaml`, or `.yml`, in any case. Any other name needs `format`.

A file that is not valid, or that cannot be edited without touching something
else, is refused with the line or path at fault, and left as it is. Other than
in the key of an assigned path, a repeated key in JSON or YAML is kept. The file
must be UTF-8 text with an object at its top level. One nested more than 80 deep
may be refused.

- **JSON** is strict. Many programs accept comments or trailing commas in a
  `.json` file; for those, set `format = "jsonc"`. An empty file is not valid.
- **JSONC** is JSON with `//` and `/* */` comments and trailing commas.
- **TOML**. An assignment is refused where it would mean moving other text:
  - replacing a whole table that is written with dotted keys, as in
    `server.port = 1`, or whose headers have other tables between them;
  - adding to a table written with dotted keys inside an inline table;
  - replacing a table that has a header with something that is not a table,
    unless it directly follows the entries of the table it goes in.
- **YAML** 1.2, one document. A file is refused if it has an anchor, alias, tag,
  `<<` merge key, `%` directive, second document, `?` key, or a key that is a
  list or object. So is a path through a key that YAML reads as something other
  than a string, such as an unquoted `true` or `on`; quote it in the file.
  A value that YAML 1.1 and 1.2 read differently, such as `yes`, `010`, or an
  unquoted date, matches nothing, so assigning it rewrites it in a form both
  read alike.

TOML dates, JSON and YAML nulls, and numbers outside the range batfiles handles
are preserved where they are, but cannot be assigned.

See [common action fields](../repoformat.md#actions) for `id`, `group`, and
conditions.
