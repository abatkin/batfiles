# `template`

**Unreleased:** `template` actions require a build newer than 0.2.0.

Declares one text file, rendered from a template in the repository to a
destination where nothing is, or kept current there.

```toml
[data]
models = ["model-a", "model-b"]

[[actions]]
type = "template"
id = "agent-models"
source = "agent/models.tmpl"
dest = "~/.config/agent/models.conf"
trigger = "always"
```

With this in `agent/models.tmpl`, the file lists every model:

```text
{% for i, model in data.models %}
model.${i} = ${model}
{% endfor %}
```

| Field    | Type   | Required | Description                                                     |
|----------|--------|:--------:|-------------------------------------------------------------------|
| `source` | repository path |   yes    | The template file, within this repository or a remote it names. |
| `dest`   | [template string](../variables.md#templates) |   yes    | Where the file goes, exactly. Never empty; `~` is the home.     |
| `mode`   | string | no | The file's permissions: four octal digits in quotes, from `"0000"` through `"0777"`. See [permissions](#permissions). |
| `trigger` | [trigger](../triggers.md#triggers) | no | When the destination is checked. Defaults to `"missing"`, which seeds only a vacant one. |

The [template file](../variables.md#template-files) must be a regular file,
reached directly or through a symlink, and hold UTF-8 text. The shared
[seed](../safety.md#seeds-do-not-replace-and-so-do-not-refuse),
[refresh](../safety.md#refreshing-seeds), and
[containment](../safety.md#installing-into-what-you-install-from) rules apply.

## When the file is rendered

| Situation | What happens |
| --- | --- |
| Not selected, or its [trigger](../triggers.md#triggers) does not fire | Nothing is evaluated or checked. |
| Due, and the destination is kept: by `missing`, or by `--no-overwrite` | The source must be a readable regular file. Its text is not read, so an error in it goes unreported. |
| Due, and the destination is vacant or may be replaced | The whole file is rendered in memory and compared with the destination before anything is created or moved. |

An omitted `trigger` suits a file you edit after it is installed; `"always"`
suits one you never edit. A render that fails changes nothing.

A [dry run](../cmdline.md#dry-run-behavior) renders and compares too, so it
reports a match as unchanged and fails on an error in the template.

Batfiles never prints rendered text: not in reports, at any verbosity, nor in
questions or errors.

## Permissions

`mode` is applied exactly, whatever the umask: `"0600"` for a file holding a
secret, `"0755"` for a script. Without it, a new file gets the permissions the
umask gives one, which usually let every user on the machine read it, and a
replaced file keeps its own, apart from any setuid, setgid, or sticky bit. A
symlink that is replaced counts as a new file. The template's own permissions
are never used.

A destination with different permissions from `mode` differs, even if its text
matches, and is [replaced](../safety.md#refreshing-seeds). One that is kept
keeps its permissions too. If the owner cannot read the file, as with `"0200"`,
comparisons that need to read its contents can fail.

`mode` is checked but has no effect on Windows.

A [backup](../safety.md#conflicts-and-backups) keeps the old text and its
permissions, and is never deleted, so a secret you rotate stays in it.

## What a template can read

The body reads what a condition on the action reads, and the environment. That
depends on which manifest declares the *action*, not on where the file is from:

- **A leaf action** gives its template everything the leaf has: variables,
  facts, `env`, and data, with this machine's
  [`data.toml`](../state.md#datatoml-machine-local-data). This includes a
  `source` in a Git, file, or archive remote, so an update of that remote can
  change what its template reads and writes into the file.
- **An action from an inclusion** gives it the
  [inclusion's](include-remote.md#data-for-one-inclusion) variables and data.
  It reads `env` only with
  [`allow-env-templates`](include-remote.md#templates-and-the-host-environment).

See [common action fields](../repoformat.md#actions) for `id`, `group`, and
conditions.
