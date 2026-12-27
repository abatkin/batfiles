# Manage files and downloads

Choose an action based on how the installed content should behave after the
first run. All actions run in declaration order. Give actions an `id` when you
want to select them individually.

## Choose an action

| Need | Action | On later runs |
| --- | --- | --- |
| Use the repository's live file or directory | [symlink](../actions/symlink.md) | Keep or correct the link; Unix only |
| Link each direct child into an existing directory | [symlink-dir](../actions/symlink-dir.md) | Manage child links; Unix only |
| Ensure a directory exists | [create-dir](../actions/create-dir.md) | Keep an existing directory |
| Install an editable starting file or tree | [copy](../actions/copy.md) | Keep an occupied destination |
| Seed each direct child into a directory | [copy-dir](../actions/copy-dir.md) | Keep occupied child destinations |
| Generate a text file from variables and data | [template](../actions/template.md) | Keep an occupied destination |
| Assign some settings in a file a program also writes | [edit-config](../actions/edit-config.md) | Compare those settings, and edit any that differ |
| Download one file | [fetch-file](../actions/fetch-file.md) | Keep an occupied destination |
| Download and unpack a tree | [fetch-archive](../actions/fetch-archive.md) | Keep an occupied destination |
| Maintain a Git checkout | [git-clone](../actions/git-clone.md) | Update conservatively |
| Maintain a list of Git checkouts | [git-clone-list](../actions/git-clone-list.md) | Process each entry |
| Run another repository's actions | [include-remote](../actions/include-remote.md) | See [composition](composition.md) |
| Run a command | [run](../actions/run.md) | As its trigger says |

Copies, generated files, and downloads are *seeds*: after installation, the
local content is allowed to diverge. A seed's ordinary run does not compare or
overwrite it, unless you give the action another
[trigger](../triggers.md#what-a-due-file-action-does): `trigger = "always"`
keeps the destination current on every sync.

What you want to happen to a local change can settle the choice:

| Installed as | After you edit it | After you delete it |
| --- | --- | --- |
| Live link: `symlink` | The repository's file has changed too | Linked again |
| Editable copy: `copy` | Your edit is kept | Copied again |
| Synchronized copy: `copy` with `trigger = "always"` | Backed up and replaced | Copied again |
| Generated file: `template` | Your edit is kept, or with `trigger = "always"`, backed up and replaced | Rendered again |
| Selected settings: `edit-config` | An assigned setting is set back, after a backup of the file. Every other setting is kept. | An assigned setting is added again. A deleted file returns with only the assigned settings. |

These are the effects of the next `sync`, with each action's default trigger
unless the table names one: `missing` for `copy` and `template`, and `always` for
`edit-config`. For a worked example of the last two, see
[keep a setting in sync across files](settings.md).

To try `symlink`, `symlink-dir`, and `copy` together without touching your own
files, follow the
[simple-dotfiles sample](https://github.com/batfiles-samples/simple-dotfiles#try-it-in-a-temporary-directory).
Its [manifest](https://github.com/batfiles-samples/simple-dotfiles/blob/main/batfiles.toml)
explains each choice.

## Seed an editable configuration

```toml
[[actions]]
type = "copy"
id = "editor"
source = "files/editor.toml"
dest = "~/.config/my-editor/settings.toml"
```

Add the source file to your repository, then preview and apply:

```sh
batfiles apply-action --id editor --dry-run
batfiles apply-action --id editor
```

For a whole directory tree, `copy` uses that directory as `source`. For separate
children merged into a destination directory, use `copy-dir` with `source-dir`.
The [entry filters](../repoformat.md#entry-filters) select children or archive entries.

## Choose when a file is checked

To keep the copy above the same as the repository's file, give it a trigger:

```toml
[[actions]]
type = "copy"
id = "editor"
source = "files/editor.toml"
dest = "~/.config/my-editor/settings.toml"
trigger = "always"
```

The other choices treat local changes differently:

| `trigger` | An existing file, the first time | Your later edit | A later deletion |
| --- | --- | --- | --- |
| `"missing"` | Kept | Kept | Installed again |
| `"once"` | Backed up and replaced if it differs | Kept | Stays deleted |
| `{ every = "24h" }` | Backed up and replaced if it differs | Replaced, after a backup, once a day has passed | Installed again, once a day has passed |

- Finding a match counts as a success but not as a [change](../triggers.md#what-changed-means).
  So `once` is satisfied by a file that was already right, and a `run` action
  [following it](#run-a-command-after-an-install) still runs until its own first
  success, and then waits for a change.
- `once`, `every`, and `after` rely on
  [`runs.toml`](../state.md#runstoml-action-history). **Deleting it makes those
  actions due again**, so the next sync can back up and replace files you have
  edited since, and run commands again.

See [triggers](../triggers.md) for the rest, including `bootstrap`.

## Protect a private file

A generated file is readable by every user on most machines unless you say
otherwise. Set `mode` on one that holds a secret:

```toml
[[actions]]
type = "template"
id = "api-config"
source = "files/api.conf.tmpl"
dest = "~/.config/my-tool/api.conf"
mode = "0600"
```

**If the file already exists, secure it yourself before you sync.** On Unix:

```sh
chmod 600 ~/.config/my-tool/api.conf
```

What `chmod` protects depends on the action's trigger:

- **By default (`missing`)**, a sync keeps an existing file as it is, edits and
  permissions included. Adding `mode` does not stop others reading it; `chmod`
  does.
- **With another trigger, such as `always`**, a sync that runs the action
  replaces a file whose content or mode differs, **including one you edited**,
  and moves the old file to a backup with the permissions it had. `chmod` keeps
  others from reading that backup, and avoids a replacement made only to change
  the mode. It does not keep your edits in place.

Check earlier backups too: each keeps the permissions the file had at the time.

Use `"0755"` for a script. Without `mode`, a replaced file keeps its permissions,
but a symlink in the way is replaced by a file with
[a new file's](../actions/template.md#permissions). `mode` has no effect on
Windows.

`edit-config` has no `mode`. It keeps the permissions a file has, so create a
private one yourself before the first sync, with content that is valid for its
format, such as `{}` for JSON. On Unix, this refuses to replace an existing file:

```sh
mkdir -p ~/.config/my-agent
(umask 077; set -C; echo '{}' > ~/.config/my-agent/settings.json)
```

**A backup is a whole copy of the old file, secrets included**, and batfiles
never deletes it. After you rotate a secret, remove the backups yourself. To
settle conflicts another way, see
[handle existing content](everyday.md#handle-existing-content).

To turn a file you linked before into a generated one, remove the link first. By
default the action keeps the link, as it keeps anything at its destination, and
with another trigger it [refuses](../safety.md#installing-into-what-you-install-from)
to replace a link to its own template.

## Download content

Replace this illustrative URL with a source you trust:

```toml
[[actions]]
type = "fetch-file"
id = "theme"
source = "https://downloads.example.com/editor/theme.toml"
dest = "~/.config/my-editor/theme.toml"
```

A [template](../variables.md#templates) can fetch each machine's build:

```toml
[[actions]]
type = "fetch-file"
id = "tool"
source = "https://downloads.example.com/tool/tool-${facts.os}-${facts.arch}.gz"
dest = "~/.local/bin/tool"
decompress = true
executable = true
```

To follow a project's GitHub releases instead of a fixed URL, see
[install from GitHub releases](releases.md).

Add `sha256` with the expected 64-digit digest to verify the downloaded bytes.
Without a digest, identity depends on the chosen source and transport. Use
`fetch-archive` to unpack an archive, and `decompress = true` on `fetch-file`
to expand a compressed stream into a single file. The action references list
supported formats and options; [archive safety](../safety.md#archive-extraction)
defines permitted entries.

## Refresh deliberately

```sh
batfiles apply-action --id editor --refresh-content
```

For the original `editor` action, with the default `missing` trigger,
`apply-action` alone keeps an edited copy: it runs an action whatever its
schedule says, but `missing` still installs only where nothing is. The version
with `trigger = "always"` is compared, and replaced if it differs, without
`--refresh-content`.

`--refresh-content` rebuilds the seed and compares it with the installed
content. If different, the normal conflict policy applies: back up and replace
by default, ask with `--interactive`, or leave it with `--no-overwrite`. A
dry-run refresh renders a `template` and says whether it differs; it does not
build or download other content, so there it cannot tell.

The three refresh options affect different things:

| Option | Refreshes |
| --- | --- |
| `--refresh-content` | Installed copies, generated files, and downloads, and values assigned with `trigger = "missing"` |
| `sync --refresh-remotes` | File and archive sources under `remotes/` |
| `--refresh-vars` | Dynamic variables evaluated for that run |

See [seed refresh](../safety.md#refreshing-seeds), [remotes](../remotes.md#materialization),
and [dynamic captures](../state.md#when-declarations-are-evaluated).

## Maintain a Git checkout

```toml
[[actions]]
type = "git-clone"
id = "tools"
source = "https://git.example.com/me/tools.git"
dest = "~/src/tools"
ref = "main"
```

Batfiles uses your Git executable, credentials, and SSH configuration. Existing
checkouts with a suitable branch update by fast-forward; local modifications
and divergence are preserved rather than reset. A warning can therefore mean
the checkout was kept. See [Git updates](../safety.md#git-updates).

For several repositories, use a [clone list](../repoformat.md#the-clone-list-format).
Some per-entry failures warn and continue, so inspect warnings even when a
clone-list command exits successfully.

## Run a command after an install

A program often needs a command run once it is installed, and again whenever it
is upgraded. A `run` action following the install does that:

```toml
[[actions]]
type = "fetch-file"
id = "mise"
source = "https://downloads.example.com/mise/mise-${facts.os}-${facts.arch}"
dest = "~/.local/bin/mise"
executable = true

[[actions]]
type = "run"
id = "mise-install"
command = ["~/.local/bin/mise", "install"]
trigger = { after = "mise" }
```

The command runs on the first sync, and after that only when the download is
installed or replaced, including by `--refresh-content`. A leading `~/` in the
program reaches it even before `~/.local/bin` is on `PATH`. Other
[triggers](../triggers.md#triggers) run a command every time, only at
bootstrap, once, or on an interval. Batfiles records each success in
[`runs.toml`](../state.md#runstoml-action-history); use
`batfiles apply-action --id mise-install` to run it again regardless.
