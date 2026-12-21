# Install a tool from GitHub releases

Many tools publish their builds as GitHub release assets. A file or archive
remote with a [`release`](../repoformat.md#release-sources) follows a
repository's releases: `sync` asks GitHub for the latest release, picks the
asset you name, verifies its bytes, and installs it. A new release arrives on a
later `sync` with no edit to your manifest.

The example installs [fzf](https://github.com/junegunn/fzf) on Linux, on
`x86_64` or `aarch64`, links it onto your `PATH`, and regenerates its shell
integration whenever it changes. The link is a symlink action, which needs
Unix. Asset names differ from project to project; look at a release's assets to
see how yours spells its operating system and architecture.

## Declare the release

```toml
[remotes.fzf]
type = "archive"
release = { repo = "junegunn/fzf", asset = "fzf-*-linux_${{'x86_64': 'amd64', 'aarch64': 'arm64'}[facts.arch]}.tar.gz" }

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

`repo` names the repository as `OWNER/REPO`. With no `tag`, the remote follows
the latest release, which is never a draft or a prerelease. `asset` matches
exactly one of the release's assets by name. fzf names its Linux builds like
`fzf-0.65.2-linux_amd64.tar.gz`: the `*` stands for the version, so the pattern
fits every release, and the dictionary translates batfiles'
[`facts.arch`](../environment.md#host-facts) into fzf's `amd64` or `arm64`. On
any other architecture the template fails and `sync` stops before it installs
anything. Leave `asset` out to let batfiles
[choose a build for the host](../repoformat.md#selecting-an-asset-for-the-host)
from its name; name it when the choice must not change.

The `run` action follows the remote, so its command runs whenever the remote
is fetched: on the first `sync`, whenever a new release is installed, and
whenever `sync --refresh-remotes` fetches it again, even when the release has
not changed.

## Install and upgrade

```sh
batfiles sync
```

The first `sync` [resolves the release](../repoformat.md#resolving-a-release)
through GitHub's API, downloads the asset, checks it, unpacks it under
`remotes/fzf`, links `~/.local/bin/fzf`, and runs `fzf-shell`. The remote's
[stamp](../state.md#materialization-stamps), `remotes/fzf.batfiles-source`,
records the release and asset it installed and what verified them.

What GitHub answered is kept in the [release
cache](../state.md#releasestoml-release-cache) for a day, so later runs ask
nothing until it is stale; while the asset is the one installed, `sync`
[keeps the materialization](../repoformat.md#materialization) and `fzf-shell`
does not run. Once the cache is stale, `sync` asks again; when a new release
has been published, it installs that release's asset and runs `fzf-shell`
again. To check for a new release now, rather than waiting out the day:

```sh
batfiles sync --refresh-remotes
```

[`--refresh-remotes`](../commands/sync.md#sync) asks GitHub again and fetches
the asset again even if nothing changed, so `fzf-shell` runs again too, and it
fails if GitHub cannot be asked.
Without it, a `sync` that cannot reach GitHub keeps what is installed and warns
with the age of the answer it used.

## How the asset is checked

The asset's bytes are [verified](../repoformat.md#verifying-a-release-asset)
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
Use the default digest policy for installations today. The manifest accepts
[`verify = "packslip"`](../repoformat.md#release-sources) for future signed
bundle verification. Requesting it makes a real `sync` fail before downloading
the checksum file or payload, even if a dry run shows the expected release.

## Why a remote upgrades and a download action does not

A [file or archive remote](../repoformat.md#materialization) installs again
whenever its release resolves to a different asset, so it follows the releases.
[`fetch-archive`](../actions/fetch-archive.md) and
[`fetch-file`](../actions/fetch-file.md) actions take a URL rather than a
release, and are *seeds*: once installed, they are kept until
[`--refresh-content`](../safety.md#refreshing-seeds) reinstalls every seed. Use
a remote for a tool you want kept current.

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
[forge](../repoformat.md#forges) and name it in `release`:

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
[the forge reference](../repoformat.md#forges) shows. Without one, requests are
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
  variable](../repoformat.md#command-declarations) can ask for it, such as with
  the GitHub CLI.
- **`cache`.** A release is resolved again after a day; see
  [resolving a release](../repoformat.md#resolving-a-release). To check sooner,
  use `sync --refresh-remotes`, not `--refresh-vars`.
- **A pin on one machine.** `vars set fzf_tag v0.65.2` used to pin one machine
  while the others followed the latest. A `tag` pins every machine that reads
  it, so pin in the manifest, or keep the pinned remote behind a
  [condition](../repoformat.md#a-remotes-condition).
- **`github-url`.** Declare the GitHub Enterprise Server host as a
  [forge](#private-repositories-and-other-forges). Private repositories now
  work, through Git's credential helpers.
- **Verification.** The asset is now checked against GitHub's digest; a
  `sha256` that matched one release still works beside a `tag`.

Tags the variables captured stay in `dynamic-vars.toml`, where nothing reads
them; delete them or leave them.

## Caveats

- "Latest" skips drafts and prereleases, and nothing yet follows a prerelease.
- A dry run asks the forge for the release's metadata, though it downloads
  nothing, to report what `sync` would do.
- An asset deleted after it was resolved fails to download until the release
  is resolved again; `sync --refresh-remotes` does that at once.

The [field reference](../repoformat.md#release-sources) lists every option of a
release source.
