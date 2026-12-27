# Share configuration between repositories

Keep reusable configuration in one repository and choose how each machine uses
it from your own dotfiles repository. Your own checkout is called the *leaf*;
a declared *remote* supplies additional content.

## Use a remote's files

Add a Git remote near the top of `batfiles.toml`, before `[[actions]]`:

```toml
[remotes.shared]
type = "git"
url = "https://git.example.com/team/dotfiles.git"
ref = "main"
```

Replace the URL with your shared repository. Its ordinary files can be used
without a manifest:

```toml
[[actions]]
type = "copy"
id = "shared-editor"
source = "@shared/files/editor.toml"
dest = "~/.config/my-editor/settings.toml"
```

`sync` fetches the remote into `remotes/shared/` before applying actions.
That generated directory belongs in `.gitignore`. Your leaf still chooses what
to install and where. As a copy, this example keeps an existing destination;
refresh it deliberately when you want updated starting content.

## Include the remote's actions

If the shared repository has its own `batfiles.toml`, you can include its actions
instead of declaring copies yourself:

```toml
[[actions]]
type = "include-remote"
id = "team"
remote = "shared"
install-groups = ["editor"]
```

This includes actions in the shared manifest's `editor` group, at this position
in your manifest. Omit `install-groups` to include all its actions. Review the
included repository: it can choose destinations and affect your files.

Use `sync` to fetch the remote and run the selected actions. Until `sync` has
fetched it, a dry run cannot list the included actions and reports a partial
plan, and apply commands cannot run them.

Inclusion is one level deep. Nested inclusions are warned about and dropped;
the included manifest's own remotes are ignored. See
[the inclusion reference](../actions/include-remote.md).

## Address included actions

If the shared manifest has an action with `id = "settings"`, the inclusion
above exposes it as `team.settings`:

```sh
batfiles apply-action --id team.settings
batfiles disable-action team.settings
batfiles apply-group --group team.editor
```

The prefix is the inclusion's `id`, not the remote's name. Naming an included
action does not bypass the inclusion: if `team` is disabled or its condition is
false the command fails, and an action outside `install-groups` applies nothing.
See [addresses](../cmdline.md#addresses).

## Keep a work remote off personal machines

Gate both the remote and its inclusion:

```toml
[vars]
work = "false"

[remotes.shared]
type = "git"
url = "https://git.example.com/team/dotfiles.git"
when = "work"

[[actions]]
type = "include-remote"
id = "team"
remote = "shared"
when = "work"
```

Set `batfiles vars set work true` on a work machine. Disabling only the inclusion
does not prevent `sync` from contacting an otherwise eligible remote; the
remote's own condition controls that.

An inclusion can pass static values through `vars = { profile = "work" }`.
Included dynamic commands are disabled unless the leaf explicitly sets
`allow-dynamic-vars = true` on the Git remote. See
[inclusion variables](../actions/include-remote.md#variables-for-one-inclusion).

The [shared-dotfiles sample](https://github.com/batfiles-samples/shared-dotfiles#included-from-another-repository)
is one repository that works on its own and included. Its
[example](https://github.com/batfiles-samples/shared-dotfiles/blob/main/examples/leaf/batfiles.toml)
includes it without permissions, with chosen groups and its own variables, and
with every [permission](../remotes.md#git), so you can compare the results.

## Hand data to an inclusion

An included manifest uses its own [`[data]`](../variables.md#data), as it does
when it is synced alone. Replace whole top-level keys of it with values written
in the inclusion, under `data`, or with your leaf's own, named in `pass-data`:

```toml
[data]
models = { best = ["model-a"], worst = ["model-d"] }

[remotes.shared]
type = "git"
url = "https://git.example.com/team/dotfiles.git"

[[actions]]
type = "include-remote"
id = "team"
remote = "shared"
pass-data = ["models"]
data = { packages = ["git", "curl"] }
```

A passed key has the value your leaf reads, so a machine that replaces `models`
in its `data.toml` passes its replacement. Nothing else in `data.toml` reaches
the inclusion. A key in `pass-data` that your leaf does not have is an error, and
so is one named in both fields. See
[data for one inclusion](../actions/include-remote.md#data-for-one-inclusion).

**Your leaf's variables are not held back like this.** Every inclusion can read
all of them. A variable built from something private, such as
`token = "${env.API_TOKEN}"` or `path = "${data.private['path']}"`, gives that
text to each repository you include, which can
[send it elsewhere](../actions/include-remote.md#templates-and-the-host-environment).

The [coding-agents sample](https://github.com/batfiles-samples/coding-agents#include-it-from-another-repository)
includes one repository with its own data, with literal data, and with passed
data, so you can compare the results.

## Use a remote's template

A `template` action in your leaf can render a file from a remote:

```toml
[remotes.shared]
type = "git"
url = "https://git.example.com/team/dotfiles.git"
ref = "main"

[[actions]]
type = "template"
id = "team-shell"
source = "@shared/templates/shell.tmpl"
dest = "~/.config/team/shell.conf"
```

What the template can read depends on which manifest declares the *action*, not
on where the file is from:

| Action declared in | The template reads |
| --- | --- |
| Your leaf, as here | Everything your leaf can: its variables, all its data with this machine's `data.toml`, and the environment |
| The included manifest | The inclusion's variables, your leaf's among them, and the inclusion's data. The environment only if you set `allow-env-templates = true` on the remote. |

So use a remote's file this way only if you trust the repository. A later update
of the remote can change what the template reads and writes into the file; set
`ref` to a commit to review updates before you take them. See
[what a template can read](../actions/template.md#what-a-template-can-read).
