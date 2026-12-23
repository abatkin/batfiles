# Local state files

Machine choices, dynamic captures, action history, and what each fetched
remote holds live in these files. Directory selection
and defaults are defined by [location precedence](environment.md#location-selection).

| File | Directory | Contents | Safe to discard? |
| --- | --- | --- | --- |
| [`disabled.toml`](#disabledtoml-disabled-actions-and-groups) | Config | Persistent action/group choices | Clears choices |
| [`vars.toml`](#varstoml-machine-local-variables) | Config | Machine variable values | Clears values |
| [`data.toml`](#datatoml-machine-local-data) | Config | Machine data values | Clears values |
| [`dynamic-vars.toml`](#dynamic-varstoml-dynamic-variable-cache) | Cache | Captured command results and release tags | Yes; regenerated |
| [`releases.toml`](#releasestoml-release-cache) | Cache | Saved release resolutions | Yes; resolved again |
| [`run.lock`](#run-lock) | Cache | Empty advisory-lock file | Only while no run is active |
| [`runs.toml`](#runstoml-action-history) | State | When actions and remotes last changed, and when each action with a stateful [trigger](triggers.md#triggers) last succeeded | Yes; those actions are due again and `every` intervals restart |
| [`remotes/<id>.batfiles-source`](#materialization-stamps) | Leaf repository | What a file or archive remote's materialization was fetched from | No; `sync` refuses the materialization until it is moved aside |

Documents follow [manifest reading rules](repoformat.md#reading-the-manifest),
except that missing state files are empty documents. Mutations use the shared
[atomic writing policy](#writing).

## `disabled.toml`: disabled actions and groups

Maintained by [enable/disable commands](commands/enable-disable.md#enable-and-disable-actions-or-groups),
bootstrap, or hand edits. [Selection](cmdline.md#selecting-what-a-run-does)
defines how commands use it.

### Schema

```toml
actions = ["p10k", "core.zshrc"]
groups = ["shell", "core.gui"]
```

These are the only fields, each an array of [addresses](cmdline.md#addresses).
Malformed entries fail loading. Syntactically valid addresses are retained
without resolution or warnings, even if no current record can match them.
The two namespaces are independent.

### Semantics and lifecycle

Writes deduplicate and sort each set by dotted address text (`a-c` before `a.b`).
A mutation leaving both sets empty keeps a canonical empty file. A no-op neither
rewrites nor creates the document or its parent directories. Deleting the file
clears persistent exclusions but leaves installed content and run-only skips
unaffected.

### Bootstrap adoption

Before the first action, `clone` and `sync --bootstrap` adopt eligible leaf
[default-disabled candidates](repoformat.md#default-disabled-bootstrap-entries)
and explicit inputs in [precedence order](environment.md#bootstrap-adoption-precedence).

Candidates are offered only if no `disabled.toml` exists, including no empty
one. Explicit environment and CLI choices apply either way. A bootstrap with
no changes creates no file; changed state uses the same sets, ordering, and
writing policy as other mutations. Dry-run bootstrap uses the computed choices
without persisting them.

Run-only skip variables and options never persist here. See
[bootstrap command behavior](commands/clone.md#what-the-bootstrap-decides) for
conditions, reporting, and failures.

## `vars.toml`: machine-local variables

Maintained by [`vars set` and `vars unset`](commands/vars.md#vars-set), or hand edits.
See [variable precedence](environment.md#variable-precedence) for how stored
values combine with other layers.

### Schema

```toml
editor = "nvim"
profile = "work"
work = "true"
```

Keys follow [variable-name syntax](repoformat.md#names-and-ids); all values are
strings, including the empty string. Invalid keys or non-string values fail
the whole document. Writes sort by key.

### Semantics and lifecycle

Setting an identical value or unsetting an absent key succeeds without rewriting
or creating the document or its directory. Removing the last key keeps an empty file. Deleting
`vars.toml` removes machine values without altering installed content.
Argument validation and output belong to the [command reference](commands/vars.md#what-the-three-of-them-share).

## `data.toml`: machine-local data

Maintained by hand; batfiles only reads it. Its keys replace the leaf manifest's
[`[data]`](variables.md#data) keys, as
[data precedence](environment.md#data-precedence) describes.

```toml
debug = true
models = ["model-c"]
```

The document is the mapping itself, with no `[data]` header: a `[data]` table
here is a key named `data`. Values follow the
[rules for `[data]`](variables.md#data), and an unsupported one fails the whole
document. Every command that works out the leaf's variables reads the file, and
fails if it exists but cannot be read.

## `dynamic-vars.toml`: dynamic-variable cache

Stores [dynamic-variable](variables.md#dynamic-variables) captures for reuse.

### Schema

Leaf keys are variable names; remote keys are `remote:<remote-id>.<name>`, using
the leaf's `[remotes]` ID. Any other key makes the document malformed; a valid
key whose declaration no longer exists does not, and nor does an entry whose
`from` no declaration resolves to. Such entries serve nothing. Each key holds an array of
entries, one for each [resolution](variables.md#templated-fields) of its
declaration: a declaration whose fields read variables can resolve differently
in different inclusions or on different runs.

```toml
[[email]]
value = "me@example.org"
captured-at = "2026-11-20T12:00:00Z"
from = "47e5688ba9efa1df733f8bd3e498204a6a9e4d2d9670c063bfa306340a8e5030"

[["remote:work.repo_mail"]]
value = "me@work.com"
captured-at = "2026-11-27T12:00:00Z"
from = "92555eefc8364efa63808168ba96750b5177792bff58e5944a0e6a399c9a9dcc"

[["remote:work.repo_mail"]]
value = "me@home.org"
captured-at = "2026-11-27T12:00:00Z"
from = "70174e79429a8183b6ef2d157a4c97698bf209254e3c02e7d28206a07580939e"

[["remote:core.has_op"]]
value = "true"
captured-at = "2026-06-19T12:00:00Z"
stale = true
from = "08668dd4ffb24bf0effb2104ca4327e55e14f0341067e566cfe61c78678873e6"
```

| Field | Required | Holds |
| --- | :---: | --- |
| `value` | yes | The captured string |
| `captured-at` | yes | When it was captured, as an RFC 3339 timestamp string |
| `stale` | no | `true` once [`vars refresh`](commands/vars.md#vars-refresh) has marked the entry stale; absent means `false`, and `false` is not written |
| `from` | yes | A fingerprint of the resolved declaration that captured it: 64 lowercase hexadecimal digits |

`from` is the SHA-256 of the declaration's value-determining fields as they
resolved: its `command`, as a string or a list, and its `capture`, the default
included. `cache` and `command-timeout` do not change the value and are not
part of it.
The file never records a resolved field, so what a field read from a variable
or the environment, such as a token passed to a status command, is not written
to it. A cache that lists the same fingerprint twice under one key is invalid:
each entry belongs to a different resolution. So is any unknown field, a
`from` that is not a fingerprint, a `stale` that is not a boolean, a TOML
datetime value, or a key written as a single table, `[name]`, rather than an
array. A key holding an empty array, `name = []`, holds no entries.

A captured value can still be a credential, such as one read by `op read`, so
batfiles makes the file readable only by its owner: on Unix, mode `0600`, from
the moment the replacement is created and whatever the file's mode was before.
On Windows the file gets its directory's default access. The default cache
location is under the user's profile, which other users cannot read.

A key keeps at most eight entries in the file: when the cache is written, the
eight with the newest `captured-at` stay and older ones are dropped. Serving an
entry does not renew its timestamp. A command still serves every resolution it
captured, however many, and a resolution dropped from the file captures again on
a later run; `--no-refresh` finds no value for it.

### Freshness and refresh behavior

An entry serves the resolution its `from` fingerprints. A declaration resolves
its [fields](variables.md#templated-fields), then looks under its key for the
entry whose `from` is the resolution's fingerprint; the other entries under the key belong to
other resolutions and count as **absent** for freshness, refresh, and failure
fallback. Editing a declaration's command or capture mode, or changing a variable one of its fields reads, therefore captures again at
once, and never serves another resolution's value. The earlier resolution's
entry stays, and serves it again if the inputs change back.

An entry is fresh while its age is less than the declaration's `cache` duration
and it is not marked `stale`; otherwise it is stale. A marked entry is stale at
any age. Future timestamps count as age zero.

| Invocation | Cache use |
| --- | --- |
| Action execution, normal `vars list`, or normal `vars eval` | Reuse fresh entries; capture stale or missing declarations |
| `--refresh-vars` | Capture every evaluated declaration regardless of freshness |
| `vars list --no-refresh`, `vars eval --no-refresh` | Capture and write nothing; report fresh, stale, marked, or missing values, and keys holding entries only for other resolutions ("cached for a different declaration") |
| `vars refresh` | Capture nothing; mark every entry under the selected keys stale |

`vars refresh` selects entries by cache key, not by resolution, so the mark
waits in the cache until a command resolves the declaration that owns the
entry. It then counts as stale like any other.

A successful capture writes its value, completion timestamp, and `from`,
replacing the entry of the same resolution or adding one, and leaves it
unmarked. A
failed [command](environment.md#how-dynamic-commands-are-run) retains and
uses any previous value of the same resolution, fresh or stale, warning with
its real age, and keeps any mark for a later retry. The warning names the
variable, not the resolution, so two resolutions of one declaration that both
fall back warn alike. Without one, the variable has
[no value](variables.md#variables-with-no-value), and batfiles prints no
warning of its own: every variable is evaluated, including ones nothing reads,
such as a macOS-only command on Linux. The reason, such as `command exited with
status 127`, appears where the variable is read by its bare name, and in
[`vars list`](commands/vars.md#vars-list) and `-vv`. A command's standard error
is still [inherited](environment.md#how-dynamic-commands-are-run), so its own
diagnostic, such as `sh: op: not found`, can still appear unless `--quiet` is
given. A [field](variables.md#templated-fields) that fails to resolve leaves
nothing to match an entry against, so the variable always has no value.

A status command that cannot start is an exception: use `"false"` for this run
regardless of cached contents, warn, and write nothing. Failure to start a
stdout command uses the ordinary fallback.

### When declarations are evaluated

A declaration is resolved when its
[scope](environment.md#variable-precedence) is built, with every other variable
in it, capturing or serving the cache as the
[freshness rules](#freshness-and-refresh-behavior) decide: the leaf's when a command starts, before remotes are materialized, and an
inclusion's when it opens. Declarations are resolved along with the scope's
templates, in its
[evaluation order](variables.md#when-a-template-is-evaluated). Templates
read what a declaration resolved to: a value, or no value. Each opened remote
declares its commands only if the leaf [allows](remotes.md#git) them. Only the declaration in force is resolved: one that a `vars.toml`,
`BATFILES_VAR_*`, or `--var` value overrides, or a remote's that a leaf value
overrides, never runs. Of a variable
[chosen by case](variables.md#variables-chosen-by-case), only the chosen
case's `command` is resolved, under the variable's key;
an unchosen case captures nothing. Unopened inclusions capture nothing. A leaf declaration
resolves once, in the leaf; a remote's resolves in each inclusion of it, and
captures once per command for each distinct resolution. `vars list` and `vars eval` resolve only
the leaf. `vars refresh` evaluates no declaration.

Once an inclusion opens, disables and skips do not change declaration behavior.
Dry runs run commands and save captures on the same terms.

### Lifecycle

- A missing file is an empty cache. A command with no dynamic declaration in
  force neither reads nor creates it, and `vars refresh` does not create it;
  the run lock may still create its directory. A case variable in force with a
  `command` case its manifest may run counts as a dynamic declaration whichever
  case is chosen.
- A malformed file fails the command before any declaration runs, when the
  first scope with a dynamic declaration in force is built, and is left
  untouched. A command whose only dynamic declarations are overridden, such as
  `sync --var tag=pinned`, never reads it. Deleting it is the remedy, and is
  always safe: the next run captures again.
- The document is [rewritten](#writing) only when something changed. A
  [cycle](variables.md#when-a-template-is-evaluated) among a scope's variables
  fails the command before anything in that scope is captured. Values the leaf
  or an earlier inclusion captured before a later inclusion's cycle fails the
  command are still saved, so a retry finds them cached. Whether it reuses them
  or runs those commands again follows the
  [freshness rules](#freshness-and-refresh-behavior), as for any cached value.
  Saving values a command captured is best effort: a document that cannot be written
  warns rather than fails, and the values captured still decide that run.
  Saving the marks `vars refresh` adds is the command's whole purpose, so a
  failure to write exits 1 and reports nothing as marked.

## `releases.toml`: release cache

Stores [release source](remotes.md#release-sources) resolutions for reuse
by `sync`. The [resolving rules](remotes.md#resolving-a-release) decide
when an entry is used.

### Schema

Keys are the leaf's `[remotes]` IDs. Each holds an array of entries, one for
each set of inputs the remote's source has resolved with:

```toml
[[tool]]
from = "4b1c8e0f2a9d7b6c5e3f1a0d9c8b7a6f5e4d3c2b1a0f9e8d7c6b5a4f3e2d1c0b"
resolved-at = "2026-12-07T12:00:00Z"
api = "https://api.github.com"
repository-id = 922514152
repository = "owner/tool"
release-id = 7
tag = "v1.0"
immutable = true

[tool.payload]
id = 101
name = "tool-x86_64-unknown-linux-gnu.tar.gz"
size = 4813
digest = "sha256:22081ff92af408f11079f76879decb09a8120755b6564e09d52bf31c4bb05231"

[tool.checksums]
id = 102
name = "SHA256SUMS"
size = 88
```

| Field | Required | Holds |
| --- | :---: | --- |
| `from` | yes | A fingerprint of the inputs: 64 lowercase hexadecimal digits |
| `resolved-at` | yes | When the forge answered, as an RFC 3339 timestamp string |
| `api` | yes | The forge's API base |
| `repository-id`, `repository` | yes | The repository's ID and its `OWNER/REPO`, as the forge gave them |
| `release-id`, `tag` | yes | The release's ID and tag |
| `immutable` | no | `true` when the forge said the release is immutable; absent means `false` |
| `payload` | yes | The asset chosen |
| `checksums` | no | The `checksums` file, when the source names one |

An asset holds its `id`, `name`, `size`, and the
`digest` the forge published for it, if any, under whatever algorithm it named,
with a supported algorithm's name and digest lowercased. The two are written
together, from one answer, and replaced together.

`from` is the SHA-256 of the inputs the result depends on as they resolved:
the forge's `api` and `origin`, the repository, the release (latest, or the
tag), the `checksums` pattern, and the asset's name or glob; or, for an asset
chosen for the host, `libc`, `glibc-min`, what the remote's type installs, and
the host's `facts.os`, `facts.arch` (`powerpc64le` for a little-endian
`powerpc64`), `facts.libc`, and `facts.glibc`. An entry
serves only the inputs its `from` fingerprints; the remote's other entries
belong to other inputs and count as absent.

A key that is not a remote ID, two entries of one key with the same `from`, an
unknown field, or a malformed value makes the document malformed, and a command
that needs it fails. Parse errors include the line and column when available
and omit the source excerpt. An entry without the `checksums` file its remote's source
names fails that remote, naming it and the file. A remote keeps at most eight entries in the file: when the
cache is written, the eight with the newest `resolved-at` stay. Using an entry
does not renew its timestamp, including when it is used because the forge could
not be asked.

### Lifecycle

A missing file is an empty cache. A run that resolves no release remotes
leaves the file untouched. Batfiles writes the file when a forge answers
or when it reads a legacy `download` string on a payload or checksum
asset. It ignores the string and drops all such fields on save, even when
reusing a fresh entry. The [release resolution rules](remotes.md#resolving-a-release)
determine when a dry run updates an entry or keeps its original `resolved-at`.

A remote whose materialization fails keeps the entries it had before the run,
so a later run does not fall back on the failed replacement. Only writing the
cache can evict entries. You can safely delete the file. The next `sync` asks
each forge again, which counts against its rate limit.

## `runs.toml`: action history

Records what [triggers](triggers.md#triggers) read: when each action and remote
last [changed](triggers.md#what-changed-means), and when each action whose
trigger is `once`, `every`, or `after` last [succeeded](triggers.md#success). Only `sync`,
`clone`, and the apply commands read or write it.

### Generations

Each run that writes takes a generation: one more than the `generation` the
document last saved. Changes and successes record the generation of the run
that made them, so they can be ordered without relying on the clock. A run
holds the [run lock](#run-lock) from reading the document to saving it, so no
two writing runs share a generation. Only `every` reads the success's time.

### Schema

```toml
generation = 12

[actions.mise]
last-changed = 12

[actions.mise-install]
last-success = "2026-06-19T12:00:00Z"
success-generation = 12

[actions."corp.rebuild-cache"]
last-changed = 9

[remotes.mise]
last-changed = 12
```

| Key | Type | Meaning |
| --- | --- | --- |
| `generation` | non-negative integer | The generation of the run that last saved the document. Required. |
| `actions` | table of action records | Keyed by action [address](cmdline.md#addresses): the bare ID for a leaf action, the qualified address for a contributed one. |
| `remotes` | table of remote records | Keyed by the leaf's remote ID. A remote and an action of the same name have separate records. |

| Record field | Type | Meaning |
| --- | --- | --- |
| `last-changed` | non-negative integer | The generation of the last run in which the action or remote changed. Absent means never. |
| `last-success` | RFC 3339 string or offset datetime | Actions only: when the action last succeeded. Absent means never. |
| `success-generation` | non-negative integer | Actions only: the generation of that success. Absent means `after` treats the action as never having succeeded. |

Every record field is optional. Unknown fields, keys that are not addresses or
IDs, and datetimes without an offset are invalid.

Only an action or remote with an ID gets a record. A child an inclusion
contributes is recorded under its qualified address, and its change is also
its inclusion's.

### Semantics and lifecycle

- A missing file is an empty document, at generation 0.
- The run reads the document before it materializes remotes. A malformed file
  fails the command there, and is left untouched.
- The run records each change and success in memory as each remote or action
  completes, and saves the document once, when the run ends, whether it
  succeeded or failed after reading it. A failure in materialization, assembly,
  or preparation still saves the changes made before it. A run that recorded
  nothing does not write. A process killed outright loses what its run
  recorded. A dry run records and writes nothing.
- A write that fails warns; it does not change the command's exit status.
  Losing a success can repeat an action; losing a change can leave an `after`
  action undone until its target next changes.
- A future `last-success` counts as age zero.
- Records whose address or ID matches nothing current are retained, as in
  `disabled.toml`, so a skipped, excluded, or unreached follower still sees the
  changes it has not handled. Renaming an action's ID starts it fresh. Changing
  its other fields resets nothing.
- Deleting the file breaks nothing: actions with `once`, `every`, and `after`
  triggers are due again, since none has succeeded, and `every` intervals
  restart. A file action among them then compares its destination, so it can
  back up and replace local edits.

### The earlier layout

A document without a top-level `generation` value is read in the earlier
layout, which keyed `run` actions directly by address:

```toml
[mise-install]
last-success = "2026-06-19T12:00:00Z"

["corp.rebuild-cache"]
last-success = "2026-06-18T08:00:00Z"
pending = true
```

It is read as generation 0. Its successes keep their times, and count as
generation 0 for `after`, which has no change older than them. An entry with
`pending = true` keeps its time but no generation, so an `after` command runs
once more. The next save writes the current layout.

## Materialization stamps

Beside each file or archive remote's materialization, the stamp
`remotes/<id>.batfiles-source` in the leaf repository records what it was
fetched from. [Materialization](remotes.md#materialization) compares it with
the declaration to keep the materialization, fetch it again, or refuse it.

### Schema

A stamp is the remote's `type` and the resolved fields its type declares: `url`
or a `release` table, `sha256`, and `executable` and `decompress` for a file or
`archive-root`, `include`, `exclude`, and `executable` for an archive. A filter
is recorded as a list, and an unset flag or field is left out. A release
source's stamp, for a file remote checked against a checksum file:

```toml
type = "file"
executable = true

[release]
forge = "corp"
api = "https://ghe.example.com/api/v3"
origin = "https://ghe.example.com"
repository = "owner/tool"
tag = "v1.0"
asset = "tool-linux"
checksums = "SHA256SUMS"
verify = "digest"

[release.payload]
repository-id = 42
repository = "owner/tool"
release-id = 7
tag = "v1.0"
id = 101
name = "tool-linux"

[release.verified]
size = 21
digests = ["sha256:33ba170df335478d950ecb569a9a008c6de9cb6145a95b282e4839fea4aeaf06"]

[[release.verified.evidence]]
kind = "forge-digest"

[[release.verified.evidence]]
kind = "checksum-file"
line = 2
entry = "33ba170df335478d950ecb569a9a008c6de9cb6145a95b282e4839fea4aeaf06  tool-linux"

[release.verified.evidence.asset]
repository-id = 42
repository = "owner/tool"
release-id = 7
tag = "v1.0"
id = 201
name = "SHA256SUMS"
```

| `release` field | Required | Holds |
| --- | :---: | --- |
| `forge`, `api`, `origin` | yes | The forge's name, API base, and origin |
| `repository` | yes | `OWNER/REPO`, as the manifest's `repo` resolved |
| `tag` | no | The tag; absent for the latest release |
| `asset` | no | The asset's name or glob; absent when it is chosen for the host |
| `libc`, `glibc-min` | no | For an asset chosen for the host: `libc`, `auto` by default, and `glibc-min` if set |
| `checksums` | no | The checksum file's name or glob |
| `verify` | yes | `digest` |
| `payload` | yes | The asset installed |
| `verified` | yes | What verified its bytes |

An asset, the `payload` or a piece of evidence's, holds its repository's
`repository-id` and `repository`, its release's `release-id` and `tag`, and its
own `id` and `name`, as the forge gave them; only the IDs identify it.
`verified` holds the bytes' `size`, their `digests` as `<algorithm>:<hex>`,
`immutable = true` if the forge said the release is immutable, and an
`evidence` entry for each claim they matched, in the order checked. Its
`kind` is `forge-digest`, `manifest-pin` for the remote's `sha256`, or
`checksum-file` with the file's `asset`, the `line` of the asset's record,
counted from 1, and the record itself as `entry`. No URL the bytes were
requested from, redirect, or credential is recorded.

A materialization is current when its stamp records the declaration as it
resolves now, and for a release the same payload IDs: what verified the bytes
is not compared. A stamp that is not one this build writes, that names neither
or both of a URL and a release, or whose release has no `verified`, claims
nothing.

### Lifecycle

A stamp is written once its materialization is in place, through the atomic
[writing](#writing) policy. Once new content is complete and verified, and
before it is published, the earlier stamp is removed, so a stamp never
describes bytes it was not written for, even when the process stops in
between; if publication then fails and the earlier materialization is back in
place, its stamp is written again. A Git materialization at the path removes
any stamp beside it. A dry run writes no stamp.

### Recovering an unstamped materialization

A materialization with no stamp is not batfiles' to replace: `sync` refuses it
under every conflict policy, naming it. That is the state a failed stamp write
leaves, after new content was published, and a run stopped between publication
and stamping. The failure names the materialization, the stamp that could not
be written, and the cause. To recover, fix the cause, move the materialization
aside, and run `sync` again, which fetches and stamps it afresh. Nothing else
is needed: the materialization and its stamp are the whole record.

## Run lock

An exclusive advisory lock on `<cache-dir>/run.lock`, held for the command's
whole run, prevents overlapping state operations by commands sharing that cache.

| Takes the lock | Does not take it |
| --- | --- |
| `sync`, apply commands, `clone`, enable/disable commands, `vars set`, `unset`, `refresh`, normal `list`, normal `eval` | `vars get`, `list --machine-only`, `list --no-refresh`, `eval --no-refresh`, `eval --no-manifest-vars`, `facts list`, `init`, `version`, `update` |

Dry runs take it too. The lock is acquired after resolving roots and before
reading state, creating the directory and file if needed. `clone` does so after
cloning and before bootstrap, allowing a cache inside the new repository.

There is no wait: contention, or failure to create/open/lock the file, exits 1
naming the path before state is read or changed. Any repository already cloned
is kept. The file stays empty and is never removed by batfiles; process exit
releases the lock, so a leftover file blocks nothing.

Different cache directories do not exclude each other, even with shared config.
Editors and other programs are not excluded. Delete the file only when no run
is active.

## Writing

Every mutation of a document batfiles owns is a whole-document rewrite:

1. Build and serialize the complete replacement in memory.
2. Exclusively create a temporary file in the destination directory, apply
   existing destination permissions (owner-only for the dynamic-variable
   cache), and write the replacement.
3. Atomically rename the temporary file over the destination.

The rename is the commit point. Concurrent readers see either the complete old
document or the complete new document, never a torn write. If anything fails
before the rename, cleanup attempts to remove only the temporary file created
by that invocation; the destination keeps what it had. An occupied temporary
path, including a symlink, is refused without truncating or removing it.

Consequences of this policy:

- Comments and original key order are not preserved; a rewritten file uses the
  serializer's canonical order.
- Batfiles creates no `.bak` or recovery sidecar files.
- The documents themselves are not locked. The [run lock](#run-lock) keeps two
  batfiles runs sharing a cache directory from interleaving, but a
  read-modify-write that races any other writer can lose a logical update — the
  last writer wins — although neither publishes a partial document.
- Atomicity is not crash durability. Neither the temporary file nor its directory
  is fsynced, so a power loss may lose a just-written document.
- A new file and its parent directories honor the process umask. A replacement
  keeps the permissions of the document it replaces, and acquires them while the
  temporary file is still empty, so a deliberately restricted document is never
  briefly readable through a world-readable sibling.
  [`dynamic-vars.toml`](#dynamic-varstoml-dynamic-variable-cache) is the
  exception: its temporary file is created owner-only on Unix, so a new or
  replaced cache is never readable by anyone else.

Bookkeeping writes follow this policy in [dry runs](cmdline.md#dry-run-behavior)
too; the dry-run exceptions for bootstrap and `runs.toml` are described above.
