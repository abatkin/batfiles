# Keep a setting in sync across files

Write a value once and use it in two configuration files: one that batfiles
generates whole, and one that a program writes too. The example keeps the list
of models a coding agent offers in step across both, and leaves the model it
used last and the directories it trusts alone.

You need a dotfiles repository, such as the one from
[the tutorial](../getting-started.md). The example works on Linux, macOS, and
Windows. The agent is made up, and its files go in a directory no program reads.

To try all of it in a temporary directory first, use the
[coding-agents sample](https://github.com/batfiles-samples/coding-agents#try-it-in-a-temporary-directory).
Its [manifest](https://github.com/batfiles-samples/coding-agents/blob/main/batfiles.toml)
and [template](https://github.com/batfiles-samples/coding-agents/blob/main/agent/models.conf.tmpl)
are complete working versions of the ones below.

## Write the list once

Add this at the top of `batfiles.toml`, before any `[[actions]]`:

```toml
[vars.MODEL_PROFILE]
cases = [
  { when = "facts.arch == 'aarch64'", value = "worst" },
  { value = "best" },
]

[data.models]
best = ["model-a", "model-b", "model-c"]
worst = ["model-d"]
```

[Data](../variables.md#data) holds lists and tables, where a variable holds one
string. The variable picks a list, by processor unless you
[choose another](#choose-another-list). Data is literal: `"${MODEL_PROFILE}"`
written in it stays that text.

## Use it in both files

Create `agent/models.conf.tmpl`, which becomes the generated file:

```text
profile = ${MODEL_PROFILE}
{% for i, model in data.models[MODEL_PROFILE] %}
model.${i} = ${model}
{% endfor %}
```

Then add the two actions:

```toml
[[actions]]
type = "template"
id = "agent-models"
source = "agent/models.conf.tmpl"
dest = "~/.config/coding-agents-demo/models.conf"
trigger = "always"

[[actions]]
type = "edit-config"
id = "agent-settings"
dest = "~/.config/coding-agents-demo/settings.json"

[[actions.values]]
path = ["provider", "availableModels"]
expression = "data.models[MODEL_PROFILE]"
```

[`template`](../actions/template.md) owns the whole file. It would normally
write it once and then leave it to you; `trigger = "always"` keeps it current
instead. [`edit-config`](../actions/edit-config.md) owns only the value at
`path`, and keeps it current by default. Both read the same expression, and the
second assigns it as a list, not as text.

## Preview and apply

```sh
batfiles vars set MODEL_PROFILE best
batfiles sync --dry-run -v
batfiles sync
batfiles sync
```

The first command saves a choice of list on this machine, so that your results
match these whatever its processor is.

The preview works out both files and compares them with what is there. Suppose
the agent has already written its settings. The part about these actions, with
paths shortened:

```text
template agent-models
would render .../models.conf from .../agent/models.conf.tmpl
edit-config agent-settings
would back up .../settings.json to .../settings.json.batfiles-backup-20261225T182354Z
would edit .../settings.json
would assign ["provider", "availableModels"]
```

It names the setting but never shows a value or the generated text, since either
may be private. A file that already matches is reported as `unchanged`.

The first `sync` [backs up](../safety.md#conflicts-and-backups) the settings and
changes one line of them:

```diff
 {
   "lastUsedModel": "model-b",
   "trustedDirectories": [
     "/path/to/your/project"
   ],
   "provider": {
     "name": "example",
-    "availableModels": ["model-a"]
+    "availableModels": ["model-a", "model-b", "model-c"]
   }
 }
```

The second finds both files correct. It prints nothing, writes neither, and
makes no backup.

From now on, change the list in `batfiles.toml` and sync. A program that must
reload can [follow both actions](../triggers.md#after-targets) with a `run`
action, as the sample does.

## Choose another list

```sh
batfiles sync --var MODEL_PROFILE=worst
batfiles sync
```

`--var` chooses a list for one run, so the first sync offers only `model-d`, and
the second returns to `best`, which `vars set` saved. Setting
`BATFILES_VAR_MODEL_PROFILE` overrides the saved choice too, for as long as it is
set. See [variable precedence](../environment.md#variable-precedence).

## Replace the lists on one machine

Create `data.toml` beside `vars.toml`, in `~/.config/batfiles` by default:

```toml
models.best = ["model-a"]
```

This replaces the **whole** `models` table on this machine, so `worst` no longer
exists here. The first of these offers only `model-a`; the second fails:

```sh
batfiles sync
batfiles sync --var MODEL_PROFILE=worst
```

```text
error: .../agent/models.conf.tmpl cannot be rendered at line 2, column 20: a dictionary has no entry for the key looked up in it
```

To recover, choose a profile that exists, add the missing list to `data.toml`, or
remove `models` from it. See [data precedence](../environment.md#data-precedence).

## Return to the manifest's choices

First remove `models` from `data.toml`, or delete the file if that is all it
holds. Then clear the saved profile:

```sh
batfiles vars unset MODEL_PROFILE
batfiles sync
```

The processor picks the list again, from both of the manifest's. In the other
order, a machine whose own choice is `worst` would fail until `data.toml` changed.

When you have finished with the example, delete its actions and
`~/.config/coding-agents-demo`, which also holds the backups.

## Know what an edit changes

Unlike `data.toml`, `edit-config` replaces only the value at its path:

- **The whole value at the path is yours to declare.** A model you added to that
  list by hand is removed at the next sync. A table replaces the table that was
  there; to keep its other keys, assign the inner ones
  [by their own paths](../actions/edit-config.md#assignments).
- **A path that is missing is added**, along with the objects leading to it. A
  missing file is created with only the assigned values.
- **Values at other paths are kept.** Comments and formatting are kept
  [where possible](../actions/edit-config.md#what-is-preserved), but those
  attached to a replaced value can be lost.
- **Removing the assignment later leaves its value in the file.**

Close the program first if it rewrites its settings while running. A file
batfiles cannot edit safely is left alone; see
[a settings file was not edited](troubleshooting.md#a-settings-file-was-not-edited).

Next: [protect a private file](content.md#protect-a-private-file), or
[hand the list to an included repository](composition.md#hand-data-to-an-inclusion).
