# Writing documentation

Batfiles documentation serves two reading paths: guides for completing a task,
and references for looking up the full behavior. Both are ordinary Markdown
kept with the code. [AGENTS.md](../../AGENTS.md#documentation) assigns each rule
to one owning reference.

## Guides

Write for someone who knows what they want to accomplish but does not yet know
batfiles' vocabulary. Start with the outcome, then provide:

1. Prerequisites, including platform limitations.
2. A small, complete example.
3. Commands to run and the result to expect.
4. Caveats that affect the user's decision at this step.
5. Links to the exact reference sections for further detail.

Use one task per page. Introduce terms such as *seed*, *remote*, and *inclusion*
where an example needs them, and define new terms in the [glossary](../glossary.md). Prefer a useful default over presenting every
possible option. Guides summarize and demonstrate; the linked reference owns
the complete rules, including exceptions and precedence.

Keep consequential behavior beside the relevant instruction: replacement and
backup behavior, Windows symlink limitations, dry-run's dynamic commands and
bookkeeping, and the distinction between disabling and uninstalling. Do not
hide these in expandable sections. Longer explanations belong in the reference.

## References

Lead command pages with their complete syntax and purpose, then options, behavior,
and related rules. Keep shared policies in their owner and link to them from
individual entries.

An action's page, and a remote type's section in [remotes](../remotes.md), has
these parts in order:

1. **Description.** A sentence or two on what it does.
2. **Syntax.** One `text` block holding the record as it is written, such as
   `[<id>:] copy <source> <dest> [trigger=<trigger>]`. Name the values without a
   key as the schema and its errors do, so `<dest-dir>` is not `<dest>`. Include
   every parameter but the shared ones, and indent lines that continue it.
3. **Parameters.** A table of `Parameter`, `How to write it`, and `Description`,
   in the order of the syntax. Write a value without a key as `1st value` or
   `2nd value`, with its schema name in the first column, as in
   ``Source (`source`), required``. Write any other as its key with the `=`. Mark
   what is required in the first column. Say what kind of value it takes and its
   default in the last.
4. **Example.** A whole manifest that declares whatever it refers to, such as the
   remote an action names.
5. **Behavior**, or links to the references that own it.

Parameters that every action or every remote takes are in the one table that
[actions](../repoformat.md#actions) or [remotes](../remotes.md#remotes) has. A page
links to it instead of repeating them. Tests compare each syntax block and table
with the record descriptions in `batfiles-format`, and load each example.

Detailed guarantees are useful even when most readers rarely need them. Move
them to the appropriate reference rather than deleting them to shorten a guide.
Implementation design belongs in [architecture](architecture.md); release
operator procedures belong in [release management](../../dist/README.md).

## Coverage

Use this inventory when reorganizing material. Account for every section of a
moved document, including examples and edge cases, and update its owner in
[AGENTS.md](../../AGENTS.md#documentation) in the same change.

| Material | Reader's question | Reference |
| --- | --- | --- |
| Commands, selection, output, dry-run, failure handling | What does this invocation do? | [Shared command rules](../cmdline.md), [command pages](../commands/sync.md) |
| Manifest syntax, quoting, interpolation, layout | How do I write it? | [The `batfiles.conf` format](../format.md) |
| Manifest schema, actions, clone lists | How do I declare it? | [Manifest and actions](../repoformat.md), [action pages](../actions/copy.md) |
| Remotes, releases, forges | How do I bring external content into the repository? | [Remotes and forges](../remotes.md) |
| Variables, conditions, expressions, templates | How do I vary a manifest by machine? | [Variables, conditions and templates](../variables.md) |
| Locations, environment, precedence, dynamic execution | Where does this value come from? | [Environment](../environment.md) |
| Conflicts, seeds, permissions, archives, Git updates | What happens to my existing content? | [Safety](../safety.md) |
| Persistent choices, caches, locks, atomic writes | What is stored on this machine? | [State](../state.md) |
| Installers, checkout stubs, release trees, hosting | How is batfiles installed and delivered? | [Installation](../installer.md), [distribution](distribution.md) |

## Links and examples

Use relative Markdown links between documentation pages and link to a specific
heading when it answers the question. After a move, update every inbound link
instead of leaving a pointer heading behind, and do not maintain a second copy
of the moved rules.

Use fenced code blocks with a language, such as `sh`, `powershell`, `toml`, or
`text`. Mark a whole `batfiles.conf` as `conf`, section headers included. A test
loads every such block on its own, as a leaf's manifest, and requires the
[layout](../format.md#layout) `fmt` gives it, so declare the remotes, forges, and
actions it refers to. Use `text` for syntax, part of a manifest, and a clone list,
and `toml` for machine-local files and TOML that an action edits. Shell examples intended for copying omit prompt characters. Show
expected output separately, and explain quiet success where appropriate.
Use reserved example domains for illustrative network sources. Executable
examples and tests use isolated homes, state, and local repositories or servers;
they must not touch the reader's real dotfiles or require external services.

Documentation on `main` describes that revision as released: leave out version
requirements, unreleased notices, and migration notes.
Do not describe ideas from [enhancements](enhancements.md) as supported behavior.

## Building and previewing

The documentation tasks need Linux or macOS. Each first runs
`task docs:install`, which downloads the mdBook and lychee releases pinned in
`dist/docs-tools`, verifies their SHA-256 digests, and installs them under
`target/docs-tools`. Tools already installed at the pinned versions are kept,
so only the first run, or one after a pin changes, needs the network. Neither
tool is a dependency of the batfiles binary.

- `task docs:build` writes HTML to `target/docs` without fetching a release.
- `task docs:serve` serves a local preview with live reload.
- `task docs:check` builds and checks local HTML links and repository Markdown
  links, including heading fragments. Links to this repository's files on
  GitHub's `main` are checked against the working tree. External sites are not
  contacted.

To change a pin, update every line for that tool in `dist/docs-tools` with the
new version and each release archive's digest, as the GitHub release lists it.

[book.toml](../../book.toml) configures rendering; [SUMMARY.md](../SUMMARY.md) orders
published pages. Add a new user page to that navigation. The tutorial,
`getting-started.md`, sits beside the index rather than in `guides/` so the
landing page and deployment verification have a short, stable URL for it. Contributor documents
live in `docs/contributing/` and stay outside the book; links to them from
published pages use their GitHub URLs. This also applies to source files and
fixtures outside `docs/`. Ordinary relative
`.md` links between published pages work both on GitHub and in the HTML output.
Put sample links that are not meant to resolve in code blocks or inline code;
the link check skips those.

`SITE_URL` selects the deployment prefix, including its trailing slash, for
example `task docs:check SITE_URL=/batfiles/docs/`. Previewing uses `/`.
[theme/docs.css](../../theme/docs.css) holds the book's style adjustments.
The full check is part of `task ci`.
[Distribution](distribution.md#the-site) owns complete-site assembly and publishing.
Generated HTML is never committed. The generator's configuration refuses
missing chapter files instead of creating placeholders.
