# Install a tool from GitHub releases

Install [fzf](https://github.com/junegunn/fzf) on Linux and keep it up to
date with `batfiles sync`. This example uses a Unix symlink and assumes
`~/.local/bin` is on your `PATH`. The command runs under `sh` and writes
Zsh integration. Make sure `$HOME` points to the home directory batfiles
uses so the command finds the symlink.

## Declare the release

Add this [archive remote](../remotes.md#release-sources) and its actions
to `batfiles.toml`:

```toml
[remotes.fzf]
type = "archive"
release = { repo = "junegunn/fzf" }

[[actions]]
type = "symlink"
source = "@fzf/fzf"
dest = "~/.local/bin/fzf"

[[actions]]
type = "run"
id = "fzf-shell"
command = "mkdir -p ~/.config/fzf && ~/.local/bin/fzf --zsh > ~/.config/fzf/init.zsh"
trigger = { after = "@fzf" }
```

With just `repo = "OWNER/REPO"`, batfiles follows the latest release
(excluding drafts and prereleases) and chooses an archive for the host.
On Linux x86-64, it selected fzf's `linux_amd64.tar.gz` build. Batfiles
infers compatibility from filenames, so check the selection in the preview.
See [how batfiles ranks assets](../remotes.md#selecting-an-asset-for-the-host).

## Install and upgrade

Run these commands one at a time. On a fresh install, the dry run shows
which archive it would extract, then exits with a `not materialized` error.
It skips the download, so the symlink source `@fzf/fzf` does not exist yet.
Check the filename, then continue with `batfiles sync`.

```sh
batfiles sync --dry-run
batfiles sync
batfiles sync
batfiles sync --refresh-remotes
```

1. The first `sync` downloads and verifies the archive, unpacks it under
   `remotes/fzf`, and links `~/.local/bin/fzf` to the executable. The
   `fzf-shell` command creates the configuration directory and writes the
   output of `fzf --zsh` to `~/.config/fzf/init.zsh`, replacing any previous
   contents. The [stamp](../state.md#materialization-stamps) at
   `remotes/fzf.batfiles-source` records the release, asset and verification.
2. The second `sync` uses the [cached answer](../state.md#releasestoml-release-cache),
   keeps the installation and skips `fzf-shell`. After a day, `sync` checks
   again. If a new release is available, it installs the new archive and
   regenerates the integration file.
3. [`--refresh-remotes`](../commands/sync.md#sync) checks immediately and
   refetches the archive. The [trigger](../triggers.md#triggers) fires
   again even if the asset is unchanged. If GitHub is unreachable, a forced
   refresh fails. An ordinary `sync` can keep the installed release and warns
   you how old the cached answer is.

## Choose a Linux archive explicitly

To restrict the choice to fzf's Linux archive names, replace only the
`[remotes.fzf]` block above and keep both actions:

```toml
[remotes.fzf]
type = "archive"
release = { repo = "junegunn/fzf", asset = "fzf-*-linux_${{'x86_64': 'amd64', 'aarch64': 'arm64'}[facts.arch]}.tar.gz" }
```

`tag` pins a release. `asset` selects a file within that release or the latest
one if you omit `tag`. An explicit pattern takes over platform selection and
must match exactly one asset. Check the project's filenames before writing it.
Here `*` matches the version in names like `fzf-0.65.2-linux_amd64.tar.gz`.
The dictionary translates [`facts.arch`](../environment.md#host-facts) from
`x86_64` to `amd64` or `aarch64` to `arm64`. Other architectures fail during
template expansion. The pattern always requests Linux, even on another OS.

## How the asset is checked

The asset's bytes are [verified](../remotes.md#verifying-a-release-asset)
before anything is unpacked. GitHub lists a SHA-256 digest for the assets of
recent releases, and the bytes must match it. Releases from before GitHub
listed digests have none, so their assets need one of the two checks below.
Every check that applies must agree:

- `checksums` names a checksum file in the same release, such as
  `checksums = "fzf_*_checksums.txt"`, and the asset's entry in it must match.
- The remote's `sha256` pins one asset's digest. A pin matches one release, so
  pair it with a `tag`; on a remote that follows the latest release, it fails
  the first `sync` after a new release until you update it.

An asset nothing vouches for is never downloaded: `sync` fails and says so.

## Why a remote upgrades and a download action does not

A [file or archive remote](../remotes.md#materialization) installs again
whenever its release resolves to a different asset, so it follows the releases.
[`fetch-archive`](../actions/fetch-archive.md) and
[`fetch-file`](../actions/fetch-file.md) actions take a URL rather than a
release, and are *seeds*: once installed, they are kept until
[`--refresh-content`](../safety.md#refreshing-seeds) or their own
[trigger](../triggers.md#what-a-due-file-action-does) refreshes them, from the
same URL. Use a remote for a tool you want kept current.

## Pin an exact tag

`tag` names one release, and the remote stays on it:

```toml
[remotes.fzf]
type = "archive"
release = { repo = "junegunn/fzf", tag = "v0.65.2", asset = "fzf-*-linux_${{'x86_64': 'amd64', 'aarch64': 'arm64'}[facts.arch]}.tar.gz" }
```

Write the tag exactly as the project names it, `v` included. Changing it
installs that release on the next `sync`; removing it follows the latest again.
`tag` is a template, so a variable can hold it, as `tag = "v${fzf_version}"`,
but a tag that is written always pins: no value of it means "the latest". A
pinned release that is older than GitHub's asset digests also needs
[`checksums` or `sha256`](#how-the-asset-is-checked).

## Follow a fork

`repo` is a template too, so a variable can choose the repository. Name the
owner in a variable and override it on the machine that should follow a fork:

```toml
[vars]
fzf_owner = "junegunn"

[remotes.fzf]
type = "archive"
release = { repo = "${fzf_owner}/fzf", asset = "fzf-*-linux_${{'x86_64': 'amd64', 'aarch64': 'arm64'}[facts.arch]}.tar.gz" }
```

```sh
batfiles vars set fzf_owner my-fork
```

The next `sync` resolves the fork's latest release and installs its asset in
place of the original's, and `fzf-shell` runs. The fork must publish assets the
pattern matches. The release cache keeps an answer for each repository, so
`vars unset fzf_owner` switches back without asking GitHub about the original's
release while its entry is fresh. The cache holds what GitHub answered, not the
asset, so the next `sync` still downloads the original's archive again, in
place of the fork's, and `fzf-shell` runs. See
[variable precedence](../environment.md#variable-precedence).

## Private repositories and other forges

The built-in `github` forge asks Git for a token for github.com. To follow
releases on a GitHub Enterprise Server, declare it as a
[forge](../remotes.md#forges) and name it in `release`:

```toml
[forges.corp]
origin = "https://ghe.example.com"
api = "https://ghe.example.com/api/v3"
credentials = "git"

[remotes.deploy]
type = "file"
executable = true
release = { forge = "corp", repo = "platform/deploy", asset = "deploy-linux-amd64" }
```

A manifest holds no secret. With `credentials = "git"`, batfiles runs
`git credential fill` for the repository's clone URL under `origin`, as `git
clone` would, and Git asks its configured helpers without prompting. The
password a helper answers with is sent as a token, and only to the `api` URL's
own scheme, host, and port: never past a redirect to another host, so the
signed download URL a forge redirects an asset to receives none. To give
batfiles a token, store it in a helper for the origin's host, as
[the forge reference](../remotes.md#forges) shows. Without one, requests are
anonymous, which serves public repositories; a private one fails, saying that
Git had no credential.

## Migrating from `github-release` variables

> **Breaking change:** the `github-release` dynamic variable, with its
> `github-url` and `timeout` fields, is gone, from `[vars]` and from `cases`
> alike. A manifest that writes one fails to load with an unknown-field error.
> Replace it with a `release` source.

Before, a variable held the latest tag, and a template built the URL from it:

```toml
[vars.fzf_tag]
github-release = "junegunn/fzf"
cache = "1d"

[remotes.fzf]
type = "archive"
url = "https://github.com/junegunn/fzf/releases/download/${fzf_tag}/fzf-${fzf_tag.substring(1)}-linux_${{'x86_64': 'amd64', 'aarch64': 'arm64'}[facts.arch]}.tar.gz"
```

After, the remote names the release, and a glob stands for the version in the
asset's name:

```toml
[remotes.fzf]
type = "archive"
release = { repo = "junegunn/fzf", asset = "fzf-*-linux_${{'x86_64': 'amd64', 'aarch64': 'arm64'}[facts.arch]}.tar.gz" }
```

Delete the variable along with the URL. The rest maps across as follows:

- **The tag itself.** No variable holds the tag any longer, so a template that
  read it elsewhere, such as in a `run` command, a condition, or a
  `fetch-file` URL, has no replacement. A [`command`
  variable](../variables.md#command-declarations) can ask for it, such as with
  the GitHub CLI.
- **`cache`.** A release is resolved again after a day; see
  [resolving a release](../remotes.md#resolving-a-release). To check sooner,
  use `sync --refresh-remotes`, not `--refresh-vars`.
- **A pin on one machine.** `vars set fzf_tag v0.65.2` used to pin one machine
  while the others followed the latest. A `tag` pins every machine that reads
  it, so pin in the manifest, or keep the pinned remote behind a
  [condition](../remotes.md#a-remotes-condition).
- **`github-url`.** Declare the GitHub Enterprise Server host as a
  [forge](#private-repositories-and-other-forges). Private repositories now
  work, through Git's credential helpers.
- **Verification.** The asset is now checked against GitHub's digest; a
  `sha256` that matched one release still works beside a `tag`.

Tags the variables captured stay in `dynamic-vars.toml`, where nothing reads
them; delete them or leave them.

## Caveats

- "Latest" skips drafts and prereleases, and nothing yet follows a prerelease.
- An asset deleted after it was resolved fails to download until the release
  is resolved again; `sync --refresh-remotes` does that at once.

The [field reference](../remotes.md#release-sources) lists every option of a
release source.
