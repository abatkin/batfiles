# Potential enhancements

This document tracks potential future enhancements and follow-up work. These
ideas are unscheduled, do not specify current behavior, and do not block use of
the implemented features.

## Extraction budgets

Bound archive extraction and compressed-file expansion by counting actual
uncompressed bytes and archive entries, rather than trusting metadata. Stop
while staging so that exceeding a budget leaves the destination unchanged.
Choose default limits and decide whether explicit overrides are needed. Account
for entry inventories held in memory as well as content written to disk; no
fixed budget prevents every resource-exhaustion case. Current protections are
specified in [archive safety](../safety.md#archive-extraction).

## Continue after independent failures

Allow local actions to proceed after network failures or other independent
errors. Define which errors permit continuation, avoid repeated diagnostics for
one failed parent, and specify final status and partial-success output.
Currently, `sync` materializes admitted remotes before installing local actions,
so an unavailable remote can stop unrelated work. Disabling an inclusion does
not disable its remote's materialization; the remote's own condition controls it.
Destination conflicts already continue under `--no-overwrite`; see the current
[execution failure policy](../cmdline.md#execution-failures).

## Replacing only what the user was asked about

Check that a destination is still what its [conflict](../safety.md#conflicts-and-backups)
question described before setting it aside. `template` and `edit-config` do for
a regular file. Other actions replace whatever is there by then, so answering
`o` about a file can delete a directory that took its place while the question
waited. One check where a conflict is carried out could cover every action.
Decide whether the same type is enough or it must be the same node.

## Fully qualified Windows host name

Consider exposing the DNS-qualified Windows host name. The current
[`facts.hostname`](../environment.md#host-facts) uses `gethostname`,
whose Windows implementation requests `ComputerNamePhysicalDnsHostname` and
drops the DNS suffix. Calling `GetComputerNameExW` with
`ComputerNameDnsFullyQualified` would require a Windows API dependency and an
unsafe FFI boundary, plus validation on a suitably configured Windows machine.
Weigh a second fact against changing the existing one: manifests comparing the
short name would otherwise break.

## Owner-only dynamic cache on Windows

The [dynamic-variable cache](../state.md#dynamic-varstoml-dynamic-variable-cache)
is owner-only on Unix but gets its directory's default access on Windows, so a
captured credential in a cache directory that other accounts can read is
readable by them. Giving the replacement a protected DACL that grants only the
current user, set before anything is written, needs a Windows API dependency
and an unsafe FFI boundary. CI's Windows test job can check the resulting ACL.

## Git command-local overrides

Review support for `GIT_CONFIG_COUNT` values such as one-off proxy or header
settings. The current [Git environment policy](../environment.md#variables-passed-on-to-git)
clears these values. Any change must preserve destination isolation and update
that policy.

## Templates in more fields

[Templates](../variables.md#templates) cover destinations, fetch and clone
sources, refs, digests, release sources, `[vars]` values, and inclusion overrides. Candidates
for more:

- Clone-list fields: an entry's repository, `ref`, and `dest-name`. Entries are
  read during preparation, so failures and scope need defining there.
- Repository-path `source` and `source-dir`. These are checked against declared
  remotes at load, which a templated remote reference would defer.

## Membership in a managed list

An [`edit-config`](../actions/edit-config.md#assignments) assignment replaces a
whole list. An `operation` on the assignment could instead make its value a
member of the list the file has: `"present"` wherever it is, `"first"`, or
`"last"`, keeping the relative order of every other item and changing nothing
when repeated. Decide what a value the list already repeats means, whether one
path may take several operations and in what order they apply, and what a
`missing` trigger means for a list that exists. Editing one item would also need
each format to add and move items as it does keys.

## Resolve action fields during preparation

An action's [template fields](../variables.md#template-fields) are evaluated
when it is dispatched, so a broken field template fails its record after
earlier actions have written. Every variable is settled when its scope is
built, so the fields could be resolved during preparation instead, failing
before any action writes. The fields of an action with a
[trigger](../triggers.md#triggers), evaluated only when that fires, need deciding.

## Per-inclusion variable listings

Consider whether `vars list` should show a section for each inclusion's scope.
The [current listing](../commands/vars.md#vars-list) shows the leaf repository's flat set;
action commands report inclusion values at `-vv`. A listing with inclusion
sections would need to read every inclusion this machine would open, which it
does not do today.

## Editor support for the manifest

Highlight [`batfiles.conf`](../format.md) in editors. Its syntax is its own, so
an editor treats the file as plain text or as some other `.conf` format. A
TextMate grammar would serve VS Code and the editors that read its grammars;
Vim and Tree-sitter each need their own. Decide which to maintain and where they
live. The published documentation's own manifest examples could use one too.

## Declaring a minimum Batfiles version

Let a repository say which Batfiles it needs, possibly in `batfiles.conf`, so
that an older binary asks for an [update](../commands/update.md) rather than
reporting syntax or a field that it does not know. Decide how a binary finds the
declaration in a manifest that it cannot otherwise read, what an included remote
may require, and whether the [stubs](../installer.md#leaf-stub) install a newer
release when the one they find is too old.

## Versioned documentation

Consider separate documentation editions if users need to stay on multiple
supported releases. The [current site](distribution.md#the-pages-workflow)
publishes one book from main. Versioned editions would need a policy for
corrections, stable URLs, search scope, and retaining old editions without
publishing stale installer entry points.

## A stateless "once" for `run` actions

A `creates=<path>` field on a [`run` action](../actions/run.md#run) that
skips the command while the path exists, as a "once" that needs no `id` or
`runs.toml` entry and that deleting the path resets.

## Forcing triggered actions to run again

A `sync` option that waives every action's trigger for one run, as
`apply-action` waives one. Today a re-run takes `apply-action` per action, or
renaming its `id`.

## Stopping a timed-out command's descendants

A timed-out `run` action or dynamic variable kills only the process batfiles
started. Killing its process group, or job object on Windows, would also stop
what it started in the background.

## Prereleases and matching releases

A [release source](../remotes.md#release-sources) follows either the forge's
latest release, which is never a draft or a prerelease, or one exact `tag`.
Following the newest prerelease, or the newest release whose tag matches a
pattern such as `v1.*`, would list the repository's releases
(`GET /repos/OWNER/REPO/releases`, paged) and choose among them, rather than
asking for `releases/latest`. The selector would join the release cache's
inputs, and the stamp would record it as it records `tag`.

## More checksum formats and digest algorithms

A release source's [`checksums`](../remotes.md#verifying-a-release-asset)
file is read only in GNU `sha256sum` format, and only SHA-256 is checked. BSD
tagged records (`SHA256 (name) = <hex>`), `./name` entries, GNU's escaped
names, and files of SHA-512 or other digests are refused or not read. Each
would add a format or an algorithm to the allowlist, with the algorithm taken
from the format or a configured field, and tests of its records.

## Resolving a release again when its asset is gone

A release remote reuses a cached resolution for a day. When the asset it names
is deleted in that time, for example because the publisher replaced a broken
upload again, the download fails until the entry expires or
`sync --refresh-remotes` is run. A `404` for the payload or checksum file of a
cached resolution could resolve the release once more and retry.

## Reporting a forge token's outcome to Git

A forge's requests ask `git credential fill` for a token and never tell Git how
it fared. Git itself follows a request with `git credential approve`, or with
`reject` when the server refuses it, so a helper that caches can keep a token
that worked and forget one that was refused. Doing the same would let a stale
token in a helper stop failing every release request until the user removes it.

## Refetching a seed when its URL changes

A `fetch-file` or `fetch-archive` seed whose `source` is a template keeps what
it first installed until `--refresh-content`, or until its
[trigger](../triggers.md#triggers) next has it checked, even after the URL
resolves differently. An opt-in field could reinstall it when its resolved URL changes,
as a file or archive remote does.

## Checking macOS's trust store in CI

CI checks that a privately trusted CA is accepted with no batfiles setting on
Linux, in the pristine-machine container, and on Windows, with
`task test:trust-store`. Nothing checks it on macOS, nor any HTTPS fetch there:
a hosted macOS runner cannot trust the test CA, because macOS asks someone to
approve the change in a dialog even under `sudo`, and the macOS 15 runner refuses
the authorization-database change that once skipped it. A self-hosted Mac whose
management profile allows trust changes could run that task on every change.
Until then, it runs by hand on a disposable Mac, with someone to approve the
dialog.

## Choosing a release asset for another platform

[Host selection](../remotes.md#selecting-an-asset-for-the-host) reads
`facts.os` and `facts.arch` and offers no override, so a Mac on Apple silicon
cannot choose an `x86_64` build to run under Rosetta, and a project's own word
for a platform that the alias tables lack needs an `asset` pattern. Optional
`os` and `arch` fields beside `libc`, or extra aliases, would cover both; any
override must join the release cache's fingerprint.

## Ordering versions in expressions

Let conditions order versions, so that a condition can test whether
[`facts.glibc`](../environment.md#the-c-library) is older than a release needs.
Expressions compare strings lexically today, which puts `2.9` after `2.31`.
Decide between a function in
[Simple Expressions](https://github.com/abatkin/expressions-rs), which has
upstream lead time and serves every version a template reads, and one Batfiles
binds itself. Define how it treats suffixes such as `2.39.9000` and values that
are not versions, including the empty string.

## Checking a GNU binary's glibc requirement

Before installing a GNU libc build that Batfiles downloaded or unpacked, read
the highest `GLIBC_2.x` symbol version its ELF dynamic section needs and compare
it with [`facts.glibc`](../environment.md#the-c-library), refusing the build or
falling back to a musl one instead of installing a program that fails to start.
Publishers rarely state the floor, so this is often the only way to learn it.
It needs an ELF reader, applies only to binaries Batfiles installs, and has to
decide what to do when the host's version is unknown. macOS minimum versions
(`LC_BUILD_VERSION`) are the same problem, and rarer.
