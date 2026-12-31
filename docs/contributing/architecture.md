# Batfiles architecture

Implementation design: the rules the code is written to, how the workspace is
organized, and what its tests look like. User-visible behavior is specified by
the documents listed in [the index](../README.md); where a rule here concerns
something a user can observe, it links to the document that owns it rather than
restating it.

## Rules

**1. No code without a caller.** Do not commit unused scaffolding or suppress
`dead_code` with `allow` or `expect`. Add code with the behavior that uses it;
clippy denies unused items, and `tests/hygiene.rs` rejects any mention of
`dead_code` under `src/`, `crates/`, and `tests/`. Neither notices a `pub` item
of a library package that no other package calls, so review has to.

**2. Build complete behavior.** A behavior change includes its callers,
documentation, and a CLI test driving it through the binary.

**3. Refactor when there are real callers.** Later work may reshape earlier
work. Wait for three instances before extracting shared behavior, unless a
current correctness requirement warrants it.

**4. Comments describe use and contracts.** Document inputs, outputs, side
effects, errors, and invariants a caller needs. Keep short inline notes for
non-obvious implementation constraints. Put design rationale and rejected
alternatives in commit messages. Do not retain development history in source
comments or documentation.

**5. Keep errors concrete.** Start with the crate error enum and derive its
messages with `thiserror`. Variants carry facts, with prose in `#[error]`;
subprocess diagnostics may carry captured output. Section a growing enum first.
Introduce a subsystem error when callers match it or three or more failures
share subsystem-specific vocabulary. Put it beside that subsystem. Keep
cross-cutting read and write failures shared. Use hand-written `Display` only
where rendering requires it.

**6. Shell out to Git.** Use the user's executable, configuration, credentials,
and SSH agent. Keep Git's subprocess launch and environment handling in
`source/git/process.rs`, including `git credential fill`, which a forge's
requests in `source/forge.rs` ask for their token. The supported environment is
specified in [environment.md](../environment.md#variables-passed-on-to-git). The
only other subprocesses are the commands a manifest declares, built and stopped
in `subprocess.rs`: a dynamic variable's, captured in `vars/dynamic/command.rs`,
and a `run` action's, launched in `action/run.rs`; and in `commands/update.rs`
the `version` of a release `update` has downloaded and, on Windows, the hidden
PowerShell that removes the executable it set aside.

**7. Dry-run never simulates a filesystem.** Use the same action implementations
in both modes, with writes gated at helpers. See [Dry-run](#dry-run).

**8. Validate against real dotfiles.** Maintain the personal repository
acceptance and use the corporate composition as the acceptance for remote
inclusion. Both are [fixture repositories](#acceptance-repositories).

**9. Document implemented behavior.** Follow the ownership rules in
[AGENTS.md](../../AGENTS.md#documentation). Potential future work belongs in
[enhancements.md](enhancements.md) and does not bind implementation.

**10. Prefer CLI tests.** Use unit tests for tricky calculations, parsing,
validation, and safety invariants that need a direct test seam. Use ordinary
parameters, closures, fixtures, and temporary directories; add traits only for
useful polymorphism or a clearer practical test seam.

**11. Serve the configuration.** Installation locations required by a user's
configuration are requirements for batfiles to support.

**12. Honor every accepted option.** Add CLI options with their implementation.
Do not accept options that silently do nothing or promise unbuilt behavior.

**13. Preserve existing user content.** Apply the destination policy in
[safety.md](../safety.md). Settle an unmanaged node through
`filesystem/replace.rs`, which owns the conflict policy, backups, and putting a
node back; refuse one at a tool-owned destination. Cleanup removes only paths
created by the current operation.

**14. Centralize path resolution.** Anchor roots before storing symlink targets.
Resolve existing targets relative to their link's directory for classification.
Keep repository source resolution in `RunContext` and filesystem classification
in `filesystem/paths.rs`. Use the documented distinction between lexical path
construction and filesystem target resolution. Separate inspecting a node from
deciding whether to replace it: a caller that needs only what is at a path uses
`paths::symlink_metadata_if_present`, which never reads a symlink's target;
only a caller that may replace a symlink uses `Occupancy::at`.

**15. Install complete content.** Build seeds in staging and publish after
completion; a refresh builds and compares complete content before it sets
anything aside. A `template` or `edit-config` renders or edits and compares in
memory, and stages only after the conflict policy, and any prompt, has approved the replacement. Create
staging nodes privately and apply final permissions only when content is
complete. Cleanup must not be required for correctness after interruption. Git
clones use destination validation to reject incomplete checkouts on subsequent
runs. State documents use their own atomic replacement path; their replacement
policy differs from seeds.

## Source organization

- One Cargo workspace: the root package is `batfiles`, and `crates/` holds the
  others; see [Packages](#packages). Prefer a cohesive module inside `batfiles`
  to another package.
- Keep clap definitions in `cli`; orchestration may live with command behavior.
- Prefer direct calls and concrete types. Avoid speculative adapters, capability
  traits, placeholder modules, and duplicate boundary representations.
- On-disk and runtime types may be shared when their shape and invariants agree.
- Keep validated types near their users. A validated string generally needs only
  parsing, serialization support, and display. Add conversion traits as needed.
- Modules may access the filesystem or processes when they own the operation;
  register that ownership in `tests/hygiene.rs`.
- Put a new module in the directory for its layer. Keep the crate root for
  what every layer shares.
- `manifest/`, `vars/`, `source/`, and `filesystem/` import nothing from
  `run/`, `action/`, `commands/`, or `cli/`. What they need from a run is passed
  to them. The source-layer check in `tests/hygiene.rs` inspects imports and
  qualified paths in parsed Rust code. Inside macro bodies it checks explicit
  `crate::<layer>` paths as written, before macro expansion.

### Packages

| Package | Owns |
| --- | --- |
| `batfiles`, at the root | The binary, and everything the other package does not: file access, output, the manifest types under `src/manifest/`, and their validation. Its `Cargo.toml` holds the version the release scripts read. |
| `crates/batfiles-format` | Manifest text in TOML or the native format, the document either is read into, how the native format writes each record type, and the writers of a document as text in either format. Also the text of clone lists and `data.toml`, and the nesting guard for TOML that `toml_edit` parses. It takes text from its caller, touches no files, and prints nothing. |

`batfiles-format` reads the text of a leaf or included manifest into a
`Document`: its sections, records, and fields in the order they were written,
each with its typed value, its comments and blank lines, and its place in the
text. Both formats read into the same document: where they say the same thing,
only the comments and places differ. A document knows nothing of what batfiles
accepts, so it holds any manifest that parses, including one that validation
refuses. `[data]` also keeps its original text, and cannot be edited.
`data.toml` is read into a document too, in which every top-level key is data.
So is a clone list, whose entries are native records with no section header or
type.

A native record gives its required fields without their names, and what quotes
mean in a value depends on its field, so the native reader has to know each
record type. `records.rs` describes them: the fields that have a position, in
order, the attributes, and which are booleans, templates, or tables. A new field
or type goes there as well as in the manifest types, and a test beside those
types fails until the two agree. The reader applies the native format's quotes
and escapes, and hands on each template as TOML would hold it. It parses every
interpolation in the text for its end and its errors, but evaluates nothing.

`Document::write` writes a document as text in either format, for a width that it
wraps to where it can. `write/canonical.rs` first settles what does not depend on
syntax: one spelling for what has several, the order of a record's fields, and a
place for each comment. The writers then only lay the result out, taking
positions and quoting rules from `records.rs`. Text that is written, read, and
written again does not change. A document that validation refuses can still be
written in the format it was read from; a `WriteError` names the field that the
other format has no way to say, or that [nests
deeper](../variables.md#nesting-limit) than its reader allows.
`Document::says_the_same_as` compares two documents without their places and
comments, and `Document::comments` lists the comments for a comparison of their
own. A caller checks a rewrite with these, so `write/same.rs` reads both
documents as they are and names each pair of spellings that it takes as the same.
It must not use the canonical form, or a mistake there would pass the check.

`Manifest::parse` builds the manifest's types from a document through serde and
validates them. A refused value or a broken rule is reported by the
`FieldPath` of the fields it is about, which the document turns into places in
the text. `manifest/diagnostic.rs` turns those into a line, a column, and an
excerpt, and `Manifest::load_as` adds the file's path. `DataTable::parse` does
the same for `data.toml`, and `MachineData::load` adds its path. The other TOML
documents batfiles keeps on each machine stay with `filesystem/tomlfile.rs`.

`manifest/file.rs` finds a directory's manifest and tells its format from its
name, without reading it. A manifest keeps its format after it is read, because
messages use it: errors display in TOML's terms, and `manifest/wording.rs` says
them in the native format's where those differ. A hint names the file its reader
should edit, which for an included record is often the leaf's.

The TOML parsers' limits on brackets and on the parts of one key do not bound the
two together, so dotted keys within nested inline tables can overflow the stack.
`depth::guard` refuses such text before `toml_edit` parses it, in the document's
reader and in `edit-config`'s.

An enum that a table's `type` field selects derives `Deserialize` without
`#[serde(tag)]`, which would lose the paths of the fields inside it: the
document's reader takes the variant from that field. An enum of plain names is
read only from a string.

A separate package is justified when it owns one subject that needs nothing from
`batfiles`, and the compiler should hold it to that: a package cannot import from
one that depends on it, where a module can. Size, tidiness, and possible reuse
are not reasons. A new package is unpublished, goes under `crates/`, inherits the
root `Cargo.toml`'s `[workspace.package]` metadata and any dependency declared in
`[workspace.dependencies]`, and must also reach the image build in
`tests/docker/`. The tasks, the filesystem check,
and the `dead_code` check already cover every member there.

### Layout

These directories are under the root package's `src/`.

| Directory | Holds |
| --- | --- |
| `cli/` | Clap definitions. |
| `commands/` | Every command's entry point: it takes the parsed arguments and the `Session`, resolves roots, and takes the run lock if it writes state. `sync`, `clone`, and the apply commands then hand an `Invocation` to `run/`. |
| `run/` | The pipeline `sync`, `clone`'s bootstrap, and the apply commands share; see [Execution](#execution). |
| `action/` | Each action type's implementation, and dispatch. |
| `manifest/` | The manifest and its declarations: items, conditions, templates, structured data, repository paths, entry filters, clone lists, and `disabled.toml`. See [Expressions](#expressions). |
| `vars/` | Variable names, `vars.toml`, environment overrides, dynamic variables, `data.toml` and each scope's data in `vars/data.rs`, and the resolved `VarScope`. |
| `source/` | Downloads, archives, Git, and remote materialization: `source/remotes.rs` installs a file or archive remote from its URL or its verified release asset, and `source/remotes/releases.rs` resolves that release for it and records the resolution and its verification in the remote's stamp. `source/fetch.rs` holds the one HTTP client, for downloads and for `source/forge.rs`'s requests to a forge's release API. `source/digest.rs` holds the digest algorithms batfiles supports and the hashing a transfer does under them. `source/release/` resolves a release source and verifies its asset: `select.rs` chooses an asset by its name alone, `resolve.rs` asks the forge, `cache.rs` keeps accepted results in `releases.toml`, `checksums.rs` reads a publisher's checksum file, and `verify.rs` gathers what each check claims and verifies the transferred bytes against it. |
| `filesystem/` | Path inspection, the write helpers, `RunMode`, and state-document replacement. |

The crate root keeps `main.rs`, `app.rs` (parsing, and one dispatch call per
command), and the shared `env`, `error`, `facts`, `location`, `output`,
`release`, `subprocess`, and `version`.

### Vocabulary

Code names follow these terms beside the user-facing ones:

- **Action**: a configured operation, as a manifest declares it. The everyday
  word, since users write `[[actions]]` and run `apply-action`.
- **Declaration**: an entry as a manifest writes it, before any run: an action,
  a remote, or a bootstrap candidate. Validation errors name one
  (`DeclarationName`).
- **Record**: an action's representation in a run, and its execution
  bookkeeping (`RunRecord`, `IncludedRecord`, `TopLevelRecord`,
  `PlannedRecord`).
- **Item**: only what actions and groups share (`ItemId`, `ItemAddress`).
  `ItemKind` says which of the two a name refers to, and displays as the word
  output uses for it. `ItemId` also keys `[remotes]`, whose IDs follow the same
  syntax; a remote is not an item.
- **Node**: whatever filesystem entry occupies a path, as
  [safety.md](../safety.md#path-resolution) defines it. A manifest entry is never
  a node.
- **Contributor**: the manifest a record came from, the leaf's or an
  inclusion's, which decides how its names are qualified.
- **Disposition**: what a run does with one record or clone-list entry: not
  requested, excluded, allowed, or allowed in part — an inclusion or a list
  opened only because the target names something inside it.
- **Subject**: what selection decides a record or an entry on: its addresses and
  its gate.

### Expressions

Every expression is evaluated by `simple-expressions` against the `Bindings` in
`manifest/condition.rs`, which hold a scope's variables and data and the host's
namespaces, and with that module's truthiness and numeric coercions. What differs
is the source an expression comes from and what its value may be:

| Module | Evaluates |
| --- | --- |
| `manifest/condition.rs` | A condition or case guard, to a boolean. |
| `manifest/template.rs` | An inline template string in a field, to text. |
| `manifest/template/file.rs` | A template file's body, with its blocks and loops, to text. |
| `manifest/template/typed.rs` | One expression, to a `DataValue` that keeps its types. |

The `template` action renders a template file, and `edit-config` evaluates typed
expressions and inline templates. A template file is held to 256
nested blocks, and each render to 100,000 loop iterations and 16 MiB of text. An
interpolation is rendered whole before its size is checked, so the last limit
bounds the output, not what one interpolation allocates. A byte-order mark is
set aside before parsing and put back after, so a directive on the first line
still stands alone.

- **Variables read.** The variables an inline source names, which order
  evaluation, come from its text: every branch counts. A template file's are not
  listed: its body is rendered once its scope is complete. What an evaluation
  actually read is recorded apart, by `Bindings::reads`. `data` is in neither.
- **Permission to read `env`.** The three template modules take an `EnvAccess`
  and refuse at the lookup, so a skipped branch needs no permission and a lookup
  through another value still does.
- **Errors.** They give a file's path, line, and column, or a position in the
  field, without the library's source snippet. A parser's message may quote what
  the author wrote where the error is, such as a literal, a name, or a directive.
  An evaluation error never shows a value read from a variable, the environment,
  or data, a computed key, or rendered text.
- **Data.** `manifest/data.rs` accepts and holds values, and `vars/data.rs`
  layers them by whole top-level key. An expression gets the library's own lists
  and dictionaries, so its methods and loops work on them; only `data` itself is
  a batfiles object, which is what lets `data.models` name a key.

### Editing structured files

`action/edit_config/` never serializes a file it has parsed. A format's module
(`json.rs`, `toml.rs`, `yaml.rs`) uses a parser for structure and byte ranges
only, and turns the text into the `Node` tree `document.rs` defines, refusing
what the format forbids but the parser accepts. Changes become byte-range
replacements and insertions against the original text. `Document::with` then
parses the result again and compares the two trees: the assigned paths must hold
their values and every other node must be the same, or the edit is refused. A value that parsers of a format read differently is `Opaque`:
it equals no assigned value, and only itself when an edit is verified.

`EditError` carries positions, declared paths, and fixed text. Never put a
parser's message in it, since those quote the file.

### Execution

`sync`, `clone`'s bootstrap, and the apply commands share one pipeline, which
`run/` holds:

| Module | Owns |
| --- | --- |
| `run/mod.rs` | The pipeline's entry points for `sync` and the apply commands, phase order, clone-list preparation, and the execution loop. |
| `run/bootstrap.rs` | Bootstrap adoption of `disabled.toml` for `clone` and `sync --bootstrap`. |
| `run/context.rs` | `RunContext`: run settings, roots, and repository source and destination resolution. |
| `run/record.rs` | The run's list: each record's identity, heading, and disposition, and each inclusion's ownership of the records it contributed, with their scope. |
| `run/assemble.rs` | Expansion and selection in one pass, and each opened inclusion's scope. |
| `run/compose.rs` | What an opened inclusion contributes: its filters' verdicts, dropped nested inclusions, and the warnings composing it gives. |
| `run/clone_list.rs` | A clone list read for one run, with each entry decided against the selection. |
| `run/history.rs` | `runs.toml`: reading it, the run's generation, recording changes and successes in memory, and saving them once. |
| `run/inclusion.rs` | An inclusion's identity, whether this machine opens it, and reading its manifest from a materialization. |
| `run/selection.rs` | Targets and exclusions, decided on a record's or a clone-list entry's addresses and condition. |
| `run/triggers.rs` | Whether an action's trigger fires, comparing an `after` action's last success with its targets' last changes. |
| `vars/dynamic/` | Capturing dynamic variables by running their commands, and their cache. |
| `vars/cases.rs` | A variable chosen by case: its guards in order, then only the chosen case's payload. |
| `action/` | Dispatch of prepared install records. Each reports whether it changed something and whether it succeeded, separately, which `run/triggers.rs` records. |

A run proceeds in this order:

1. Load the leaf manifest, capture host inputs, and build the leaf's scope,
   which fails on a cycle before anything is evaluated, then works out every
   variable in force — running the leaf's dynamic variables — and save what was
   captured.
2. For `clone` and `sync --bootstrap`, [adopt](../state.md#bootstrap-adoption)
   the bootstrap policy, which writes `disabled.toml` before it is read, or
   under `--dry-run` hands the run the lists it would have written.
3. Capture the selection, decide remote conditions, build the `RunContext`, and
   read `runs.toml`.
4. For `sync` and `clone`, [materialize](../remotes.md#materialization) remotes,
   recording each that changes. Apply commands use the trees already present.
   A release lookup returns the candidate and, for a new forge answer, a
   pending cache update. `source/remotes.rs` accepts it after confirming an
   unchanged installation, writing the new stamp, or checking the
   [preview rules](../remotes.md#resolving-a-release). Dropping an update
   leaves the cache untouched. `Releases` saves accepted updates once at the
   end of materialization, even if a later remote failed.
5. Assemble and select, opening only reached, admitted
   [inclusions](../actions/include-remote.md#include-remote) and building each
   opened inclusion's scope as it opens, which works out its variables,
   including the remote's dynamic variables the leaf allows. Captures are saved
   after assembly, whether or not it failed.
6. [Prepare](../cmdline.md#clone-list-preparation) every selected clone list,
   and every list the target reaches into for one entry, deciding each entry.
   Then warn about unmatched skips, and fail an apply command whose target
   names nothing, before any action writes.
7. Walk the list once in declaration order: report exclusions and dispatch
   admitted records, deciding each action's trigger first and recording
   each change and success. An admitted inclusion prints its heading and then
   walks the records it contributed, reading their repository paths from its
   remote's materialization, and records their changes as its own too.
8. Save `runs.toml` if the run recorded anything, after step 7 or after any
   failure from step 4 on.

Steps 1, 2, 4, and 5 can write before assembly or preparation fails, and step 8
then saves what step 4 recorded. Preparation
precedes every action's writes, not every write in the command. Only
dispatched records count as applied work; an inclusion never reaches the
dispatcher. The user-visible rules are specified in
[selection by command](../cmdline.md#selection-by-command) and
[execution failures](../cmdline.md#execution-failures). Dry runs follow the same
pipeline; see [Dry-run](#dry-run).

## Budgets

Guidelines for review, not hard limits:

- A validated string newtype and its error: about 40 lines.
- A module doc comment: about five lines.
- A change: reviewable in one sitting.

## Test environments

Use temporary roots, local bare Git repositories, and loopback HTTP servers.
Tests must not contact external services. Use reserved example domains where a
host is named but must never be contacted. Fixture Git commands must use an
isolated environment and configuration; production Git behavior is tested
through the binary with explicit test inputs.

Keep `tests/cli/` as one test target. Group tests by behavior and shared support
by responsibility. Keep realistic fixture repositories separate when they need
different environments. Snapshot whole trees for dry-run assertions and also
check direct evidence of work, such as HTTP request counts or `FETCH_HEAD`.

The release scripts under `dist/` are tested by the `tests/dist/` target, which
runs them with `sh` against stand-in binaries and `file://` or loopback release
trees, and on Windows runs the PowerShell installer and stub with `pwsh` over
loopback HTTP. Building real binaries and publishing them are left to the
release workflow. Where a stand-in must be a real executable, as on Windows, the
tests compile one from `tests/common/` once per run, and it reads the version it
plays from a trailer appended to its own file.

HTTPS fixtures are loopback servers whose certificates a fresh private CA
issues for `localhost`. On Linux the HTTPS tests trust that CA through
`SSL_CERT_FILE`. Trusting it through the platform's own store, with no such
override, changes the machine: on Linux that happens in the
[pristine machine](#the-pristine-machine), and on macOS and Windows in one test
that is ignored by default. `task test:trust-store` runs it, and CI runs that on
its disposable Windows runner. macOS asks someone at the machine to approve the
change, which a hosted runner cannot, so that run is by hand on a disposable
Mac. Do not run it elsewhere.

The unit tests of a forge's credentialed requests, in `source/forge.rs`, change
nothing either: they serve a self-signed certificate to a client that trusts it
alone, and give Git a fake credential helper through `-c` settings.

Gate platform-specific execution tests together where practical; a test that
needs symlink actions or a Unix shell is Unix-only. CI runs `task ci` on Linux
and `task test` on macOS and on Windows, so the test suite, including the
installers' tests, also runs against BSD tools, macOS's shell, and Windows
itself. The pinned toolchain and [Taskfile](../../Taskfile.yml) own toolchain setup
and checks.

### Acceptance repositories

Every manifest in `tests/fixtures` has a twin of the same name in
`tests/fixtures-native`, in the native format. Tests check that both load as the
same manifest, so change the two together. They, and every manifest in the
documentation, are also checked to mean the same once written in either format.

Two fixture repositories stand in for real dotfiles under rule 8. The personal
one, `tests/fixtures/leaf`, holds symlinks, seeded copies, and a tree with files
no action names. The work one is that repository composed with
`tests/fixtures/corporate`, a repository reachable only from a corporate
network, which remote inclusion assembles under `sync`.

### The pristine machine

What only a whole machine can answer belongs in `tests/docker/`, which
`task test:docker` builds and runs and `task ci` includes. The tests under
`tests/cli/` pin all five roots at a temporary directory, so the container is
where batfiles decides for itself: a real `$HOME`, XDG defaults, and no state of
any kind. Keep it to acceptance -- end-to-end scenarios over the fixture
repositories above, with the container-only additions to a manifest in an
overlay beside the Dockerfile. Each scenario runs in a fresh container of the
same image: `scenario.sh` sets a machine up with the hosted installer's `clone`
one-liner, and `stub-scenario.sh` with a plain `git clone` and the
[leaf stub](../installer.md#leaf-stub) the leaf fixture carries.
`tls-scenario.sh`, run as root, needs no repository: it fetches from an
`openssl s_server` whose certificate a fresh private CA issued, before and after
trusting that CA with `update-ca-trust`.

The machine starts with no batfiles. The image assembles its binary into a
release tree under `/srv/releases` with `dist/assemble.sh`, named as the
[hosted installer](../installer.md#hosted-installer) asks for it on that
architecture, and each scenario gets batfiles from there, the one-liner's under
`dash`. The binary is a Linux one whatever the machine running the test is: a
Linux host hands over the one `task build` produced, and a host that builds
something a container cannot execute has the image build batfiles itself,
against the pinned toolchain. Because the task is part of `task ci`, a host with
no working container runtime reports that it did not run rather than failing.

## Documentation checks

The Markdown book and its link check run under `task docs:check`, part of
`task ci`, through `dist/docs.sh` and the pinned mdBook and lychee. The
`tests/dist` suite exercises the checks' failure cases with small fixtures. The
CLI documentation tests read TOML examples directly from the guides, failing
when a guide's examples are added or removed, and run them through the binary
on isolated roots. The Pages assembler's tests use generated page fixtures, not
a real book; they cover complete publication, invalid links, project prefixes,
the 404 page, and preserving the release installers. See
[the publishing contract](distribution.md#the-site) and
[authoring](authoring.md#building-and-previewing).

## Dry-run

Every action inspects the real filesystem and performs or reports its work.
Keep `RunMode` checks at write helpers, after the inspection needed to report
intent. The builders that fill a staging node are never invoked in dry-run mode;
Git is never launched. A `template` is rendered, and an `edit-config` edit built
and verified, before `filesystem/install.rs` reads the mode, so both modes make
the same comparison.
Actions must not implement an alternate dry-run path or simulate earlier writes.

The user-visible contract, including source validation, shared destinations,
per-child output, and reporting limits, is owned by
[cmdline.md](../cmdline.md#dry-run-behavior). Batfiles bookkeeping runs in both
modes: the state documents `filesystem/tomlfile.rs` rewrites, except `runs.toml`, which
`run/history.rs` leaves alone in a dry run, and the
dynamic-variable commands `vars/dynamic/command.rs` runs and the release
resolutions `source/release/cache.rs` records, which never consult `RunMode` because the
plan itself depends on their values.

### Filesystem ownership checks

`FILESYSTEM_OWNERS` in `tests/hygiene.rs` is the sole module inventory. Each
entry records one role: read-only inspection, a mode reader, content production
downstream of a mode reader, or bookkeeping.

The test checks recognized filesystem/process import spellings under `src/` and
`crates/` against that list and checks that listed files exist. It does not
parse Rust, prove that an owner is read-only, or verify call paths and mode
gating. Those properties need code review and behavioral tests. Keep the scanner
small.

## Variables

Variables feed conditions and templates. The leaf's four sources resolve into
one flat scope, in which a name resolves the same way whatever declared it. The representation is not prescribed; the
seam below is. Each opened inclusion derives its own scope from that one, adding
its `vars` overrides and the included remote's `[vars]`; the scope is held
beside the records the inclusion contributed and decides every condition on
them and resolves their templates. A derived scope keeps an `Rc` of the run's
scope and evaluates only the names its two added layers win. Every other name
is inherited: lookup, listings, and dynamic state read the run's memo entry, so
a leaf value keeps its value or failure and is never evaluated again. Conditions, templates, and precedence are
specified in [variables.md](../variables.md#conditions) and
[environment.md](../environment.md#variable-precedence).

A manifest's layer holds its templates and its dynamic declarations, both
unevaluated. A scope is primed before its constructor returns it, so execution
only reads settled values. Priming orders the declarations in force by what
their text names: each winning template's `references()` give its
dependencies, and a dynamic declaration's are the union over its field
templates, `vars.<name>` and `vars['<name>']` by the name, `env` and `facts`
none, and any other root itself. Parsing refuses any other read of `vars`, so
the list is complete. A loop-based depth-first search over the names in order,
visiting dependencies in order, gives the evaluation order as its post-order,
or a cycle as the search's path, before anything is evaluated. Priming then
loads the cache if a dynamic declaration wins, so a malformed cache fails the
command before anything is captured, and evaluates each declaration in that
order into the scope's memo. One that a higher layer overrides is never
evaluated, so it never captures. Static values, evaluated inclusion overrides,
and inherited names have no dependencies, so a derived scope's cycle lies among
its remote's declarations alone, and the cache is loaded there only if one of
those is dynamic.

Lookup only reads the memo: every name a value reads was evaluated before it,
and after priming every declared name is in it. Nothing nests on the native
stack, however long a chain, and an expression's own depth costs none either,
so the command runs on the platform's main thread. The memo sits in a
`RefCell`, since the `vars` namespace closure owns an `Rc` of the scope; it is
borrowed only between evaluations.

A case declaration is evaluated in the scope that primes it, like a template.
Its dependencies are the union over every guard's and every payload's names,
chosen or not, so its place in the order never depends on what a guard
decides. Priming loads the cache for it if any case can capture. Selecting
evaluates guards in order with one `Bindings` each, as any condition is
evaluated, and stops at the first that holds or fails; only the chosen payload
is then evaluated, reading `env` as the declaring layer may: a template as a
template is, or a command through the same `DynamicDeclaration` path a
standalone declaration takes. Every case of one variable shares the variable's cache key, so one
case's entry never serves another unless their resolutions are equal. A remote's
command case it may not run is kept in the layer, for its dependencies, and
gives no value if chosen. The memo entry records the chosen case for listings.

A dynamic declaration resolves in the scope that primes it: each field template
evaluates there, with the declaring layer's `env` access and its own
`Bindings`, in field order, with no resolver borrow held. The first failure
leaves the declaration with no value and no capture. Otherwise the resolved
fields form its `Provenance`, and only then does the resolver run. One
`DynamicVarResolver` per command owns the cache, and memoizes each result by
key and then by `Provenance` and `Limits`, the effective `cache` duration and
`command-timeout`, so equal resolutions in different scopes capture once. The limits
only differ between cases of one variable, which share a key. A cache entry records only the `Provenance` fingerprint, never the
resolved fields. Scopes hold it by `Rc`, since layers are built before the scopes that
prime them; it owns its settings, including a cloned `Reporter`, outside its one
`RefCell` of mutable state. Neither the resolver's `RefCell` nor a scope's is
held borrowed across a call that can read a variable; a capture runs with the
resolver borrowed, since it reads none. The cache holds every entry in memory
and drops all but the eight newest per key only as it is written.

`Bindings` records each variable read through it, by bare name or through
`vars`, as it is read. Each memo entry keeps its evaluation's record; a dynamic
declaration's is the union of its fields' records, and each field's own record
names what its failure reason lists. `vars eval
--no-refresh` evaluates against its own `Bindings` and follows the memo's
records from that one, visiting each name once, and warns for each uncaptured
dynamic variable it reaches. A record is followed in the scope that made it, so
an inherited entry's reads are the run's names, not the inclusion's.

## Centralized decisions

Keep each of these in one place, without building future abstractions:

1. Effective variable values and their origins are produced by one function.
2. Run settings are carried by `RunContext`; write helpers consult the mode.
3. Execution captures selection once, prepares selected clone lists, and
   walks the run's list once, visiting each inclusion's records at its
   position.
4. Repository source paths use one resolver, which takes the tree a record came
   from.
5. The manifest owns declaration order; `run` assembles the run's list from
   it, opening every inclusion it reaches. Each opened inclusion owns the
   records it contributed; inclusion is one level deep, so they are never
   inclusions themselves. Assembly and selection are one pass, and both finish
   before clone-list preparation. The assembled list is not a simulation and
   never becomes one: it is the same records, read from more than one file. See
   [Dry-run](#dry-run).
6. Whether an inclusion is opened, and the reading of its manifest, belong to
   `run/inclusion.rs`, which assembly calls, admission first. It takes the
   anchored repository path rather than a `RunContext`. Composing what an
   inclusion contributes belongs to `run/compose.rs` alone.
