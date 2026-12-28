# Remotes and forges

Declare external content in [`batfiles.toml`](repoformat.md#top-level-schema).
To install a tool from a GitHub release, start with the [release guide](guides/releases.md).

[Git](#git) · [File](#file) · [Archive](#archive) · [Release sources](#release-sources) ·
[Asset selection](#selecting-an-asset-for-the-host) · [Verification](#verifying-a-release-asset) ·
[Materialization](#materialization) · [Conditions](#a-remotes-condition) · [Forges](#forges)

## Remotes

`[remotes]` is a map from a name to a record describing content this repository
does not hold: another repository, a file, or an archive. The key is the remote's
[ID](repoformat.md#names-and-ids):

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
| `when`   | condition          |    no    | See [conditions](variables.md#conditions).                                  |
| `unless` | condition          |    no    | At most one of the two.                                         |

A `type` the schema does not name is refused as the manifest is read, because
there is no record behind it to check, and so is a field the selected variant
does not have.

### `git`

A repository for git to clone.

| Field                 | Type    | Required | Description                                                                 |
|-----------------------|---------|:--------:|-----------------------------------------------------------------------------|
| `url`                 | [template string](variables.md#templates) |   yes    | A repository for git to clone. Never empty.                                 |
| `ref`                 | [template string](variables.md#templates) |    no    | A branch, tag, or commit to follow. Never empty.                            |
| `allow-dynamic-vars`  | boolean |    no    | Whether an included manifest's [dynamic-variable](variables.md#dynamic-variables) commands run. Defaults to `false`. |
| `allow-env-templates` | boolean |    no    | Whether an included manifest's templates may read `env`; see [templates and the host environment](actions/include-remote.md#templates-and-the-host-environment). Defaults to `false`. |
| `allow-commands`      | boolean |    no    | Whether an included manifest's [`run`](actions/run.md#in-an-included-manifest) actions run their commands. Defaults to `false`. |

`url` follows [`git-clone` source syntax](actions/git-clone.md#git-clone), and `ref` follows its
[ref rules](actions/git-clone.md#ref-following-one-branch-tag-or-commit). `branch` is not a field.

`allow-dynamic-vars` permits dynamic-variable commands in an included manifest.
Without it, command declarations there declare nothing, and `-v` names those
skipped. Leaf declarations need no permission. See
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
| `url`    | [template string](variables.md#templates) |  one of  | An `http://`, `https://`, or [`file://`](repoformat.md#file-urls) URL.       |
| `release` | string or table | one of | A [forge release](#release-sources) to take the file from.     |
| `sha256` | [template string](variables.md#templates) |    no    | 64 hexadecimal digits: the digest the fetched bytes must have.  |
| `executable` | boolean | no  | Whether the file lands executable. Defaults to `false`.         |
| `decompress` | boolean | no  | Whether the download is a compressed stream holding the file, as for [`fetch-file`](actions/fetch-file.md#fetch-file). Defaults to `false`. |

The materialization is the file itself, at `remotes/<id>`, so a
[repository path](repoformat.md#sources-and-destinations) names it whole, as `@pathogen` or
`{ remote = "pathogen" }`:

```toml
[[actions]]
type = "symlink"
source = "@pathogen"
dest = "~/.vim/autoload/pathogen.vim"
```

A path under a file remote, or a `source-dir` naming one, is a load error. It is
fetched by the [shared transfer](repoformat.md#the-transfer-both-fetching-actions-share), with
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
| `url`          | [template string](variables.md#templates) |  one of  | An `http://`, `https://`, or [`file://`](repoformat.md#file-urls) URL.              |
| `release`      | string or table | one of | A [forge release](#release-sources) to take the archive from.          |
| `sha256`       | [template string](variables.md#templates) |    no    | 64 hexadecimal digits: the digest the fetched archive must have.       |
| `archive-root` | string |    no    | A prefix every entry is written without, or `*` for the archive's single top-level directory. |
| `include`      | glob or list | no | Entries to unpack, by their path once the root is stripped; absent, every entry. See [entry filters](repoformat.md#entry-filters). |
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
| `repo`      | [template string](variables.md#templates) | yes | `OWNER/REPO`, as below. |
| `forge`     | string | no | A [`[forges]`](#forges) key. Defaults to `github`. |
| `tag`       | [template string](variables.md#templates) | no | One exact tag. Absent, the forge's latest release: not a draft or a prerelease. |
| `asset`     | [template string](variables.md#templates) | no | The asset's name, or a glob over names in [entry-filter syntax](repoformat.md#entry-filters) without `/`. Absent, [chosen for this host](#selecting-an-asset-for-the-host). |
| `libc`      | [template string](variables.md#templates) | no | `auto`, `gnu`, or `musl`: the C library of the Linux build chosen for this host. Defaults to `auto`. Not with `asset`. |
| `glibc-min` | [template string](variables.md#templates) | no | The least glibc version the release's GNU build needs, such as `2.31`. Not with `asset`. |
| `verify`    | string | no | Only `digest` is supported. It applies by default. |
| `checksums` | [template string](variables.md#templates) | no | A checksum file in the same release, by name or glob. |

`OWNER/REPO` is an owner of ASCII letters, digits, and `-`; one `/`; and a
repository of those, `_`, and `.`, but not `.` or `..`. A scheme, a host, or a
`.git` suffix is refused. A literal is checked as the manifest loads, and a
templated one each time the remote resolves, so a variable can switch a remote
to a fork.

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
decompressed, extracted, or published. They must
agree with the digest the forge publishes, the `checksums` entry for the
asset's name, and `sha256`, and at least one of those must vouch for them.

#### Selecting an asset for the host

Without `asset`, batfiles chooses the asset by what its name says: its OS, its
architecture, its C library, and its format. Words in a name are read whole,
between characters that are not ASCII letters or digits, ignoring case, and
each has its aliases: `darwin`, `apple`, `osx`, and `mac` say macOS; `amd64`
and `x64` say `x86_64`; `arm64` says `aarch64`; `armv7` and `armhf` say `arm`;
`i686` and `386` say `x86`; and `universal` says every macOS architecture. The
names are those of [`facts.os` and `facts.arch`](environment.md#host-facts),
with these qualifications. A name saying `android` is an Android build, even when its
target triple also says `linux`, as `aarch64-linux-android` does. And byte
order tells PowerPC builds apart: `ppc64le` and `powerpc64le` fit only a
little-endian `powerpc64` host, and `ppc64` and `powerpc64` only a big-endian
one. The names `powerpc` and `ppc` mean 32-bit PowerPC. Batfiles recognizes
MIPS names such as `mips64el` and `mipsr6` as platform-specific but skips
them because it cannot verify byte order and ABI compatibility.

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
   architecture, one that says neither does not fit. Otherwise a portable
   file can fit. Batfiles cannot tell from the name alone whether an archive
   contains source code. For example, an archive remote can select the source
   distribution `jq-1.8.2.tar.gz` when the platform builds are bare binaries
   excluded by the format filter.
4. **C library.** On Linux, `libc` decides among what fits, as below.
5. **Best fit.** The asset whose name says the most that matches the host
   wins: an OS, an architecture (`universal` counts for less), the C library
   chosen, and on Windows `msvc`. Among those, the preferred format wins: for
   an archive, `.tar.gz`, then `.tar.xz`, `.tar.zst`, `.tar.bz2`, `.tar`, and
   `.zip`, but `.zip` first on Windows; for a compressed file, `.gz`, then
   `.xz`, `.zst`, and `.bz2`; for a file on Windows, an `.exe` first.

Anything still tied fails, listing the tied assets, and so does a release where
nothing fits, listing every asset. If the name gives too little information
or uses an unfamiliar platform label, check the publisher's build list and
set `asset` in the release table to bypass host inference. Use an exact name
such as `asset = "jq-linux-amd64"` or a glob matching exactly one asset.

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

A saved result is fresh in the [release cache](state.md#releasestoml-release-cache)
for a day, the default [`cache`](variables.md#dynamic-variables) of a dynamic variable,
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
materialization and cache entry in place. Apply commands use the
materializations already present.

A dry run resolves releases and caches the answer, including before the first
install. If it proposes a different payload and the previous entry for the
same inputs still matches the installed node and its stamp under the current
declaration, the preview keeps that entry and its original timestamp. The next
`sync` asks the forge again and can keep the installed asset offline. A change
to the verification policy or other installation settings that requires a
fresh install prevents that reuse.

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

The bytes must match every claim under its algorithm, their count must equal
the size the forge lists, and at least one claim must remain; without one,
nothing is fetched. A configured digest check always applies. It fails if
the digest is malformed or uses an unsupported algorithm. The forge's digest
is optional evidence. If it is missing or lacks a supported algorithm,
another claim must vouch for the bytes. A malformed value for a supported
algorithm, such as `sha256:` followed by anything but 64 hexadecimal digits,
fails even when every other claim matches. The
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
[resolved](variables.md#templates) values, so a changed URL refetches. Digests compare
case-insensitively; a single pattern and a one-element list compare
equally, but pattern order matters. [Replacement](safety.md#replacing-a-materialization)
is staged and verified; a failed fetch leaves the old materialization and stamp
in place and fails the run. [`sync --refresh-remotes`](commands/sync.md#sync) forces
refetching when a declaration is unchanged.

A [release source](#release-sources) is first [resolved](#resolving-a-release),
from the release cache or its forge, and its stamp holds the source in place of
a URL: the forge and its API base, the repository, `tag`, `asset` or `libc` and
`glibc-min`, `checksums`, and `verify`, as they
resolved, beside the remote's other fields; and the payload by the IDs its forge
assigned. A materialization is current when both match, so a cached resolution
keeps it with the forge unreachable, and a different payload ID refetches even
under the same name and tag. To install, the asset's bytes are fetched by its
ID and [verified](#verifying-a-release-asset) as they are staged, the
`checksums` file first if one is set, and only then decompressed or extracted.
The stamp then records what verified them: their size and digests, each
check's evidence, including the checksum file's asset and the line and record
for the asset in it, and whether the release is immutable. It never records
a URL the bytes were requested from, a redirect, or a credential. The
[state reference](state.md#materialization-stamps) gives the stamp's schema.

A failed transfer or check names the asset, its release, and the request or
check that failed, and leaves the earlier materialization and stamp in place;
the next `sync` tries again. Actions that follow the remote run only once the
new content is published and stamped. If the stamp cannot be written, the new
content is in place without one, and `sync` refuses it as below until it is
moved aside; see [recovering a materialization](state.md#recovering-an-unstamped-materialization).

An unclaimed node, including a clone left under an ID now declared as a file
or archive, must be moved aside or removed before retrying. A Git
materialization removes any obsolete stamp beside it.

Materialization failure, including a failed [template](variables.md#templates), stops the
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

A remote's [condition](variables.md#conditions) decides whether it may be materialized or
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
| `GET /repos/OWNER/REPO/releases/ID/assets?per_page=100` | Each asset's `id`, `name`, `size`, and `digest` and `state` if present; the next page from `Link: <URL>; rel="next"`, under `api` |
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

Keep tokens out of `origin`, `api`, and the rest of the manifest.
[Manifest diagnostics](repoformat.md#reading-the-manifest) can quote a
rejected URL in full.

With `credentials = "git"`, batfiles asks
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
