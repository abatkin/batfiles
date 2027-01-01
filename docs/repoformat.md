# Manifest and actions

Manifest syntax and action fields. Start with the [README example](https://github.com/abatkin/batfiles/blob/main/README.md#example).

[Layout](#repository-layout) · [Syntax](#manifest-syntax) · [Schema](#top-level-schema) · [Names](#names-and-ids) ·
[Paths](#sources-and-destinations) · [Filters](#entry-filters) ·
[Actions](#actions) · [Clone lists](#the-clone-list-format) ·
[Bootstrap defaults](#default-disabled-bootstrap-entries)

## Repository layout

A repository is an ordinary file tree with a manifest, `batfiles.conf`, at its
root. [`init`](commands/init.md#init) creates one. Other files matter only when
an action references them. Batfiles owns generated `remotes/`; add it to
`.gitignore`.

The **leaf repository** is selected by [location precedence](environment.md#location-selection).
A remote's manifest is optional until an [`include-remote`](actions/include-remote.md#include-remote)
asks to read it. See [how batfiles handles an included manifest's own remotes](actions/include-remote.md#an-included-manifests-own-remotes).

## Manifest syntax

A manifest is a list of sections, and each section a list of records:

```conf
[remotes]
core: git https://git.example.com/me/core.git ref=main

[vars]
work: false

# Installed in this order.
[actions]
zshrc:  symlink shell/zshrc ~/.zshrc group=shell
-       copy seed/gitconfig ~/.gitconfig
theme:  fetch-file https://downloads.example.com/editor/theme.toml ~/.config/editor/theme.toml
  trigger.every=24h
```

```text
[<id>:] [<type>] [<value> ...] [<key>=<value> ...] [# <comment>]
```

- A section starts with its name in brackets, and is written once. The order of
  the sections means nothing. The records of `[actions]` run in their order.
- A record starts at the left margin, and an indented line continues it. Extra
  spaces and blank lines mean nothing.
- The ID is the first word and ends with a colon and a space. A record of
  `[remotes]`, `[forges]`, or `[vars]` needs one. An action may have `-` in its
  place, which only aligns the columns.
- A [variable](variables.md#variables) and a [forge](remotes.md#forges) have no type.
- The values without a key are the fields that the record's reference lists as
  required, in that order. They come before every field with a key.
- Other fields are written `key=value`, in any order, with no space around the `=`
  and each at most once.
- A field with parts of its own is written one part at a time, as in
  `trigger.every=24h` or `env.PREFIX=/usr`.
- A list is written `[a, b]`, on one line or several. A field that takes one value
  or a list takes `a` and `[a]` alike.
- An [`edit-config`](actions/edit-config.md#assignments) action and a variable
  [chosen by case](variables.md#variables-chosen-by-case) end their first lines
  with `{` and hold one entry on each line up to a `}`.
- `[data]` holds [TOML](https://toml.io) up to the next section, headers such as
  `[data.models]` included.

### Quotes

- Text needs no quotes, whatever a field holds: `true`, `24h`, and `0600` are
  written as they are. It needs quotes if it has a space, a comma, or a quote
  character in it, outside of a `${...}`, or starts with a bracket, a brace, or
  `#`. The quotes go around all of a value, as in `when="facts.os == 'linux'"`.
- Text without quotes has no escapes: `C:\src\tools` keeps its backslashes.
- Double quotes take TOML's escapes, such as `\"` and `\\`. Single quotes take
  none and keep their contents exactly.
- `${...}` is an [expression](variables.md#templates) in the fields that are
  template strings, quoted or not, but not in single quotes. In any other field, a
  `${` outside single quotes fails: write `'${name}'` or `$${name}` for the text
  `${name}`.
- A `#` at the start of a word begins a comment. Inside a word it is text, so
  `https://example.com/a.git#part` keeps `#part`.

[`fmt`](commands/fmt.md#fmt) writes a manifest in one layout, with its columns
aligned. No other command changes a manifest.

## Reading the manifest

Every document is read and validated in full before its contents are used,
including before its dynamic commands run. An included manifest is read only
when its inclusion opens, after the leaf's variables have resolved.

- Missing or unreadable manifests fail the command. Missing [state files](state.md)
  are instead empty documents.
- Malformed syntax, unknown record fields, invalid value shapes, and cross-record
  violations such as duplicate IDs are load errors, and the file is left
  untouched. Action diagnostics use one-based positions in the manifest;
  default-disabled candidates are named by kind and address, such as
  ``default-disabled group `gui` ``.
- A load error names the file, line, and column: those of the field or list item that is wrong, or of the
  record that lacks a required field. For fields that conflict, or an ID or key
  used twice, they are those of the later one in the file, and the error adds
  the line and column of the first. For a repeated key, the first is left out if
  another syntax error makes it uncertain. Lines and columns count from 1, and
  columns count characters.
- A load error also quotes the line it points to, values included.
- Diagnostics may quote any part of a manifest, including URLs, commands, literal
  environment values, and comments. Keep secrets out of the manifest. For private
  forge releases, use `credentials=git` and store the token in a Git
  credential helper, as [Forges](remotes.md#forges) shows. Batfiles never prints
  the token it retrieves.
- An empty manifest is valid. Commands that do not read the repository are
  unaffected by its manifest.

## Top-level schema

All six sections are optional. There is no format-version field.

```text
[remotes]             # <ID>: git | file | archive ...
[forges]              # <ID>: <origin> <api> ...
[actions]             # [<ID>:] <action type> ...
[vars]                # <variable name>: <value>, a command, or cases
[data]                # TOML: any value but dates, times, NaN, and infinities
[default-disabled]    # leaf bootstrap policy: action <address> | group <address>
```

Records are closed. Only documented fields and variants are accepted. `[data]`
is the exception: its keys are any TOML keys, nested up to a
[limit](variables.md#nesting-limit).
Choose the keys in `[remotes]`, `[forges]` and `[vars]` according to the
[name and ID rules](#names-and-ids).

See [remotes](remotes.md#remotes) and [forges](remotes.md#forges) for external
content, and [variables](variables.md#variables), [data](variables.md#data),
[conditions](variables.md#conditions) and [templates](variables.md#templates) for machine-specific values and choices.

## Names and IDs

| Kind | Syntax | Constraints |
| --- | --- | --- |
| Action ID, group, remote ID, forge ID | `[A-Za-z0-9][A-Za-z0-9_-]*` | No whitespace, dots, or commas |
| Variable name | `[A-Za-z_][A-Za-z0-9_]*` | Cannot be `facts`, `env`, `vars`, `data`, `true`, or `false` |

Action IDs must be unique within a repository; a duplicate error names both
records. Remote IDs must also be distinct ignoring case on every platform,
because they name materialization paths. Group, action, and remote names occupy
separate namespaces.

Variable names are case-sensitive. `_hidden` is a variable name but not an ID;
`9front` and `oh-my-zsh` are IDs but not variable names. Dots join IDs into
[addresses](cmdline.md#addresses).

## Sources and destinations

A **repository path** identifies content within the declaring repository or a
declared remote. `symlink`, `copy`, `template`, and `git-clone-list` use one as
`source`; `symlink-dir` and `copy-dir` use one as `source-dir`. Fetching actions
and `git-clone` have their own source syntax.

```text
files/zshrc          # declaring repository
@core/files/zshrc    # declared remote
@pathogen            # the whole of a remote
```

- A remote reference must name a remote in the same manifest. Undeclared
  references fail at load time; absent materializations fail at execution.
- A file remote is named whole, as `@pathogen`.
  A path within it or a `source-dir` naming it is invalid.
- Tree paths must be nonempty, relative, and remain strictly inside the tree.
  `.` and `..` are allowed only within that constraint. `.`, `./`, `shell/..`,
  and a tree remote with no path are invalid.
- A path within a tree may not be `~` or start with `~/`; the usual cause is a
  swapped source and destination. Elsewhere `~` is ordinary text, as in `~foo`
  and `files/~/foo`.
- Use `/` separators. Anchored paths and drive prefixes are rejected according
  to the host's path syntax. Symlinks within a repository may point outside it.
- An initial `@` is reserved with no escape, including after `@core/`. Elsewhere
  it is ordinary text, as in `files/@work/zshrc`.

Diagnostics identify the source tree. Sources are checked when an action runs,
including dry runs. A final broken symlink counts as present for linking; copies
and templates must read its target. `source-dir` must resolve to a directory.
Clone-list sources are read during
[preparation](cmdline.md#clone-list-preparation).

`dest` and `dest-dir` are [template strings](variables.md#templates) whose resolved values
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

```text
include=*rc
exclude=[private, **/*.bak]
```

A pattern with a comma, or that starts with `[` or `{`, needs [quotes](#quotes),
as does one with a `[` inside a list.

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
Exclusion wins. `include=[]` selects nothing. Unselected, nonexcluded
directories are created only when needed to hold selected descendants.
For example, including `bin` and excluding `bin/secret` installs the rest of
`bin`; including `scripts/lib` creates `scripts` holding only `lib`.

Empty patterns, leading `/`, empty/`.`/`..` segments (including a trailing `/`),
and malformed globs are load errors. Patterns matching nothing are not errors;
`-v` names the pattern and tree.

## Actions

[symlink](actions/symlink.md#symlink) · [symlink-dir](actions/symlink-dir.md#symlink-dir) · [create-dir](actions/create-dir.md#create-dir) ·
[copy](actions/copy.md#copy) · [copy-dir](actions/copy-dir.md#copy-dir) · [template](actions/template.md#template) · [edit-config](actions/edit-config.md#edit-config) · [fetch-file](actions/fetch-file.md#fetch-file) ·
[fetch-archive](actions/fetch-archive.md#fetch-archive) · [git-clone](actions/git-clone.md#git-clone) ·
[git-clone-list](actions/git-clone-list.md#git-clone-list) · [include-remote](actions/include-remote.md#include-remote) ·
[run](actions/run.md#run)

`[actions]` is an ordered list. Each entry is a closed record selected by its
type, the first word after any ID.

| Field   | Type               | Required | Description                                                            |
|---------|--------------------|:--------:|------------------------------------------------------------------------|
| `type`  | action-type string |   yes    | Selects the action variant. `symlink`, `symlink-dir`, `create-dir`, `copy`, `copy-dir`, `template`, `edit-config`, `fetch-file`, `fetch-archive`, `git-clone`, `git-clone-list`, `include-remote`, and `run` are the ones that exist. |
| `id`    | `ID`               |    no    | Makes the action addressable.                                          |
| `group` | `ID`               |    no    | Places the action in one group. See [groups](#groups).                 |
| `when`  | condition          |    no    | Runs the action only where the condition is true. See [conditions](variables.md#conditions). |
| `unless`| condition          |    no    | Runs it only where the condition is false. At most one of the two.     |

Each variant accepts only its documented fields. A field belonging to another
variant is an error when the manifest is read: for example, `symlink` takes
`source`, while `symlink-dir` takes `source-dir`. Only `symlink-dir` and
`copy-dir` accept `dot-prefix`, which adds a leading `.` to each installed name.

`symlink` and `copy` install one file or directory at one destination.
`symlink-dir` and `copy-dir` install each direct child into a destination
directory. `template` renders one text file, and `edit-config` assigns values
inside one.
Choose the type explicitly; it is not inferred from the source's
filesystem type. To download and unpack an archive, use
[`fetch-archive`](actions/fetch-archive.md#fetch-archive); [`fetch-file`](actions/fetch-file.md#fetch-file) installs the
downloaded bytes as one file.

[`include-remote`](actions/include-remote.md#include-remote) and [`run`](actions/run.md#run) install
nothing of their own. An inclusion names a [remote](remotes.md#remotes) and takes what that
repository's manifest declares, at its position in this list; a `run` action
runs a command, as often as its trigger says.

`run`, `copy`, `copy-dir`, `template`, `edit-config`, `fetch-file`, and
`fetch-archive` share a `trigger` field, which says when the action does its work; see [triggers](triggers.md#triggers).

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

## The clone list format

A `git-clone-list` source is a text file with one entry per repository, written
like a manifest's [records](#manifest-syntax) but with no section or type:

```text
# vim plugins
https://github.com/tpope/vim-fugitive.git

# zsh plugins
prompt: https://github.com/romkatv/powerlevel10k.git
  dest-name=p10k
  ref=master
-       https://github.com/company/internal-zsh-tools.git when=work
```

If the action that reads this list has the ID `plugins`, the address
`plugins.prompt` selects the second entry, which clones into `p10k`.

```text
[<id>: | -] <repository> [<key>=<value> ...] [# <comment>]
```

An entry starts at the left margin, and an indented line continues the entry
above it. Extra spaces and blank lines mean nothing.

The optional ID is the first word and ends with a colon, as in
`prompt: https://example.com/pkg.git`. A space follows the colon, or a line break
with the repository on an indented line. Without either, the colon is part of the
repository and the entry has no ID, so `git@example.com:pkg.git` needs no quotes
and `prompt:https://example.com/pkg.git` is all one repository. An ID follows the
[ID rules](#names-and-ids), permits
[individual selection](cmdline.md#addresses), and appears in diagnostics as
`id=prompt, plugins.txt line 5`. Other entries are named by file and line alone,
the line being the one the entry starts on. IDs are never derived from directory
names: `ack.vim` is a valid directory name but not an ID.

The `-` is optional and only aligns the columns. Removing it and moving the
repository to the left margin gives exactly the same entry. With the spaces left
in place, the line would continue the entry above.

The repository is required and is passed to Git as its text says. The attributes
after it are optional, in any order:

| Attribute | Type | Description |
| --- | --- | --- |
| `ref` | string | Branch, tag, or commit; follows [ref rules](actions/git-clone.md#ref-following-one-branch-tag-or-commit) |
| `dest-name` | string | Explicit clone directory name |
| `when` / `unless` | condition | Entry gate; at most one |

An attribute has no space around its `=`. Unknown, repeated, and empty
attributes fail, and so does a second value without a key. A NUL character fails
in a repository, `ref`, or `dest-name`.

Conditions use the enclosing action's scope and the shared
[condition rules](variables.md#conditions). See [preparation](cmdline.md#clone-list-preparation)
for evaluation timing.

### Quotes in a clone list

The [manifest's rules](#quotes) apply. Batfiles evaluates nothing in a repository,
`ref`, or `dest-name`, so an unescaped `${` outside single quotes fails there.

### What a clone is called

Without `dest-name`, use everything after the repository's last `/` or `:`,
removing a trailing `.git`. This derivation is textual, independent of URL kind.

Derived or explicit names must be one directory component: nonempty, not `.`,
`..`, or `.git`, and containing no `/`, `\`, or `:`. An invalid derived name
asks for an explicit `dest-name`.

Destination names must be unique ignoring case on every platform; entry IDs
must also be unique. Duplicate errors name both lines. One repository under two
distinct destination names is valid, and destination spelling is preserved.
The first error stops list loading. It names the list, line, and column, and quotes
the line, as [manifest errors](#reading-the-manifest) do.

## Default-disabled bootstrap entries

`[default-disabled]` proposes initial disables for a fresh machine:

```conf
[default-disabled]
action p10k
action corp.zshrc
action gui-app unless="facts.os == 'macos'"
group  gui
```

| Field | Type | Required | Description |
| --- | --- | :---: | --- |
| `id` | address | yes | The action or clone-list entry, or the group, to disable |
| `when` / `unless` | condition | no | Offer the candidate only when its gate passes; at most one |

Each record is a candidate: `action` or `group`, and then its address. Actions and
groups may be written in any order. Records are closed and [address syntax](cmdline.md#addresses) is validated, but
names are never resolved. Candidates may name included content or actions a
later repository revision introduces. The same address may appear more than
once, such as with a different condition per operating system.

Only the leaf's candidates are considered, by
[`clone` or `sync --bootstrap`](commands/clone.md#what-the-bootstrap-decides).
[Bootstrap adoption](state.md#bootstrap-adoption) defines eligibility and
persistence; [precedence](environment.md#bootstrap-adoption-precedence) defines
overrides. Conditions are always parsed at manifest load, and evaluated only
when candidates are offered during bootstrap. Other commands ignore the section.
