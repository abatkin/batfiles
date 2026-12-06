# Release sources: the contract

This document fixes the manifest syntax and the internal contracts for file and
archive remotes that follow a forge release, the work tracked in
[#32](https://github.com/abatkin/batfiles/issues/32). It binds the steps that
build it:

| Step | Issue | Builds |
| --- | --- | --- |
| 2 | [#46](https://github.com/abatkin/batfiles/issues/46) | [Forges and credentials](#forges), [the transport](#transport) |
| 3 | [#47](https://github.com/abatkin/batfiles/issues/47) | [Resolution](#resolution), [identity](#identity), host selection |
| 4 | [#48](https://github.com/abatkin/batfiles/issues/48) | [Digest verification](#verification) |
| 5 | [#49](https://github.com/abatkin/batfiles/issues/49) | [Signed verification](#signed-releases) and signer state |
| 6 | [#50](https://github.com/abatkin/batfiles/issues/50) | Remote installation and the [stamp](#what-the-installer-records) |
| 7 | [#51](https://github.com/abatkin/batfiles/issues/51) | Migration away from `github-release` variables |

None of it is implemented behavior. Under
[architecture rules 1, 9, and 12](architecture.md#rules), each step adds its
types with their callers, accepts a manifest field only once the field works,
and moves the rules it implements into their owning reference, removing them
here. The step that implements the last of them removes this document.

## Terms

- **Forge**: a server whose release API is GitHub's REST release API, or a
  compatible one: github.com, a GitHub Enterprise Server, or another forge that
  implements the [operations](#resolution) used.
- **Origin**: the forge's repository HTTPS origin, the base its clone URLs
  start with, such as `https://github.com`. Credentials are looked up for it.
- **API base**: the URL every API path is appended to, path prefix included,
  such as `https://api.github.com` or `https://ghe.example.com/api/v3`.
- **Release source**: a file or archive remote's `release` declaration: a
  repository on a forge, which release to follow, which asset to take, and how
  to verify it.
- **Evidence**: a claim, from a stated source, about the bytes an asset must
  have.

## Manifest

A file or archive remote takes its bytes from exactly one of `url` and
`release`. Every other field of the remote keeps its meaning: `sha256`,
`executable`, `decompress`, `archive-root`, `include`, `exclude`, the
condition, and the stamp-driven [materialization](../repoformat.md#materialization).

### The shorthand

A string names a github.com repository. It follows the latest release, selects
the asset for this host automatically, and verifies its digest:

```toml
[remotes.fzf]
type = "archive"
release = "junegunn/fzf"
```

### The table

The table form names the repository the same way and adds options:

```toml
[remotes.fzf]
type = "archive"
release = { repo = "junegunn/fzf", asset = "fzf-*-linux_amd64.tar.gz" }
```

| Field | Type | Required | Default | Description |
| --- | --- | :---: | --- | --- |
| `repo` | template | yes | | `OWNER/REPO`, checked by the rule `github-release` uses. |
| `forge` | string | no | `github` | The name of a [forge](#forges). |
| `tag` | template | no | the latest release | One exact tag. Never empty. |
| `asset` | template | no | automatic | One asset name, or a glob over asset names. |
| `verify` | string | no | `digest` | `digest` or `packslip`; see [verification](#verification). |
| `checksums` | template | no | | A checksum asset in the same release, by name or glob. |
| `packslip` | table | no | | Bundle options; only with `verify = "packslip"`. |

- **`repo`** is a [template](../repoformat.md#templates), evaluated in the leaf's
  scope as `url` is, and checked with `ValueRule::GithubRepository` once
  resolved.
- **`tag` absent** follows the forge's designated latest release: not a draft,
  not a prerelease. A repository can hold a tag named `latest`, so the default
  has no spelling. A **templated `tag`**, such as `"v${fzf_version}"`, resolves
  to one exact tag and is checked as a Git ref is: never blank.
- **`asset` absent** selects automatically from this host's facts and the
  formats the remote can consume ([#47](https://github.com/abatkin/batfiles/issues/47)).
  **`asset` present** resolves to a name or a glob in the
  [entry-filter syntax](../repoformat.md#entry-filters) of one segment, with no
  `/`. It must match exactly one asset, or the remote fails, listing the
  candidates.
- **`checksums`** names a publisher's checksum file, such as
  `"fzf_*_checksums.txt"`, by the same rules as `asset`: exactly one asset in
  the release must match. Naming one requests the check.
- **`sha256`** on the remote, as today, is a manifest pin. With `release` it
  pins the selected asset, and it is always enforced.

`url` and `release` together, or neither, is a load error. So is a `packslip`
table without `verify = "packslip"`, or any field the table does not name. An
included manifest's `[forges]` is ignored, as its
[`[remotes]`](../actions/include-remote.md#an-included-manifests-own-remotes) is.

### Forges

`github` is built in:

| Field | `github` |
| --- | --- |
| `origin` | `https://github.com` |
| `api` | `https://api.github.com` |
| `credentials` | `git` |

Any other forge is declared in the leaf manifest's `[forges]` map, whose keys
follow the [ID syntax](../repoformat.md#names-and-ids). `github` is reserved.

```toml
[forges.corp]
origin = "https://ghe.example.com"
api = "https://ghe.example.com/api/v3"
credentials = "git"
```

| Field | Type | Required | Description |
| --- | --- | :---: | --- |
| `origin` | string | yes | The repository HTTPS origin, with an optional path prefix. |
| `api` | string | yes | The API base, path prefix included. |
| `credentials` | string | no | `git` or `none`. Defaults to `none`. |

`origin` and `api` are literal strings, checked when the manifest loads with
`ValueRule::ReleaseHost`: an `http://` or `https://` URL naming a host, an
optional port and path, and no credentials, query, or fragment. They are not
templates, because they decide where a credential is sent: that destination is
reviewed in the manifest and never chosen by a variable or the environment. A
forge with `credentials = "git"` must name `https://` for both. A forge no
remote names is not an error. A `forge` naming no declared forge is a load
error, as a repository path naming no declared remote is.

To reach github.com without ever asking Git for credentials, declare it under
another name:

```toml
[forges.anonymous]
origin = "https://github.com"
api = "https://api.github.com"
```

### Credentials

The manifest holds no secret. There is no token field, a URL field holding
credentials is refused, and no environment variable supplies a token.

`credentials = "git"` asks Git, through `git credential fill`, run
noninteractively by `source/git/process.rs`, with:

```text
protocol=https
host=<origin host[:port]>
path=<origin path prefix/>OWNER/REPO.git
```

That is what Git itself asks when cloning the repository from the origin, so
configured helpers, keychains, and `credential.useHttpPath` answer as they do
for a clone. Git's answer is used only for that remote's requests to the API
base's own origin (scheme, host, and port), never forwarded across a redirect to
another origin, and never stored, cached, or printed. When Git has no
credential, the requests go without one. `credentials = "none"` never runs Git.
[#46](https://github.com/abatkin/batfiles/issues/46) documents how the answer
becomes an `Authorization` header.

## Examples

### Public

The latest release, the asset chosen for this host, verified by the digest
github.com publishes:

```toml
[remotes.fzf]
type = "archive"
release = "junegunn/fzf"

[[actions]]
type = "symlink"
source = "@fzf/fzf"
dest = "~/.local/bin/fzf"
```

The same release with the asset named by a template, and the publisher's
checksum file required as well:

```toml
[remotes.fzf]
type = "archive"

[remotes.fzf.release]
repo = "junegunn/fzf"
asset = "fzf-*-linux_${{'x86_64': 'amd64', 'aarch64': 'arm64'}[facts.arch]}.tar.gz"
checksums = "fzf_*_checksums.txt"
```

### Private Enterprise

An exact tag of a private repository on GitHub Enterprise Server, with
credentials from Git's helpers for `https://ghe.example.com` and a manifest pin,
whose illustrative digest a new `deploy_version` would need updated with it:

```toml
[forges.corp]
origin = "https://ghe.example.com"
api = "https://ghe.example.com/api/v3"
credentials = "git"

[vars]
deploy_version = "2.4.1"

[remotes.deploy]
type = "file"
executable = true
sha256 = "22081ff92af408f11079f76879decb09a8120755b6564e09d52bf31c4bb05231"

[remotes.deploy.release]
forge = "corp"
repo = "platform/deploy"
tag = "v${deploy_version}"
asset = "deploy-linux-amd64"
```

`git credential fill` is asked for `host=ghe.example.com` and
`path=platform/deploy.git`. The token is sent to `https://ghe.example.com`,
the API base's origin, for the release metadata and the asset request, and not
to whatever storage origin the asset redirects to.

### Signed

A release whose [Packslip](https://packslip.dev/) bundle is verified before the
asset is chosen:

```toml
[remotes.hk]
type = "archive"
archive-root = "*"

[remotes.hk.release]
repo = "jdx/hk"
verify = "packslip"
packslip = { signer = "ps1_..." }
```

[Signed releases](#signed-releases) walks through this example.

## Internal contracts

The types below are the boundaries between steps. Names are the contract;
fields may grow. They live in a `source/release/` module, with the manifest
declarations in `manifest/`, under the [layer rule](architecture.md#source-organization).
Templates resolve through the existing `Resolver` and `ValueRule`s, as a
remote's `url` does.

### The declaration, resolved

```rust
/// A remote's release declaration with its templates resolved.
struct ReleaseSource {
    forge: Forge,
    repository: String,            // OWNER/REPO
    release: ReleaseSelector,
    asset: AssetSelector,
    policy: VerificationPolicy,
}

struct Forge {
    name: ItemId,                  // `github`, or a [forges] key
    origin: String,                // normalized: no trailing `/`
    api: String,                   // normalized: no trailing `/`
    credentials: CredentialPolicy, // Git | None
}

enum ReleaseSelector { Latest, Tag(String) }
enum AssetSelector { Host, Pattern(String) }

enum VerificationPolicy {
    Digest { checksums: Option<String>, pin: Option<Sha256> },
    Packslip { signer: Option<String>, bundle: String, project: String, pin: Option<Sha256> },
}
```

The `packslip` table's fields are `signer`, a `ps1_` fingerprint that replaces
first-use trust; `bundle`, the bundle's asset name, `packslip.sigstore.json` by
default; and `project`, `<origin host>/OWNER/REPO` by default. Their final
rules belong to [#49](https://github.com/abatkin/batfiles/issues/49).

### Identity

```rust
struct RepositoryIdentity { api: String, id: u64, full_name: String }
struct ReleaseIdentity   { repository: RepositoryIdentity, id: u64, tag: String }
struct AssetIdentity     { release: ReleaseIdentity, id: u64, name: String }
```

Every `id` is the number the forge assigns. Two identities are equal when the
API base and every `id` are equal; names and tags are carried for messages and
records and do not decide equality. The forge never reuses an `id`, so:

- An asset deleted and uploaded again under the same name, in the same release
  and tag, has a new identity.
- A repository renamed or transferred keeps its identity, while one deleted and
  re-created under the old name has a new one.
- The same bytes served from another forge or API base are another asset.

Two assets from one release, with one tag and one file name:

| | Before | After the publisher replaces the file |
| --- | --- | --- |
| API base | `https://api.github.com` | `https://api.github.com` |
| Repository | `13807606` `junegunn/fzf` | `13807606` `junegunn/fzf` |
| Release | `204881307` `v0.65.2` | `204881307` `v0.65.2` |
| Asset | `241120339` `fzf-0.65.2-linux_amd64.tar.gz` | `241998812` `fzf-0.65.2-linux_amd64.tar.gz` |
| Identity | A | B, distinct from A |

The numbers are illustrative. Comparing tags or URLs, which `github-release`
variables do today, sees no change. The [resolver](#resolution) returns B, the
stamp records A, and the installer treats the remote as changed: it fetches B,
verifies it under the remote's policy, and replaces the materialization only
if verification succeeds. Under `verify = "digest"`, B is checked against the
digest the forge publishes for B and against any pin, so a replacement that
breaks a pin fails and leaves A and its stamp in place.

### Locator

```rust
struct AssetLocator {
    api_url: String,     // <api>/repos/OWNER/REPO/releases/assets/<id>
    browser_url: String, // as the forge reports it, for messages
}
```

The asset is downloaded from `api_url` with `Accept: application/octet-stream`,
which works for public and private repositories alike. The forge usually
redirects to a short-lived signed URL on another origin. That URL is followed
without credentials and is never recorded, cached, or printed. A locator is
how to fetch an asset, not what the asset is: it is never compared to decide
whether a remote changed.

### Resolution

```rust
struct ResolvedAsset {
    asset: AssetIdentity,
    locator: AssetLocator,
    size: u64,
    forge_digest: Option<Sha256>, // the API's `digest` when it is `sha256:`
    immutable: bool,              // the release's `immutable`, false when absent
}
```

The resolver turns a `ReleaseSource` and the host's facts into one
`ResolvedAsset` or a failure that lists candidates. It uses only these forge
operations, which a compatible forge must implement:

| Operation | Request |
| --- | --- |
| Repository | `GET <api>/repos/OWNER/REPO` |
| Latest release | `GET <api>/repos/OWNER/REPO/releases/latest` |
| Release by tag | `GET <api>/repos/OWNER/REPO/releases/tags/TAG` |
| Release assets | `GET <api>/repos/OWNER/REPO/releases/RELEASE_ID/assets`, paged |
| Asset bytes | `GET <api>/repos/OWNER/REPO/releases/assets/ASSET_ID` |

[#47](https://github.com/abatkin/batfiles/issues/47) owns host selection,
paging, caching, freshness, offline reuse, rate limits, and forced refresh. Its
cache holds identities and evidence, never credentials or signed URLs.

### Verification

Evidence is a set of claims, each with its source:

```rust
struct Expected {
    name: String,
    size: Option<u64>,
    claims: Vec<Claim>,
}

struct Claim { sha256: Sha256, source: EvidenceSource }

enum EvidenceSource {
    ForgeDigest,                                          // the asset's `digest`
    ChecksumFile { asset: AssetIdentity, entry: String }, // a `checksums` entry
    ManifestPin,                                          // the remote's `sha256`
    Packslip { bundle: AssetIdentity, signer: String },   // a signed artifact
}
```

Policies decide which claims are required:

- **`digest`** needs at least one claim. A requested check, a `checksums`
  file or a pin, must produce its claim; a checksum file with no entry, or more
  than one, for the asset's name is a failure, not an absent claim. A forge
  digest is used when the forge supplies one.
- **`packslip`** needs a `Packslip` claim and the signed size and name, and
  uses every other claim present as well.

The bytes are hashed while staged, before decompression, extraction, or
publication. Every claim must equal the computed SHA-256, and a known size must
equal the byte count. Any disagreement, between claims or with the bytes, fails
and installs nothing.

```rust
struct Verified {
    asset: AssetIdentity,
    sha256: Sha256,             // computed from the staged bytes
    size: u64,
    evidence: Vec<EvidenceSource>,
    immutable: bool,
    signer: Option<String>,
}
```

Verification returns `Verified` to its caller and does nothing else; the
installer decides what to record. [#48](https://github.com/abatkin/batfiles/issues/48)
owns checksum-file parsing and the failure messages.

### Signed releases

Under `verify = "packslip"` the bundle, not the asset list, decides which
artifact is a candidate, and it is verified before any payload byte is
transferred. For the [signed example](#signed), with the illustrative tag
`v2.15.0`:

1. Resolve the release: the latest, `v2.15.0`, and the repository's identity,
   such as `922514152` `jdx/hk`.
2. Fetch `packslip.sigstore.json` from that release through the shared
   transport. A release with no bundle fails.
3. Verify the bundle offline for the expected project, `github.com/jdx/hk`;
   the expected signer, the `signer` pin or else the signer recorded for this
   forge and repository; and the expected release, a signed version that
   matches `v2.15.0`. A signer that differs from the recorded one fails until
   it is approved explicitly. Any failure stops here: no artifact has been
   chosen and no payload requested.
4. Select among the *signed* artifacts only, by host or by `asset`, restricted
   to the formats the remote consumes. An asset in the release that the bundle
   does not sign is never a candidate.
5. Match the selected artifact's signed name to exactly one release asset,
   giving its `AssetIdentity` and locator.
6. Build `Expected` from the signed artifact: its name, such as
   `hk-x86_64-unknown-linux-gnu.tar.gz`; its signed size; and a `Packslip`
   claim with its signed SHA-256. Add the forge digest and any pin as further
   claims.
7. Transfer the payload and verify it through the same path as `digest`: the
   computed SHA-256 against every claim and the byte count against the signed
   size.

[#49](https://github.com/abatkin/batfiles/issues/49) owns the signer state,
scoped to the forge's API base and repository identity, the approval command,
and the trust root.

### What the installer records

[#50](https://github.com/abatkin/batfiles/issues/50) extends the
[stamp](../repoformat.md#materialization) of a release-sourced remote, and
[state.md](../state.md) will document its spelling. It records:

- the declaration as resolved: forge name and API base, repository, release and
  asset selectors, policy, and the remote's other options, as stamps do today;
- the installed `AssetIdentity`;
- the `Verified` result's SHA-256, size, evidence sources, immutability, and
  signer.

A remote is unchanged when the resolved declaration matches and the resolver's
`AssetIdentity` equals the recorded one; otherwise it is refetched. Nothing is
recorded until the replacement is published, so a failed resolution, transfer,
or verification leaves the earlier materialization, stamp, and signer state as
they were. Release metadata requests are bookkeeping, made in dry runs as
`github-release` lookups are; asset and bundle bytes are never fetched in one.

### Transport

Every request, metadata, bundle, checksum file, or asset, goes through the one
HTTP client in `source/fetch.rs`, under the
[shared transfer's](../repoformat.md#the-transfer-both-fetching-actions-share)
TLS, proxy, redirect, and status rules. Errors name the remote, the repository,
and the request without credentials or signed URLs.

## Not in this contract

- Prerelease and tag-pattern following, and per-repository tag-to-version
  rules: see [prereleases and matching releases](enhancements.md#prereleases-and-matching-releases).
- Release sources for seeds (`fetch-file`, `fetch-archive`) and recipe
  registries.
- The C library facts selection uses, tracked in
  [#43](https://github.com/abatkin/batfiles/issues/43).
- Forges whose release API differs from GitHub's, such as GitLab.
