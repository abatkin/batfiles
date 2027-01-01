# Glossary

Terms used throughout the guides and references, each with a link to the
reference that defines it.

| Term | Meaning |
| --- | --- |
| Action | One record under `[actions]` in a manifest: something to install, chosen by its type. See [actions](repoformat.md#actions). |
| Address | A dotted name that selects an action or group, such as `editor` or `team.settings` for an action an inclusion contributes. See [addresses](cmdline.md#addresses). |
| Backup | Content that was in a destination's way, set aside beside it as `<dest>.batfiles-backup-<time>`. Batfiles never deletes backups. See [conflicts and backups](safety.md#conflicts-and-backups). |
| Bootstrap | Adopting a repository's suggested disabled actions and groups on a machine's first run, done by `clone` and `sync --bootstrap`. See [what the bootstrap decides](commands/clone.md#what-the-bootstrap-decides). |
| Checkout stub | The `install.sh` and `install.ps1` that `init` writes into a repository, which get batfiles if needed and bootstrap that checkout. See [leaf stub](installer.md#leaf-stub). |
| Condition | A `when` or `unless` expression over variables and host facts that decides whether an action or remote takes part in a run. See [conditions](variables.md#conditions). |
| Data | Structured values, such as lists and tables, from a manifest's `[data]` and this machine's `data.toml`, read as `data.<key>`. See [data](variables.md#data). |
| Destination home | The directory `~` names in a `dest`: your home directory unless `--home-dir` or `BATFILES_HOME` chooses another. See [location selection](environment.md#location-selection). |
| Dry run | A preview, with `--dry-run`, that reports intended work without changing installed content. See [dry-run behavior](cmdline.md#dry-run-behavior). |
| Dynamic variable | A variable whose value is captured by running a command, and cached between runs. See [dynamic variables](variables.md#dynamic-variables). |
| Forge | A server with GitHub's release API, such as github.com or a GitHub Enterprise Server, that a release source asks. See [forges](remotes.md#forges). |
| Group | A name shared by actions so they can be applied, skipped, or disabled together. See [groups](repoformat.md#groups). |
| Inclusion | An `include-remote` action, which runs actions from a remote's own manifest. Its `id` prefixes their addresses. See [`include-remote`](actions/include-remote.md#include-remote). |
| Leaf | Your own dotfiles repository: the one whose manifest a command reads. See [repository layout](repoformat.md#repository-layout). |
| Machine state | Choices and caches stored on one machine, outside any repository: `vars.toml`, `data.toml`, `disabled.toml`, the dynamic-variable and release caches, and the action history. See [state files](state.md). |
| Manifest | A repository's `batfiles.conf`. See [how it is written](format.md) and [what it declares](repoformat.md). |
| Materialize | Fetch or update a remote into `remotes/<id>` in the leaf. Only `sync` does this. See [materialization](remotes.md#materialization). |
| Partial plan | A dry run that could not read some included actions because their remote has not been materialized yet. See [plan completeness](cmdline.md#plan-completeness). |
| Release source | A file or archive remote's `release`: a repository on a forge whose latest or tagged release supplies one verified asset. See [release sources](remotes.md#release-sources). |
| Remote | A Git repository, file, or archive declared under `[remotes]`, used as a source of files or for an inclusion. See [remotes](remotes.md#remotes). |
| Seed | Content installed once and then allowed to diverge: copies, generated files, and downloads. Later runs keep it unless you refresh it or its trigger does. See [seeds](safety.md#seeds-do-not-replace-and-so-do-not-refuse). |
| Template | A field value containing `${...}` expressions, such as a per-machine `dest` or download URL, or a whole [template file](variables.md#template-files) a `template` action renders. See [templates](variables.md#templates). |
| Trigger | When a `run` action runs its command, or a copy, generated file, `edit-config`, or download checks its destination: while it is missing, always, at bootstrap, once, on an interval, or after something it follows changed. See [triggers](triggers.md#triggers). |
| Variable | A named string value from the manifest, machine state, environment, or `--var`, used in conditions and templates. See [variables](variables.md#variables). |
