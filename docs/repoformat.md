# Batfiles repository format

Manifest syntax and action fields. Start with the [README example](https://github.com/abatkin/batfiles/blob/main/README.md#example).

[Layout](#repository-layout) · [Schema](#top-level-schema) · [Names](#names-and-ids) ·
[Remotes](#remotes) · [Paths](#sources-and-destinations) · [Filters](#entry-filters) ·
[Actions](#actions) · [Clone lists](#the-clone-list-format) ·
[Variables](#variables) · [Conditions](#conditions) · [Templates](#templates) ·
[Bootstrap defaults](#default-disabled-bootstrap-entries)

## Repository layout

A repository is an ordinary file tree with `batfiles.toml` at its root.
Other files matter only when an action references them. Batfiles owns generated
`remotes/`; add it to `.gitignore`.

The **leaf repository** is selected by [location precedence](environment.md#location-selection).
A remote's manifest is optional until an [`include-remote`](actions/include-remote.md#include-remote)
asks to read it.

## Reading the manifest

Every document is read and validated in full before its contents are used,
including before its dynamic commands run. An included manifest is read only
when its inclusion opens, after the leaf's variables have resolved.

- Missing or unreadable manifests fail the command. Missing [state files](state.md)
  are instead empty documents.
- Malformed TOML or invalid schema fails with the file and position; the file
  is left untouched.
- Unknown record fields, invalid value shapes, and cross-record violations
  such as duplicate IDs are load errors. Action diagnostics use one-based
  positions in the manifest; default-disabled candidates are named by kind and
  address, such as ``default-disabled group `gui` ``.
- An empty manifest is valid. Commands that do not read the repository are
  unaffected by its manifest.

## Top-level schema

All five sections are optional. There is no format-version field.

```toml
[remotes]                  # map<ID, Remote>

[forges]                   # map<ID, Forge>

[[actions]]                # ordered list<Action>

[vars]                     # map<variable name, string | dynamic variable>

[default-disabled]         # leaf bootstrap policy
actions = []               # list<address | Candidate>
groups = []                # list<address | Candidate>
```

Records are closed: only documented fields and variants are accepted. Keys in
`[remotes]`, `[forges]`, and `[vars]` are user-chosen names, validated by the rules below.

## Names and IDs

| Kind | Syntax | Constraints |
| --- | --- | --- |
| Action ID, group, remote ID | `[A-Za-z0-9][A-Za-z0-9_-]*` | No whitespace, dots, or commas |
| Variable name | `[A-Za-z_][A-Za-z0-9_]*` | Cannot be `facts`, `env`, `vars`, `true`, or `false` |

Action IDs must be unique within a repository; a duplicate error names both
records. Remote IDs must also be distinct ignoring case on every platform,
because they name materialization paths. Group, action, and remote names occupy
separate namespaces.

Variable names are case-sensitive. `_hidden` is a variable name but not an ID;
`9front` and `oh-my-zsh` are IDs but not variable names. Dots join IDs into
[addresses](cmdline.md#addresses).

## Remotes

`[remotes]` is a map from a name to a record describing content this repository
does not hold: another repository, a file, or an archive. The key is the remote's
[ID](#names-and-ids):

```toml
[remotes.core]
type = "git"
url = "git@github.com:me/dotfiles-core.git"
ref = "main"
```

Every remote is a closed record selected by its required `type`:

| Field    | Type               | Required | Description                                                     |
|----------|--------------------|:--------:|-----------------------------------------------------------------|
| `type`   | remote-type string |   yes    | Selects the record variant: [`git`](#git), [`file`](#file), or [`archive`](#archive). |
| `when`   | condition          |    no    | See [conditions](#conditions).                                  |
| `unless` | condition          |    no    | At most one of the two.                                         |

A `type` the schema does not name is refused as the manifest is read, because
there is no record behind it to check, and so is a field the selected variant
does not have.

### `git`

A repository for git to clone.

| Field                 | Type    | Required | Description                                                                 |
|-----------------------|---------|:--------:|-----------------------------------------------------------------------------|
| `url`                 | [template string](#templates) |   yes    | A repository for git to clone. Never empty.                                 |
| `ref`                 | [template string](#templates) |    no    | A branch, tag, or commit to follow. Never empty.                            |
| `allow-dynamic-vars`  | boolean |    no    | Whether an included manifest's [dynamic-variable](#dynamic-variables) commands run. Defaults to `false`. |
| `allow-env-templates` | boolean |    no    | Whether an included manifest's templates may read `env`; see [templates and the host environment](actions/include-remote.md#templates-and-the-host-environment). Defaults to `false`. |
| `allow-commands`      | boolean |    no    | Whether an included manifest's [`run`](actions/run.md#in-an-included-manifest) actions run their commands. Defaults to `false`. |

`url` follows [`git-clone` source syntax](actions/git-clone.md#git-clone), and `ref` follows its
[ref rules](actions/git-clone.md#ref-following-one-branch-tag-or-commit). `branch` is not a field.

`allow-dynamic-vars` permits dynamic-variable commands in an included manifest.
Without it, command declarations there declare nothing, and `-v` names those
skipped. Its [`github-release`](#github-release-declarations) declarations still
resolve: a lookup runs no code, so a remote with no permissions can supply a
dynamic value, as it can already supply any static value. Leaf declarations need
no permission. See
[dynamic-command execution](environment.md#how-dynamic-commands-are-run).

Each permission applies only to a checkout of the repository `url` names; see
[permissions follow the origin](safety.md#permissions-follow-the-origin).

A remote supplies content; an action decides where to install it. Only the
leaf's `[remotes]` is materialized. An included manifest's map is
[ignored](actions/include-remote.md#an-included-manifests-own-remotes).

### `file`

One file, fetched from a URL.

```toml
[remotes.pathogen]
type = "file"
url = "https://raw.githubusercontent.com/tpope/vim-pathogen/master/autoload/pathogen.vim"
```

| Field    | Type   | Required | Description                                                     |
|----------|--------|:--------:|-----------------------------------------------------------------|
| `url`    | [template string](#templates) |  one of  | An `http://`, `https://`, or [`file://`](#file-urls) URL.       |
| `release` | string or table | one of | A [forge release](#release-sources) to take the file from.     |
| `sha256` | [template string](#templates) |    no    | 64 hexadecimal digits: the digest the fetched bytes must have.  |
| `executable` | boolean | no  | Whether the file lands executable. Defaults to `false`.         |
| `decompress` | boolean | no  | Whether the download is a compressed stream holding the file, as for [`fetch-file`](actions/fetch-file.md#fetch-file). Defaults to `false`. |

The materialization is the file itself, at `remotes/<id>`, so a
[repository path](#sources-and-destinations) names it whole, as `@pathogen` or
`{ remote = "pathogen" }`:

```toml
[[actions]]
type = "symlink"
source = "@pathogen"
dest = "~/.vim/autoload/pathogen.vim"
```

A path under a file remote, or a `source-dir` naming one, is a load error. It is
fetched by the [shared transfer](#the-transfer-both-fetching-actions-share), with
[fetched-file permissions](safety.md#installed-permissions); `executable` and
`decompress` mean what they do for [`fetch-file`](actions/fetch-file.md#fetch-file).

### `archive`

A zip or tarball fetched from a URL and unpacked.

```toml
[remotes.fzf]
type = "archive"
url = "https://example.com/fzf-0.65.2.tar.gz"
archive-root = "*"
```

| Field          | Type   | Required | Description                                                            |
|----------------|--------|:--------:|------------------------------------------------------------------------|
| `url`          | [template string](#templates) |  one of  | An `http://`, `https://`, or [`file://`](#file-urls) URL.              |
| `release`      | string or table | one of | A [forge release](#release-sources) to take the archive from.          |
| `sha256`       | [template string](#templates) |    no    | 64 hexadecimal digits: the digest the fetched archive must have.       |
| `archive-root` | string |    no    | A prefix every entry is written without, or `*` for the archive's single top-level directory. |
| `include`      | glob or list | no | Entries to unpack, by their path once the root is stripped; absent, every entry. See [entry filters](#entry-filters). |
| `exclude`      | glob or list | no | Entries not to unpack.                                                 |
| `executable`   | glob or list | no | Files to make executable, by their path once the root is stripped. See [`fetch-archive`](actions/fetch-archive.md#fetch-archive). |

The archive is unpacked into `remotes/<id>/` as [`fetch-archive`](actions/fetch-archive.md#fetch-archive)
unpacks into its `dest`, with the same formats, `archive-root`, filters,
`executable`, and [archive safety](safety.md#archive-extraction). Actions read
paths within it as within a Git clone, such as `@fzf/bin/fzf`.

File and archive remotes have no manifest, so [`include-remote`](actions/include-remote.md#include-remote)
cannot name them.

### Release sources

A file or archive remote takes its bytes from exactly one of `url` and
`release`. A `release` follows a repository's releases on a [forge](#forges)
and picks one asset from them. A string names a github.com repository; its
latest release, the asset for this host, and the digest github.com publishes
for it:

```toml
[remotes.fzf]
type = "archive"
release = "junegunn/fzf"
```

A table chooses the rest:

| Field       | Type | Required | Description |
|-------------|------|:--------:|-------------|
| `repo`      | [template string](#templates) | yes | `OWNER/REPO`, by the rule a [`github-release`](#github-release-declarations) repository follows. |
| `forge`     | string | no | A [`[forges]`](#forges) key. Defaults to `github`. |
| `tag`       | [template string](#templates) | no | One exact tag. Absent, the forge's latest release: not a draft or a prerelease. |
| `asset`     | [template string](#templates) | no | The asset's name, or a glob over names in [entry-filter syntax](#entry-filters) without `/`. Absent, [chosen for this host](#selecting-an-asset-for-the-host). |
| `libc`      | [template string](#templates) | no | `auto`, `gnu`, or `musl`: the C library of the Linux build chosen for this host. Defaults to `auto`. Not with `asset`. |
| `glibc-min` | [template string](#templates) | no | The least glibc version the release's GNU build needs, such as `2.31`. Not with `asset`. |
| `verify`    | string | no | `digest` or `packslip`. Defaults to `digest`. |
| `checksums` | [template string](#templates) | no | A checksum file in the same release, by name or glob. |
| `packslip`  | table  | no | `signer`, `bundle`, and `project`; only with `verify = "packslip"`. |

An `asset` or `checksums` must match exactly one asset of the release, and a
failure lists the candidates. The remote's `sha256` pins the asset chosen.

```toml
[remotes.deploy]
type = "file"
executable = true
sha256 = "22081ff92af408f11079f76879decb09a8120755b6564e09d52bf31c4bb05231"
release = { forge = "corp", repo = "platform/deploy", tag = "v${deploy_version}", asset = "deploy-linux-amd64" }
```

The bytes are [verified](#verifying-a-release-asset) before they are
decompressed, extracted, or published. Under `verify = "digest"` they must
agree with the digest the forge publishes, the `checksums` entry for the
asset's name, and `sha256`, and at least one of those must vouch for them.

Under `verify = "packslip"` the release's [Packslip](https://packslip.dev/)
bundle, `packslip.sigstore.json` unless `bundle` names another asset, must be
signed for `project` (the forge's host and `OWNER/REPO` by default), by
`signer` or the signer this machine accepted before, for this release. Only
then is an asset chosen, among those the bundle signs, and its bytes must have
the signed name, size, and SHA-256, and agree with the forge's digest, the
`checksums` entry, and `sha256` wherever those are present or requested.

```toml
[remotes.hk]
type = "archive"
archive-root = "*"
release = { repo = "jdx/hk", verify = "packslip" }
```

#### Selecting an asset for the host

Without `asset`, batfiles chooses the asset by what its name says: its OS, its
architecture, its C library, and its format. Words in a name are read whole,
between characters that are not ASCII letters or digits, ignoring case, and
each has its aliases: `darwin`, `apple`, `osx`, and `mac` say macOS; `amd64`
and `x64` say `x86_64`; `arm64` says `aarch64`; `armv7` and `armhf` say `arm`;
`i686` and `386` say `x86`; and `universal` says every macOS architecture. The
names are those of [`facts.os` and `facts.arch`](environment.md#host-facts),
with two exceptions. A name saying `android` is an Android build, even when its
target triple also says `linux`, as `aarch64-linux-android` does. And byte
order tells PowerPC builds apart: `ppc64le` and `powerpc64le` fit only a
little-endian `powerpc64` host, and `ppc64` and `powerpc64` only a big-endian
one.

1. **Format.** The remote takes only what it installs. An archive remote takes
   a tar, plain or compressed with gzip, bzip2, xz, or zstd, or a zip. A file
   remote takes a file as it is; one with `decompress` takes a `.gz`, `.bz2`,
   `.xz`, or `.zst` file that is not a tar, whose name without that suffix is
   one a file remote takes as it is. Packages (`.deb`, `.rpm`, `.msi`,
   `.dmg`), other archive formats, checksums, signatures, scripts, documents,
   and, off Windows, `.exe` files are never chosen.
2. **Variants.** A name with a word such as `debug`, `baseline`, `fips`,
   `installer`, `source`, `src`, `checksums`, or `completions` names something
   other than the program for everyone, and is never chosen.
3. **Fit.** An asset fits when each OS and architecture its name says is the
   host's, or it says none. Once any asset that remains says an OS or an
   architecture, one that says neither does not fit, so a release's source
   tarball is never taken for a missing build.
4. **C library.** On Linux, `libc` decides among what fits, as below.
5. **Best fit.** The asset whose name says the most that matches the host
   wins: an OS, an architecture (`universal` counts for less), the C library
   chosen, and on Windows `msvc`. Among those, the preferred format wins: for
   an archive, `.tar.gz`, then `.tar.xz`, `.tar.zst`, `.tar.bz2`, `.tar`, and
   `.zip`, but `.zip` first on Windows; for a compressed file, `.gz`, then
   `.xz`, `.zst`, and `.bz2`; for a file on Windows, an `.exe` first.

Anything still tied fails, listing the tied assets, and so does a release where
nothing fits, listing every asset. Name the one wanted with `asset`.

The C library comes from [`facts.libc` and `facts.glibc`](environment.md#the-c-library).
A name saying `gnu`, `glibc`, `gnueabihf`, or `manylinux` is a GNU build; one
saying `musl` or `musleabihf` is a musl build; one saying neither, or both,
names no C library.

| `libc` | Host | Chosen among |
| --- | --- | --- |
| `auto` | GNU | GNU builds that run and builds naming no C library; if there are none, musl builds |
| `auto` | musl | musl builds and builds naming no C library |
| `auto` | Unknown | Everything that fits; the C library counts for nothing, so a GNU and a musl build tie |
| `gnu` | Any | GNU builds that run |
| `musl` | Any | musl builds |

A GNU build runs unless both its minimum glibc and the host's version are
known and the minimum is newer. Its minimum is the higher of `glibc-min` and a
version its name states, as `glibc2.31`, `glibc-2.31`, `glibc_2_31`,
`manylinux_2_28`, or `manylinux2014` (glibc 2.17) do. Versions compare
numerically one dot-separated component at a time, so `2.9` is older than
`2.31`, and `2.39.9000` is newer than `2.39`. When nothing remains, selection
fails, listing what fit otherwise. A musl name does not say a build is static;
a GNU build may still need more of the host than the name says. Off Linux,
`libc` and `glibc-min` are not read.

Both fields are templates, so they can differ by architecture. Here a GNU build
on a machine whose glibc is older than 2.31 gives way to the musl build:

```toml
[remotes.tool]
type = "archive"
archive-root = "*"
release = { repo = "owner/tool", glibc-min = "${{'x86_64': '2.31', 'aarch64': '2.35'}[facts.arch]}" }
```

and here the musl build is required whatever the host:

```toml
[remotes.tool]
type = "file"
executable = true
release = { repo = "owner/tool", libc = "musl" }
```

#### Resolving a release

A release is resolved through its forge's API, with the
[forge's credential](#forges): the repository, for its ID; the latest release,
or the release of `tag`; every page of the release's assets, of which an upload
still in progress is not one; and then the asset chosen, and the `checksums`
file, from that same listing. The asset's size, the forge's `digest` if it
publishes one, and whether the release is immutable come from the same answers;
an asset with no digest, or a release that does not say, has none and is not
immutable. A repository or tag that does not exist fails, saying which.

Each result is kept in the [release cache](state.md#releasestoml-release-cache)
for a day, the default [`cache`](#dynamic-variables) of a dynamic variable,
whether `tag` is set or not, and a later `sync` within it asks the forge
nothing. What the result depends on, such as the repository, `tag`, `asset`,
`libc`, `checksums`, the remote's type, or for an asset chosen for this host
the host's facts, selects its own entry, so changing any of them, or upgrading
glibc, resolves again. When the forge cannot be reached, or answers that its
rate limit is exhausted, the remote's entry for the same inputs is used at any
age, with a warning giving its age, and asked about again next time; without
one the run fails. Any other failure, such as a refusal or a missing tag, fails
the run. An entry used this way names the asset but does not hold its bytes:
a materialization that already holds that asset is kept, and one that does not
still needs them fetched. [`sync --refresh-remotes`](commands/sync.md#sync)
always asks the forge, and a failure fails the run, leaving the earlier
materialization and cache entry in place. Dry runs resolve releases too, and
apply commands use the materializations already present.

A release remote's [stamp](#materialization) records the asset by the
repository, release, and asset IDs its forge assigned. An asset deleted and
uploaded again under the same name and tag is a new asset, so the first `sync`
that resolves the release again fetches and verifies it, and keeps the earlier
materialization if that fails. Its cache entry is kept too, so a later `sync`
that cannot reach the forge keeps the earlier materialization rather than
fetching the asset that failed. A new `checksums` file alone changes nothing
installed. A resolution reused from the cache can name an asset deleted since,
whose download then fails until the release is resolved again; `--refresh-remotes`
does that at once. A cached resolution without the `checksums` file the source
names fails the run, naming the remote and the cache, which can be deleted.

#### Verifying a release asset

An asset's bytes are hashed as they arrive and checked before anything uses
them. Each digest names its algorithm, and batfiles checks only those it
supports: `sha256`, SHA-256.

| Evidence | Its algorithm | Applies |
| --- | --- | --- |
| The forge's `digest` | Its prefix, as in `sha256:<hex>` | When the forge publishes one |
| The `checksums` entry for the asset | SHA-256, which the format defines | Whenever `checksums` is set |
| The remote's `sha256` | SHA-256 | Whenever it is set |
| The signed artifact's digest | SHA-256, which Packslip defines | Under `verify = "packslip"` |

The bytes must match every claim under its algorithm, their count must equal
the size the forge lists, and at least one claim must remain; without one,
nothing is fetched. A configured check always applies, under either `verify`,
and one that gives a malformed digest, or a digest under an algorithm batfiles
does not support, fails. The forge's digest is optional evidence: when it is
missing, names no algorithm, or names one batfiles does not support, it
vouches for nothing and the others must. But a digest naming a supported
algorithm with a malformed value, such as `sha256:` followed by anything but
64 hexadecimal digits, fails even when every other claim matches. The
[release cache](state.md#releasestoml-release-cache) keeps the digest as the
forge published it, so a result reused from it is judged the same way.

A `checksums` file is in GNU `sha256sum` format:

```text
22081ff92af408f11079f76879decb09a8120755b6564e09d52bf31c4bb05231  deploy-linux-amd64
8d5e957f297893487bd98fa830fa6413c2b7b9a5b1d8a3e7b6e5f2a1c0d9e8f7 *deploy-darwin-arm64
```

Each line ends at a line feed, with any carriage return before it ignored. A
record is 64 hexadecimal digits, a space, a space (text mode) or `*` (binary
mode), and a file name. The asset's entry is the record naming exactly the
asset's name: `./deploy-linux-amd64`, a path, or a name that differs in case is
another file, and BSD-style `SHA256 (name) = <hex>` records are not read. No
entry, more than one even when they agree, or a line ending in the asset's
name after a space, tab, or `*` that is not a record fails; other lines are
not read. The file is fetched by the asset ID it resolved with, beside the
asset, never looked up by name again, so a file deleted since fails rather than
its replacement being read. A file larger than 1 MiB (1,048,576 bytes), as the
forge lists it or as it arrives, fails.

### Materialization

`sync` materializes (fetches or updates) every remote whose
[condition](#a-remotes-condition) holds at `remotes/<id>` before any action,
even if no action uses it. Two IDs naming one URL have separate materializations.

Git remotes clone or update under the [Git policy](safety.md#git-updates),
following `ref` when supplied. An unusable checkout at a tool-owned path is
refused under every conflict policy; see [clone validation](safety.md#clone-validation).

File and archive remotes use a sibling stamp, `remotes/<id>.batfiles-source`,
to record their fetching declaration and detect changes:

| At `remotes/<id>` | Stamp | `sync` |
| --- | --- | --- |
| Nothing | Any, or none | Fetch |
| Node of the stamp's recorded kind | Matches declaration | Keep; report unchanged at `-v` |
| Node of the stamp's recorded kind | Differs from declaration | Refetch and replace |
| Anything else | Missing, unreadable, invalid, or wrong kind | Refuse before fetching |

The stamp covers the type, URL, digest, and type-specific options. It records
[resolved](#templates) values, so a changed URL refetches. Digests compare
case-insensitively; a single pattern and a one-element list compare
equally, but pattern order matters. [Replacement](safety.md#replacing-a-materialization)
is staged and verified; a failed fetch leaves the old materialization and stamp
in place and fails the run. [`sync --refresh-remotes`](commands/sync.md#sync) forces
refetching when a declaration is unchanged.

A [release source](#release-sources) is first [resolved](#resolving-a-release),
from the release cache or its forge, and its stamp holds the source in place of
a URL: the forge and its API base, the repository, `tag`, `asset` or `libc` and
`glibc-min`, `checksums`, and `verify` with its `packslip` options, as they
resolved, beside the remote's other fields; and the payload by the IDs its forge
assigned. A materialization is current when both match, so a cached resolution
keeps it with the forge unreachable, and a different payload ID refetches even
under the same name and tag. To install, the asset's bytes are fetched by its
ID and [verified](#verifying-a-release-asset) as they are staged, the
`checksums` file first if one is set, and only then decompressed or extracted.
The stamp then records what verified them: their size and digests, each
check's evidence, including the checksum file's asset and the line and record
for the asset in it, whether the release is immutable, and the signer when
there is one. It never records a URL the bytes were requested from, a redirect,
or a credential. The [state reference](state.md#materialization-stamps) gives
the stamp's schema. Under `verify = "packslip"` nothing is fetched and the
remote fails: this build verifies no signed bundle.

A failed transfer or check names the asset, its release, and the request or
check that failed, and leaves the earlier materialization and stamp in place;
the next `sync` tries again. Actions that follow the remote run only once the
new content is published and stamped. If the stamp cannot be written, the new
content is in place without one, and `sync` refuses it as below until it is
moved aside; see [recovering a materialization](state.md#recovering-an-unstamped-materialization).

An unclaimed node, including a clone left under an ID now declared as a file
or archive, must be moved aside or removed before retrying. A Git
materialization removes any obsolete stamp beside it.

Materialization failure, including a failed [template](#templates), stops the
run before any action. Apply commands and
[dry runs](cmdline.md#dry-run-behavior) fetch nothing and use existing trees,
however stale; a dry run still resolves a release source, asking its forge only
for the release's metadata, to report what `sync` would do. An action whose source remote is absent fails naming the remote;
a missing inclusion is handled by [plan completeness](cmdline.md#plan-completeness).

### A remote's condition

```toml
[remotes.corporate]
type = "git"
url = "git@git.example.com:it/dotfiles.git"
when = "work"
```

A remote's [condition](#conditions) decides whether it may be materialized or
read. Every execution command evaluates it, including apply commands. An
excluded remote is neither updated nor read, even if a previous materialization
remains; that tree is not deleted.

An action sourcing an excluded remote fails naming the remote and reason.
Usually it should carry the same condition. An inclusion of the excluded remote
instead contributes nothing. See [exclusion reporting](cmdline.md#exclusion-reporting).

## Forges

A forge is a server with GitHub's release API. `github` is built in, as
`origin = "https://github.com"`, `api = "https://api.github.com"`, and
`credentials = "git"`. `[forges]` declares others:

```toml
[forges.corp]
origin = "https://ghe.example.com"
api = "https://ghe.example.com/api/v3"
credentials = "git"
```

| Field         | Type   | Required | Description |
|---------------|--------|:--------:|-------------|
| `origin`      | string | yes | The URL the forge's repositories are cloned under. |
| `api`         | string | yes | The URL API paths are appended to, path prefix included. |
| `credentials` | string | no  | `git` or `none`. Defaults to `none`. |

Batfiles asks a forge's API for these, each under `api` and answered with
GitHub's JSON, `Accept: application/vnd.github+json`:

| Request | Read from the answer |
| --- | --- |
| `GET /repos/OWNER/REPO` | `id`, `full_name` |
| `GET /repos/OWNER/REPO/releases/latest` | `id`, `tag_name`, and `immutable` if present |
| `GET /repos/OWNER/REPO/releases/tags/TAG` | The same; `404` when there is no such release |
| `GET /repos/OWNER/REPO/releases/ID/assets?per_page=100` | Each asset's `id`, `name`, `size`, `browser_download_url`, and `digest` and `state` if present; the next page from `Link: <URL>; rel="next"`, under `api` |
| `GET /repos/OWNER/REPO/releases/assets/ID`, `Accept: application/octet-stream` | The asset's bytes, or a redirect to them |

A `403` or `429` answer with `retry-after`, or with
`x-ratelimit-remaining: 0`, says the rate limit is exhausted; any other refusal
denies access. These are the operations of github.com and of GitHub Enterprise
Server, whose API sits under a path such as `/api/v3`, and batfiles' tests
exercise them both ways. Another server that answers them the same way can be
declared as a forge; no other product is claimed until tests exercise it.

`origin` and `api` are literal `http://` or `https://` URLs naming a host, an
optional port, and an optional path, with no credentials, query, or fragment.
They are not templates: they decide where a credential is sent. `github` cannot
be redeclared; declare github.com under another name to reach it without
credentials. An included manifest's `[forges]` is ignored, as its
[`[remotes]`](actions/include-remote.md#an-included-manifests-own-remotes) is.

A manifest holds no secret. With `credentials = "git"`, batfiles asks
`git credential fill` for the origin's host and port and the path
`OWNER/REPO.git` under the origin's path, as Git does for a clone. Git asks only
its configured helpers, such as `store`, `cache`, or an OS keychain, and
[never prompts](environment.md#variables-passed-on-to-git); whether a helper
sees the path is `credential.useHttpPath`'s to decide.

The `password` Git answers with is an API token, sent as
`Authorization: Bearer <password>`; the username plays no part. It goes only to
the `api` URL's own scheme, host, and port, and never past a redirect away from
them: an asset's bytes, which a forge serves by redirecting to a short-lived
signed URL, are fetched from there without it. It is never stored or printed,
and neither is a redirect's URL: a failure names the API URL asked and, past a
redirect, only the host it led to. Without a password the requests are
anonymous, and a refusal says that Git had no credential for the repository's
clone URL; a token the API refuses fails the request rather than being dropped.
So that a credential reaches only the server it was looked up for,
`credentials = "git"` needs `https://` for both URLs, and an `api` on the
origin's host and port; the one pair of hosts trusted as one forge is
`https://github.com` with `https://api.github.com`.

To give batfiles a token for a forge, store it as the password for the origin's
host in a helper, such as with `git credential approve`:

```sh
printf 'protocol=https\nhost=ghe.example.com\nusername=token\npassword=%s\n\n' "$TOKEN" |
  git credential approve
```

## Sources and destinations

A **repository path** identifies content within the declaring repository or a
declared remote. `symlink`, `copy`, and `git-clone-list` use one as `source`;
`symlink-dir` and `copy-dir` use one as `source-dir`.
Fetching actions and `git-clone` have their own source syntax.

```toml
source = "files/zshrc"                             # declaring repository
source = "@core/files/zshrc"                       # declared remote
source = { remote = "core", path = "files/zshrc" } # same remote path
```

The structured form is closed and requires `remote`; omitting `path` means
`@<remote>`. Both remote spellings resolve and appear in diagnostics identically.

- A remote reference must name a remote in the same manifest. Undeclared
  references fail at load time; absent materializations fail at execution.
- A file remote is named whole (`@pathogen` or `{ remote = "pathogen" }`).
  A path within it or a `source-dir` naming it is invalid.
- Tree paths must be nonempty, relative, and remain strictly inside the tree.
  `.` and `..` are allowed only within that constraint. `.`, `./`, `shell/..`,
  and a tree remote with no path are invalid.
- Use `/` separators. Anchored paths and drive prefixes are rejected according
  to the host's path syntax. Symlinks within a repository may point outside it.
- An initial `@` is reserved with no escape, including inside a structured
  `path`. Elsewhere it is ordinary text, as in `files/@work/zshrc`.

Diagnostics identify the source tree. Sources are checked when an action runs,
including dry runs. A final broken symlink counts as present for linking; copies
must read its target. `source-dir` must resolve to a directory. Clone-list
sources are read during [preparation](cmdline.md#clone-list-preparation).

`dest` and `dest-dir` are [template strings](#templates) whose resolved values
use the selected home as their relative base:

| Form | Resolution |
| --- | --- |
| `~` | Selected home |
| `~/path` or `path` | Relative to selected home |
| Absolute path | Used as written |
| Empty value or `~other` | Invalid |

Destinations may leave the selected home. Roots are anchored and paths normalized
lexically. [Location selection](environment.md#location-selection) defines roots;
[installation safety](safety.md) defines filesystem resolution, source
containment, conflicts, and staging.

## Entry filters

`include` and `exclude` select tree entries for `symlink-dir`, `copy`,
`copy-dir`, `fetch-archive`, and archive remotes. Each accepts one glob or a list;
archive `executable` patterns use the same matching rules.

```toml
include = "*rc"
exclude = ["private", "**/*.bak"]
```

Paths are relative to the root specified by the action, with `/` separators on
every platform. Patterns match the whole path, case-sensitively.

| Syntax | Matches |
| --- | --- |
| `*` | Any run of bytes within one segment, including a leading `.` |
| `?` | One byte within a segment |
| `[abc]`, `[a-z]`, `[!abc]` | One byte in, or outside, the class |
| `{a,b}` | Either alternative within one segment |
| `**` | Zero or more whole segments; must be a segment of its own |

Only `**` crosses separators: `*.bak` matches at the root, `**/*.bak` at any
depth. Classes and alternatives cannot contain `/`. Backslash is literal;
use `[*]` for a literal `*`. Byte matching means `?.txt` and `[é].txt` both
miss `é.txt`; use the literal character or `*`.

An entry is selected when it or an ancestor directory matches `include`, or
`include` is absent, and neither it nor an ancestor matches `exclude`.
Exclusion wins. `include = []` selects nothing. Unselected, nonexcluded
directories are created only when needed to hold selected descendants.
For example, including `bin` and excluding `bin/secret` installs the rest of
`bin`; including `scripts/lib` creates `scripts` holding only `lib`.

Empty patterns, leading `/`, empty/`.`/`..` segments (including a trailing `/`),
and malformed globs are load errors. Patterns matching nothing are not errors;
`-v` names the pattern and tree.

## Actions

[symlink](actions/symlink.md#symlink) · [symlink-dir](actions/symlink-dir.md#symlink-dir) · [create-dir](actions/create-dir.md#create-dir) ·
[copy](actions/copy.md#copy) · [copy-dir](actions/copy-dir.md#copy-dir) · [fetch-file](actions/fetch-file.md#fetch-file) ·
[fetch-archive](actions/fetch-archive.md#fetch-archive) · [git-clone](actions/git-clone.md#git-clone) ·
[git-clone-list](actions/git-clone-list.md#git-clone-list) · [include-remote](actions/include-remote.md#include-remote) ·
[run](actions/run.md#run)

`[[actions]]` is an ordered list. Each entry is a closed record selected by its
required `type` field.

| Field   | Type               | Required | Description                                                            |
|---------|--------------------|:--------:|------------------------------------------------------------------------|
| `type`  | action-type string |   yes    | Selects the action variant. `symlink`, `symlink-dir`, `create-dir`, `copy`, `copy-dir`, `fetch-file`, `fetch-archive`, `git-clone`, `git-clone-list`, `include-remote`, and `run` are the ones that exist. |
| `id`    | `ID`               |    no    | Makes the action addressable.                                          |
| `group` | `ID`               |    no    | Places the action in one group. See [groups](#groups).                 |
| `when`  | condition          |    no    | Runs the action only where the condition is true. See [conditions](#conditions). |
| `unless`| condition          |    no    | Runs it only where the condition is false. At most one of the two.     |

Each variant accepts only its documented fields. A field belonging to another
variant is an error when the manifest is read: for example, `symlink` takes
`source`, while `symlink-dir` takes `source-dir`. Only `symlink-dir` and
`copy-dir` accept `dot-prefix`, which adds a leading `.` to each installed name.

`symlink` and `copy` install one file or directory at one destination.
`symlink-dir` and `copy-dir` install each direct child into a destination
directory. Choose the type explicitly; it is not inferred from the source's
filesystem type. To download and unpack an archive, use
[`fetch-archive`](actions/fetch-archive.md#fetch-archive); [`fetch-file`](actions/fetch-file.md#fetch-file) installs the
downloaded bytes as one file.

[`include-remote`](actions/include-remote.md#include-remote) and [`run`](actions/run.md#run) install
nothing of their own. An inclusion names a [remote](#remotes) and takes what that
repository's manifest declares, at its position in this list; a `run` action
runs a command, as often as its trigger says.

### Groups

A group consists of the actions whose `group` field names it. Each action has at
most one group; there is no `[groups]` declaration. Group values use the
[ID syntax](#names-and-ids), and may share names with actions.
Membership does not change declaration order or require adjacency.

Use groups to apply, disable, or skip members together. See
[selection](cmdline.md#selecting-what-a-run-does).

### The transfer both fetching actions share

Both fetching actions use these rules:

- HTTP, HTTPS, and [`file://`](#file-urls) URLs; up to five redirects.
- Status `200 OK` is required. Partial, empty-status, and conditional responses
  such as 206, 204, and 304 fail.
- An optional `sha256` is checked against the downloaded bytes. A mismatch
  reports both digests and installs nothing. Archives are verified before
  extraction, and compressed files before decompression.
- No `Accept-Encoding` request header. Proxy environment variables are honored.
- TLS certificates are validated against the platform's trust store, including
  private and corporate CAs the machine trusts, with no batfiles setting: the
  Windows certificate store, Keychain trust settings on macOS, and the
  distribution's CA bundle on Linux, which `SSL_CERT_FILE` and `SSL_CERT_DIR`
  replace when set.
- TLS 1.3 key exchange prefers the hybrid post-quantum group `X25519MLKEM768`,
  and falls back to a classical group with a server that does not offer it.
- Thirty seconds to connect, thirty seconds to receive response headers, and
  ten minutes total for the body.

An incomplete or failed transfer is not published. See
[staging and publication](safety.md#staging-and-publication).

#### File URLs

A `file://` URL reads a whole local file and verifies `sha256` if supplied.
HTTP status, redirects, proxies, and timeouts do not apply.

Use an absolute path: `file:///home/you/tool.tar.gz`,
`file://localhost/home/you/tool.tar.gz`, or `file:///C:/tools/a.zip` on Windows.
Paths are percent-decoded; encode spaces as `%20`, `?` as `%3F`, and `#` as
`%23`. Queries, fragments, and hosts other than `localhost` are load errors.
Missing or unreadable files fail when the action runs, naming the path.

#### An included manifest's own `[remotes]`

See [An included manifest's own `[remotes]`](actions/include-remote.md#an-included-manifests-own-remotes).

## The clone list format

A `git-clone-list` source is a text file with one repository per line:

```text
# vim plugins
https://github.com/tpope/vim-fugitive.git
https://github.com/romkatv/powerlevel10k.git dest-name=p10k id=p10k
https://github.com/company/internal-zsh-tools.git when="work" # work only
```

```text
<repository> [<key>=<value> ...] [# <comment>]
```

The repository is the first whitespace-delimited field, passed unchanged to
Git. Blank lines are ignored. The first `#` outside quoted values begins a
comment; encode a repository URL's literal `#` as `%23`.

| Key | Type | Description |
| --- | --- | --- |
| `id` | ID | Entry address suffix and diagnostic name |
| `ref` | string | Branch, tag, or commit; follows [ref rules](actions/git-clone.md#ref-following-one-branch-tag-or-commit) |
| `dest-name` | string | Explicit clone directory name |
| `when` / `unless` | condition | Entry gate; at most one |

Unknown keys, repeated keys, empty `key=` values, and fields lacking `=` fail.
Values may be quoted with `'` or `"` to contain spaces or `#`. Inside quotes,
only `\\`, `\"`, and `\'` are escapes; other escapes and unclosed quotes fail.

Conditions use the enclosing action's scope and the shared
[condition rules](#conditions). See [preparation](cmdline.md#clone-list-preparation)
for evaluation timing. An explicit `id` permits [individual selection](cmdline.md#addresses)
and appears in diagnostics as `id=p10k, plugins.txt line 3`; otherwise entries
are named by file and line. IDs are never derived from directory names:
`ack.vim` is a valid directory name but not an ID.

### What a clone is called

Without `dest-name`, use everything after the repository's last `/` or `:`,
removing a trailing `.git`. This derivation is textual, independent of URL kind.

Derived or explicit names must be one directory component: nonempty, not `.`,
`..`, or `.git`, and containing no `/`, `\`, or `:`. An invalid derived name
asks for an explicit `dest-name`.

Destination names must be unique ignoring case on every platform; entry IDs
must also be unique. Duplicate errors name both lines. One repository under two
distinct destination names is valid, and destination spelling is preserved.
The first error stops list loading, identifying the file, line, and fault.

## Variables

`[vars]` maps [variable names](#names-and-ids) to strings, dynamic
declarations, or lists of cases:

```toml
[vars]
work = "false"
profile = "personal"
rank = "3"
email = { command = ["git", "config", "user.email"], cache = "1d" }
fzf_tag = { github-release = "junegunn/fzf" }
shell = { cases = [{ when = "facts.os == 'macos'", value = "zsh" }, { value = "bash" }] }
```

Variables feed `when`, `unless`, and [templates](#templates). Static values
must be strings, including empty strings: `work = true` and `rank = 3` are load
errors. A table must match the [dynamic-variable](#dynamic-variables) schema,
or hold only [`cases`](#variables-chosen-by-case).

Every string value is a [template](#templates), so a variable can be built from
host facts, the environment, dynamic variables, and other variables:

```toml
[vars]
email     = "me@${profile}.example.com"
is_mac    = "${facts.os == 'macos'}"
fzf_ver   = "${fzf_tag.substring(1)}"
arch_name = "${{'x86_64': 'amd64', 'aarch64': 'arm64'}[facts.arch]}"
```

A reference names a variable, not a position: `email` may read `profile`
wherever either is declared. A value without `${` is plain text, and `$${`
writes a literal `${`. A value that does not parse is a load error naming the
variable. Values given by `vars.toml`, `BATFILES_VAR_*`, and `--var` are never
templates.
[When a template is evaluated](#when-a-template-is-evaluated) covers when a
value is computed, what it reads, and what happens when it cannot be.

See [variable precedence](environment.md#variable-precedence) for machine
values, environment and CLI overrides, and inclusion scopes. Dynamic
declarations in force are captured even when no condition uses them; see
[evaluation](state.md#when-declarations-are-evaluated).

### Variables with no value

A declared variable can have **no value**: a template that cannot be evaluated,
such as one naming an undeclared variable or one that reads a variable with no
value; a [dynamic declaration](#dynamic-variables) with nothing captured or
cached; or [cases](#variables-chosen-by-case) that choose none, or whose chosen
case has no value. It still declares the variable and overrides lower layers. Reading it
as a bare name is an [evaluation failure](#when-a-condition-cannot-be-evaluated);
reading it as `vars.<name>` gives the empty string, as for an undeclared name.
[`vars list`](commands/vars.md#vars-list) shows it as `no value` with the
reason.

### Dynamic variables

A table under `[vars]` declares a variable whose value is captured rather than
written: by running a [command](#command-declarations), or by looking up a
[GitHub release](#github-release-declarations). A table is exactly one kind:
`github-release` together with `command`, `capture`, or `command-timeout` is a
load error, as is `github-url` or `timeout` beside `command`, and the error
names the conflicting field. A table with none of `command`, `github-release`,
and [`cases`](#variables-chosen-by-case) is a load error too. Both kinds share
`cache`:

| Field   | Type     | Required | Default | Description                                                          |
|---------|----------|:--------:|---------|----------------------------------------------------------------------|
| `cache` | duration |    no    | `"1d"`  | How long a captured value is reused before it is captured again.     |

[Cache rules](state.md#dynamic-varstoml-dynamic-variable-cache) define reuse,
refresh, and failure fallback.

A declaration with no captured or cached value has
[no value](#variables-with-no-value), with no warning from batfiles: a
condition reading it by its bare name closes for both `when` and `unless`, and
says why, such as `command exited with status 127`. A command's own standard
error still [shows](environment.md#how-dynamic-commands-are-run) unless
`--quiet` is given.

#### Templated fields

A declaration's source fields are [templates](#templates): `command`, as a
string or each element of a list, `github-release`, and `github-url`.
`capture`, `cache`, `command-timeout`, and `timeout` are literal.

```toml
[vars]
fork      = "junegunn"
ghe_host  = "https://ghe.${domain}"
fzf_tag   = { github-release = "${fork}/fzf" }
tool_tag  = { github-release = "platform/cli", github-url = "${ghe_host}" }
repo_mail = { command = ["git", "-C", "${dotdir}", "config", "user.email"] }
has_vault = { command = ["op", "vault", "get", "${vault}"], capture = "status" }
```

The fields are evaluated in the scope of the manifest that declares them, like a
`[vars]` value: after the variables they name, against that scope's values; see
[when a template is evaluated](#when-a-template-is-evaluated). A leaf
declaration resolves once, in the leaf, and every inclusion uses its result,
whatever the inclusion overrides. A remote's declaration resolves in each
inclusion of the remote, against the values visible there. What the fields
resolve to decides what runs or is asked, and which
[cache entry](state.md#dynamic-varstoml-dynamic-variable-cache) holds the
value: each distinct resolution has its own entry, and equal resolutions share
one capture per command.

The fields are evaluated in order: `command`, or each of its elements in order;
`github-release`, then `github-url`. When one fails to evaluate, or resolves to
a value its field refuses, the declaration has
[no value](#variables-with-no-value): nothing runs, no lookup is made, no cached
value is used, and batfiles prints no warning. The reason, shown where the
variable is read by its bare name and in
[`vars list`](commands/vars.md#vars-list), starts with the field. A field that
read a variable with no value gives that variable's reason, such as
``command reads `vault`: not cached``. Any other failure gives the error and
the variables the field read itself, such as
``github-url resolves to a value that is not a valid URL (reads `host`)``,
naming `host` even when it is a literal. A reason never quotes a field's
template or what it resolved to.

As in any template, a bare name with no value fails, while `vars.<name>` reads
it as the empty string, so the field resolves and the command runs with an
empty argument. A command should read each input it needs by its bare name, so
that a missing input stops it.

#### Command declarations

A `command` declaration's value is what a command produces. Both TOML
spellings are the same record:

```toml
[vars]
email = { command = ["git", "config", "user.email"], cache = "24h" }

[vars.has_op]
command = "command -v op >/dev/null"
capture = "status"
cache = "1h"
command-timeout = "5s"
```

| Field             | Type                               | Required | Default    | Description                                                                     |
|-------------------|------------------------------------|:--------:|------------|---------------------------------------------------------------------------------|
| `command`         | template, or non-empty list of templates |   yes    |            | A shell command line, or a program and its arguments run without a shell.       |
| `capture`         | `"stdout"` or `"status"`           |    no    | `"stdout"` | The trimmed standard output, or `"true"`/`"false"` from the exit status.        |
| `command-timeout` | duration                           |    no    | `"5s"`     | How long the command may run before it is killed. Greater than zero.            |

Unknown fields, empty command lists, invalid capture modes or durations, and
zero timeouts are load errors.

[Execution](environment.md#how-dynamic-commands-are-run) defines shell selection,
working directory, streams, limits, and capture semantics. Remote command
declarations require [`allow-dynamic-vars`](#git).

Each list element is one argument, whatever its value holds. A string command
hands its resolved text to a shell, so a variable written into it is exposed
as one in a [`run` action's command](actions/run.md#how-the-command-runs) is:
a value holding a quote, `;`, or `$(...)` changes what the shell runs. Prefer
the list form for interpolated values. A value another dynamic variable
captured is only as trustworthy as its source: a `github-release` tag is
chosen by the owner of the upstream repository.

In a string command, `${...}` is batfiles' and `$NAME` is the shell's; `$${`
hands the shell a literal `${`. On Unix:

```toml
[vars]
HOME = "/srv/dotfiles"
seen = { command = "printf '%s %s %s' \"${HOME}\" \"$HOME\" \"$${HOME}\"" }
```

`${HOME}` is the batfiles variable, `/srv/dotfiles`. The shell receives `$HOME`
and `${HOME}` and expands both from its own environment.

#### GitHub release declarations

A `github-release` declaration's value is the tag of a GitHub repository's
latest release, so a manifest can follow a project's releases without a fixed
URL. A [template](#templates) builds the download URL from it:

```toml
[vars.fzf_tag]
github-release = "junegunn/fzf"
cache = "1d"

[remotes.fzf]
type = "archive"
url = "https://github.com/junegunn/fzf/releases/download/${fzf_tag}/fzf-${fzf_tag.substring(1)}-linux_${{'x86_64': 'amd64', 'aarch64': 'arm64'}[facts.arch]}.tar.gz"
```

| Field            | Type                                      | Required | Default                | Description                                                        |
|------------------|-------------------------------------------|:--------:|------------------------|--------------------------------------------------------------------|
| `github-release` | template                                  |   yes    |                        | `OWNER/REPO` whose latest release's tag is the value.              |
| `github-url`     | [template](#the-github-url-field)         |    no    | `"https://github.com"` | The GitHub host to ask, as an `http://` or `https://` URL.         |
| `timeout`        | duration                                  |    no    | `"10s"`                | How long the whole lookup may take. Greater than zero.             |

`OWNER/REPO` is an owner of ASCII letters, digits, and `-`; one `/`; and a
repository of those, `_`, and `.`, but not `.` or `..`. A scheme, a host, or a
`.git` suffix is refused. A literal is checked as the manifest loads, and a
templated one each time the declaration resolves, so a variable can switch a
manifest to a fork:

```toml
[vars]
fork = "junegunn"
fzf_tag = { github-release = "${fork}/fzf" }
```

The value is the tag exactly as GitHub names it, such as `v0.65.2`, with
nothing stripped; remove a prefix in the template, as
`${fzf_tag.substring(1)}` does above. "Latest" is GitHub's: the most recent
release that is neither a draft nor a prerelease.
[How a lookup is made](environment.md#how-github-release-lookups-are-made)
defines the request and its failures. A lookup runs no code, so a remote's
declarations need no permission. Asset naming (`amd64` or `x86_64`, `darwin` or
`macos`, with or without a `v`) is the manifest's to spell; batfiles does not
guess it.

When an asset's name holds no version, no variable is needed:
`https://github.com/OWNER/REPO/releases/latest/download/ASSET` is a plain URL
that always names the latest release's asset.

What a download built from the tag does on a new release depends on what
fetches it. A [file or archive remote](#materialization) refetches when its
resolved URL changes, so the next `sync` after a release downloads it. A
[seed](safety.md#seeds-do-not-replace-and-so-do-not-refuse), such as
`fetch-archive`, keeps what it first installed until
[`--refresh-content`](safety.md#refreshing-seeds). A fixed `sha256` matches one
release, and a templated one can select a known digest for each tag; see
[what is not sandboxed](safety.md#what-is-not-sandboxed).

##### The `github-url` field

`github-url` names the host a declaration asks: GitHub Enterprise Server, for
example. Declarations may mix hosts. No environment variable changes the
default.

```toml
[vars.internal_cli_tag]
github-release = "platform/cli"
github-url = "${env.GHE_URL}"
```

It is a template like the declaration's other
[fields](#templated-fields), so it can read variables as well as `env` and
`facts`. In an included manifest, reading `env` needs the remote's
[`allow-env-templates`](actions/include-remote.md#templates-and-the-host-environment),
as any template there does; a literal URL needs nothing.

The value must be an `http://` or `https://` URL naming a host, then
optionally `:` and a decimal port from 1 to 65535, then optionally a path; one trailing `/` is removed. The
host is a name of ASCII letters, digits, `-`, `.`, and `_`, which includes an
IPv4 address, or an IPv6 address in brackets. The release path is appended to
it, so a query or fragment is refused, as are credentials before an `@`: a
lookup sends none, and the resolved URL is recorded in the cache. A literal is
checked when the manifest loads; a templated value is checked each
time the declaration resolves, including under `vars list --no-refresh`, because
the resolved URL is part of what a cache entry
[records](state.md#dynamic-varstoml-dynamic-variable-cache).

A `github-url` that fails to evaluate or resolves to an invalid URL leaves the
variable with [no value](#variables-with-no-value), as any failed
[field](#templated-fields) does, rather than failing the run. An unset
environment variable is the empty string, so `${env.GHE_URL}` on a machine
without it leaves the variable with no value rather than stopping a `sync`. A
load error may quote a literal URL or a template as written, unless it holds an
`@` and so could hold credentials.

#### Duration values

`cache`, `command-timeout`, and `timeout` are strings holding a number and a unit,
optionally repeated: `30s`, `5m`, `1h`, `1d`, `1w`, `1h 30m`. Units may be
abbreviated or spelled out (`2 hrs`, `90 minutes`), separated by whitespace or
commas, and sub-second units are accepted (`500ms`). A clock-style `HH:MM:SS`
form is accepted too (`01:30:00`). A fraction is allowed on the last unit
written, and only for hours or smaller: `1.5h` and `1m 30.5s` are durations,
`1.5d` and `1.5h 30m` are not. ISO 8601 durations such as `PT1H` are not.

A day is exactly 24 hours and a week exactly 7 days. Months and years have no
fixed length, so they are not durations. A negative duration, written `-1h` or
`1h ago`, is invalid. Zero is a valid `cache`, where it means a value is never
fresh, and an invalid `command-timeout` or `timeout`, which would stop every
capture before it could answer.

### Variables chosen by case

A table holding only `cases` declares a variable whose value comes from the
first case that matches:

```toml
[vars.editor]
cases = [
  { when = "facts.os == 'macos'", value = "code" },
  { when = "env.DISPLAY != ''", value = "gvim" },
  { value = "vim" },
]
```

Each case has an optional `when` and exactly one of `value`, `command`, or
`github-release`:

| Field            | Type                                    | Required | Description                                                                                              |
|------------------|-----------------------------------------|:--------:|----------------------------------------------------------------------------------------------------------|
| `when`           | [condition](#conditions)                |    no    | Whether the case matches. A case without one always matches.                                             |
| `value`          | [template](#templates)                  | one of   | The variable's value, as a string `[vars]` value is.                                                     |
| `command`        | template, or list of templates          | one of   | A [command declaration](#command-declarations), with its `capture`, `command-timeout`, and `cache`.      |
| `github-release` | template                                | one of   | A [GitHub release declaration](#github-release-declarations), with its `github-url`, `timeout`, and `cache`. |

A `command` or `github-release` case takes its kind's fields and defaults, so
each command carries its own capture and cache settings. Cases may overlap, so
a specific case can precede a general one. On a machine that declares a `work`
variable:

```toml
[vars.email]
cases = [
  { when = "work && facts.os == 'macos'", command = ["corp-profile", "email"], cache = "1h" },
  { when = "work", command = ["git", "config", "--get", "user.email"] },
  { value = "me@example.org" },
]
```

`cases` is the table's only field, and lists at least one case. A case without
`when` must be the last, since no case after it could be chosen; none is
required. A case takes no `unless`. A case with none of `value`, `command`, and
`github-release`, with `value` beside any other field but `when`, or with a
dynamic declaration's [errors](#dynamic-variables) is a load error naming the
case by its position, as in ``variable `email` case 2``. Every case is checked as
the manifest loads, whatever its guard would decide: its guard and templates
parse, its literal fields satisfy their rules, and its kind's fields are
valid.

#### How a case is chosen

Guards are evaluated in order, with the [condition](#the-expression) syntax and
[truthiness](#truthiness) rules, against the scope that declares the variable.
A false guard moves on to the next case. The first true guard, or the first
case without one, chooses its case, and only that case's payload is evaluated:
a `value` as a string `[vars]` value is, and a `command` or `github-release` as
a [dynamic declaration](#dynamic-variables) is, with its
[templated fields](#templated-fields), [permissions](#cases-in-an-included-manifest),
and [cache](#the-cache-of-a-chosen-case). An unchosen case's command never runs
and its lookup is never made.

The variable has [no value](#variables-with-no-value) when:

- no guard is true. [`vars list`](commands/vars.md#vars-list) says
  `no case matched`.
- a guard cannot be evaluated, for any reason a
  [condition](#when-a-condition-cannot-be-evaluated) cannot. Selection stops
  there; it does not move on. In the example above, a machine that declares no
  `work` does not get the personal address; the reason names the case and why:
  ``case 1 when cannot be evaluated: `work` is not declared``.
- the chosen case's payload has no value: a template that cannot be evaluated,
  or a command or lookup that leaves
  [nothing usable](state.md#freshness-and-refresh-behavior). Selection never
  resumes after a case is chosen. The reason starts with the case, as in
  `case 1: command exited with status 127`.

As for any variable with no value, batfiles prints no warning; the reason shows
where the variable is read by its bare name, and in `vars list` and `-vv`. The
variable is still declared and still overrides lower layers.

#### Dependencies and overrides

A case variable's text is every guard and payload template, chosen or not. It
is evaluated after every variable they name, as described in
[when a template is evaluated](#when-a-template-is-evaluated), so a name in a
case that is never chosen still orders evaluation and can still form a cycle.
A variable named only by a guard that is never evaluated, or by a payload that
is never chosen, may have no value without affecting selection. A separately
declared dynamic variable is captured by its own rules, even if only an
unchosen case reads it.

A higher layer, such as `vars.toml` or `--var email=x`, replaces the whole
declaration before evaluation is ordered, as it does any manifest value: none
of its guards is evaluated and none of its commands runs.

#### Cases in an included manifest

An included remote's cases follow its
[permissions](actions/include-remote.md#variables-an-included-remote-declares):

- A chosen `command` case runs only if the leaf sets `allow-dynamic-vars` on
  the remote. Without it, the command does not run and the variable has no
  value, with a reason naming the permission. A chosen `value` or
  `github-release` case needs no permission. A remote's standalone command
  declaration without the permission is not declared at all; a case variable
  is declared either way.
- A guard is a condition, so it reads `env` without permission, as a
  condition on a remote's records does. A chosen case's `value`, `command`, or
  `github-release` is a template, so it reads `env` only if the leaf sets
  [`allow-env-templates`](actions/include-remote.md#templates-and-the-host-environment)
  on the remote.

#### The cache of a chosen case

A chosen `command` or `github-release` case is
[cached](state.md#dynamic-varstoml-dynamic-variable-cache) under its
variable's key, its entry recording what its fields resolved to. A case that
resolves to a different command, capture mode, repository, or host never
serves another case's entry, including under `--no-refresh`, which reports
`cached for a different declaration` rather than another case's value. Cases
that resolve alike share an entry, as equal resolutions of one declaration
do. Within one command they also share a capture, but only if their `cache`
durations and timeouts agree, defaults included; otherwise each judges the
entry by its own `cache` and captures within its own timeout, so a `0s` case
captures again even after another case captured the same command.
[`vars refresh <name>`](commands/vars.md#vars-refresh) marks every case's
entries.

## Conditions

Actions, clone-list entries, remotes, and default-disabled candidates may carry
one condition, and each [case](#variables-chosen-by-case) of a variable may
carry a `when`:

| Field | The record applies when |
| --- | --- |
| `when` | True |
| `unless` | False |

Writing both is a load error.

```toml
[[actions]]
type = "symlink"
id = "gitconfig-work"
source = "git/gitconfig.work"
dest = "~/.gitconfig"
when = "work && facts.os == 'macos'"
```

### The expression

Values use [Simple Expressions](https://github.com/abatkin/expressions-rs).
Every expression is parsed during document loading, even if never evaluated;
a syntax error names the file, the record or clone-list line, and the position
in the expression.

User variables are string-valued bare identifiers. Reserved namespaces
[`facts`](environment.md#host-facts),
[`env`](environment.md#host-environment), and `vars` also return
strings. Use member syntax for identifier-compatible keys (`facts.os`) or
index syntax for any key (`env["XDG_CURRENT_DESKTOP"]`). `vars` is always
followed by a name; see [identifiers](#identifiers).

### Identifiers

| Lookup | Declared/set | [No value](#variables-with-no-value) | Missing |
| --- | --- | --- | --- |
| Bare user variable | Its string value, including empty | Evaluation error | Evaluation error |
| `vars.<name>` | Same user value | Empty string | Empty string |
| `facts.<key>`, `env.<key>` | Host value | | Empty string |

Use a bare identifier to catch undeclared names, or `vars` for optional ones:

```toml
when = "work"                     # error if undeclared
when = "vars.work"                # false if undeclared
when = "vars.work || vars.school"
```

`vars` must be followed by a variable's name, as `vars.<name>` or with the name
quoted, `vars['<name>']`, in every condition and template. Anything else after
`vars` is a load error reported like a syntax error, at the position of `vars`:
an index computed by an expression or an integer (`vars[which]`, `vars[0]`), or
`vars` used as a value (`f(vars)`, `[vars][0]`, `vars` alone). The variables a
value reads must be named in its text, since that decides
[the order values are evaluated in](#when-a-template-is-evaluated). To choose
among variables, name each candidate in a dictionary:

```toml
pick = "${ {'a': vars.opt_a, 'b': vars.opt_b}[which] }"
```

`env` and `facts` accept any index that evaluates to a string, including a
computed one (`env[name]`); an integer index fails evaluation.
[Precedence](environment.md#variable-precedence) chooses each user value.

### Truthiness

The condition result and every `&&`, `||`, and `!` operand use this table:

| Value | Boolean interpretation |
| --- | --- |
| Boolean | Itself |
| Number | False at zero, otherwise true |
| `"true"`, `"1"`, `"yes"`, `"on"` | True |
| `"false"`, `"0"`, `"no"`, `"off"`, `""` | False |
| Anything else | Evaluation error |

Comparison and `+` retain the expression language's rules. For example,
`profile = "personal"` needs a comparison, not `when = "profile"`.

### When a condition cannot be evaluated

Undeclared bare identifiers, bare identifiers with
[no value](#variables-with-no-value), invalid truthiness, arithmetic overflow,
and other evaluation failures close the gate for **both `when` and `unless`**. The record
is skipped, with [a warning](cmdline.md#exclusion-reporting) that permits
[continuation](cmdline.md#execution-failures). Diagnostics include the condition
and remedy but never the offending value.

Variables that
[refer to each other in a cycle](#when-a-template-is-evaluated) fail the command
when their scope is built, before any condition reading them is evaluated.
[Selection](cmdline.md#selection-by-command) determines when action conditions
are evaluated or waived. Bootstrap conditions are evaluated only when their
candidates are offered.

## Templates

A **template string** is a field in which each `${...}` is an
[expression](#the-expression) whose value is written into the text:

```toml
[remotes.tool]
type = "file"
url = "https://downloads.example.com/tool/${facts.os}-${facts.arch}/tool.gz"
decompress = true
```

`$${` writes a literal `${`; any other `$` is ordinary text.

### Template fields

| Record | Template fields |
| --- | --- |
| [`git`](#git) remote | `url`, `ref` |
| [`file`](#file) and [`archive`](#archive) remotes | `url`, `sha256` |
| [`fetch-file`](actions/fetch-file.md#fetch-file), [`fetch-archive`](actions/fetch-archive.md#fetch-archive) | `source`, `dest`, `sha256` |
| [`git-clone`](actions/git-clone.md#git-clone) | `source`, `dest`, `ref` |
| [`symlink`](actions/symlink.md#symlink), [`copy`](actions/copy.md#copy), [`create-dir`](actions/create-dir.md#create-dir) | `dest` |
| [`symlink-dir`](actions/symlink-dir.md#symlink-dir), [`copy-dir`](actions/copy-dir.md#copy-dir), [`git-clone-list`](actions/git-clone-list.md#git-clone-list) | `dest-dir` |
| [`run`](actions/run.md#run) | `command`: the shell string, or each list element; `cwd`; each `env` value |
| [`[vars]`](#variables) | Every string value |
| [`include-remote`](actions/include-remote.md#variables-for-one-inclusion) | Each `vars` value |
| [Dynamic variable](#templated-fields) | `command`: the shell string, or each list element; `github-release`; `github-url` |
| [Case](#variables-chosen-by-case) | `value`; a `command` or `github-release` case's fields, as for a dynamic variable |

No other field is a template.

### When a template is evaluated

A template reads what a [condition](#identifiers) on the same record reads.
Remotes and leaf actions use the leaf's variables; an
[inclusion's](actions/include-remote.md#variables-for-one-inclusion) actions use
the inclusion's. A template in an included manifest, including a `[vars]` value
it declares, reads `env` only with its remote's
[permission](actions/include-remote.md#templates-and-the-host-environment).
Each `${...}` must give a string, number, or boolean.

Templates are parsed when the manifest loads, so a syntax error is a load error
naming the record and field.
Each is evaluated once, including in dry runs:

- a `[vars]` value when the [scope](environment.md#variable-precedence) of
  the manifest declaring it is built: the leaf's once, when a command starts,
  before remotes are materialized, and an included remote's when each
  inclusion of it opens, as described below;
- an `include-remote` `vars` value when its inclusion opens, in the leaf's
  scope; see
  [variables for one inclusion](actions/include-remote.md#variables-for-one-inclusion);
- a [dynamic declaration's](#templated-fields) fields when the scope of the
  manifest declaring it is built, as a `[vars]` value is;
- a [case's](#variables-chosen-by-case) guards, and then its chosen payload,
  when the scope of the manifest declaring it is built, as a `[vars]` value is;
- a remote's when `sync` or `clone` [materializes](#materialization) it;
- an action's when the action is dispatched, including by
  [`apply-action`](commands/apply-action.md#apply-action); a `run` action's only
  when its [trigger](actions/run.md#triggers) fires.

Output shows resolved values, except a `run` action's command, which is shown
as written. A literal value is checked when the manifest
loads; a templated one is checked by the same rule once it resolves.

Building a scope works out every variable in it, templates and
[dynamic declarations](#dynamic-variables) alike, whether or not anything reads
them. Conditions, remotes, and actions then read those finished values. A
variable that cannot be worked out has [no value](#variables-with-no-value),
which matters only to what reads it.

A `[vars]` value reads the **final** value of each variable it names, after
[precedence](environment.md#variable-precedence), and a value a higher layer
overrides is never evaluated: with `--var b=x`, `b = "${a}"` does not run. A
value is evaluated in the scope where it is declared, against that scope's
values. An inclusion's scope keeps every leaf value the leaf scope worked out, so
inside an inclusion that overrides `profile`, the leaf's
`email = "me@${profile}"` keeps the leaf's value while the remote's
`label = "team-${profile}"` reads the override; see
[variable precedence](environment.md#variable-precedence).

Within a scope, each value is evaluated after every variable its text names.
A [case variable's](#variables-chosen-by-case) text is every guard and payload
of every case, chosen or not.
A dynamic declaration's text is its [templated fields](#templated-fields), so
whatever they name, another dynamic variable included, is worked out before the
declaration captures. Batfiles takes the scope's variables in name
order; for each not yet evaluated, it first evaluates, the same way, each
variable its value names, in name order, and then the value itself. With
`a = "${z}"`, `y = "1"`, and `z = "2"`, the order is `z`, `a`, `y`. The order
comes from the text, not from what an evaluation happens to read, so a name in
an operand that `&&` or `||` would skip still counts. A chain of values may be
any length.

A value that names itself, directly or through other variables, fails every
command whose scope holds it, before anything in that scope is evaluated,
naming the variables in a chain:

```text
error: variables refer to each other in a cycle: path -> path; a variable's value cannot read itself, directly or through other variables, even in an operand that && or || would skip
```

Only the values in force count: `a = "${false && b}"` with `b = "${a}"` is a
cycle, and so is `a = "${b}"` with `b = "${a}"`, unless `--var b=x` overrides
`b`. So is `a = { command = ["printf", "${b}"] }` with `b = "${a}"`, and so is
a case variable `a` with `b = "${a}"` whose unchosen case reads `b`. An included manifest's own variables can refer to each other in a cycle in
its inclusion's scope (remote `a = "${b}"` and `b = "${a}"`); its error starts
with the inclusion's label:

```text
error: include-remote `corp`: variables refer to each other in a cycle: a -> b -> a; ...
```

A remote's value that reads a leaf value is not a cycle even if the leaf value
names the remote's variable: with remote `a = "${b}"` and leaf `b = "${a}"`,
the leaf's `b` has no value (`` `a` is not declared ``), and so does the
remote's `a`, which reads it. A remote declaration whose field reads `b` has no
value either, and runs nothing.

A cycle stops its scope before any of its
[dynamic variables](#dynamic-variables) is captured. Values the leaf or an
earlier inclusion captured before a later inclusion's cycle fails the command
are still [saved](state.md#lifecycle).

### When a template cannot be used

A template that fails to evaluate, or resolves to an invalid value, fails its
record instead of skipping it as a [condition](#when-a-condition-cannot-be-evaluated)
does: an [execution failure](cmdline.md#execution-failures) for an action, a
[materialization failure](#materialization) for a remote. Reading a variable
with [no value](#variables-with-no-value) by its bare name is such a failure.
A variable's own template is the exception: the variable has no value, and only
what reads it fails. So is a dynamic declaration's field: nothing is captured,
and the variable [has no value](#templated-fields).

```text
error: create-dir action 2: dest "~/${nope}" cannot be evaluated at character 5: `nope` is not declared. ...
```

Errors never show a variable's value or anything computed from it, including
an invalid resolved value.

## Default-disabled bootstrap entries

`[default-disabled]` proposes initial disables for a fresh machine:

```toml
[default-disabled]
actions = [
  "p10k",
  "corp.zshrc",
  { id = "gui-app", unless = "facts.os == 'macos'" },
]
groups = ["gui"]
```

| Key | Elements |
| --- | --- |
| `actions` | Actions or clone-list entries to disable |
| `groups` | Groups to disable |

Each element is either a bare address, which is an unconditional candidate, or
a candidate record. Addresses and records mix freely within one list.

### Candidate record

| Field | Type | Required | Description |
| --- | --- | :---: | --- |
| `id` | address | yes | Action, clone-list entry, or group to disable, by the list holding the record |
| `when` / `unless` | condition | no | Offer the candidate only when its gate passes; at most one |

A list may instead be written as an array of tables, one record per table:

```toml
[[default-disabled.groups]]
id = "gui"
unless = "facts.os == 'macos'"
```

The two spellings cannot be combined for one list: declaring both
`actions = [...]` and `[[default-disabled.actions]]` is a TOML duplicate-key
error. A long record can use a multi-line inline table.

Records are closed and [address syntax](cmdline.md#addresses) is validated, but
names are never resolved. Candidates may name included content or actions a
later repository revision introduces. The same address may appear more than
once, such as with a different condition per operating system.

Only the leaf's candidates are considered, by
[`clone` or `sync --bootstrap`](commands/clone.md#what-the-bootstrap-decides).
[Bootstrap adoption](state.md#bootstrap-adoption) defines eligibility and
persistence; [precedence](environment.md#bootstrap-adoption-precedence) defines
overrides. Conditions are always parsed at manifest load, and evaluated only
when candidates are offered during bootstrap. Other commands ignore the section.
