# `fetch-archive`

Downloads one archive and unpacks it at a destination where nothing is, or keeps
it current there.

```text
[<id>:] fetch-archive <source> <dest> [sha256=<digest>] [archive-root=<prefix>]
  [include=<glob>] [exclude=<glob>] [executable=<glob>] [trigger=<trigger>]
```

| Parameter | How to write it | Description |
| --- | --- | --- |
| Source (`source`), required | 1st value | An `http://`, `https://`, or [`file://`](../repoformat.md#file-urls) URL, not a repository path. A [template](../variables.md#templates). |
| Destination (`dest`), required | 2nd value | Where the unpacked directory goes, exactly. A [template](../variables.md#templates); `~` is the home. |
| SHA-256 | `sha256=` | The digest the fetched archive must have: 64 hexadecimal digits. A [template](../variables.md#templates). |
| Archive root | `archive-root=` | A prefix every entry is written without, spelled as an entry path is, or `*` for the archive's single top-level directory. |
| Include | `include=` | A glob or list: the entries to unpack, by their path once the root is stripped. Without it, every entry. See [entry filters](../repoformat.md#entry-filters). |
| Exclude | `exclude=` | A glob or list: the entries not to unpack. |
| Executable | `executable=` | A glob or list: the files to make executable, by their path once the root is stripped. |
| Trigger | `trigger=` | When the destination is checked; see [triggers](../triggers.md#triggers). Defaults to `missing`, which seeds only a vacant one. |

Any action also takes an ID, a group, and a condition: see
[common action fields](../repoformat.md#actions).

```conf
[actions]
fzf: fetch-archive https://example.com/fzf-0.65.2.tar.gz ~/.local/fzf archive-root=*
```

The shared [transfer](../repoformat.md#the-transfer-both-fetching-actions-share) supplies the
archive. The [seed policy](../safety.md#seeds-do-not-replace-and-so-do-not-refuse)
installs one whole directory: an occupied `dest`, including one an earlier
`create-dir` made, causes no request unless it is
[refreshed](../safety.md#refreshing-seeds), by option or by a
[trigger](../triggers.md#what-a-due-file-action-does) that is due. Refresh
replaces the whole tree. Extraction follows [archive safety](../safety.md#archive-extraction),
[permissions](../safety.md#installed-permissions), and staged publication.

## Formats

Formats are detected from leading bytes:

| Format | Support |
| --- | --- |
| Tar | Plain, gzip, bzip2, xz, or zstd; concatenated compressed streams; V7, ustar, GNU, and pax |
| Zip | Stored, deflated, or bzip2 entries; no encryption or other compression methods |

Plain tar is recognized by its first header's checksum. A zstd stream must begin
with a data frame; one that begins with a skippable frame is not recognized. A
compressed stream is read to its end, so its trailing checksum is verified
before anything is installed. Zip must begin with an entry or an empty
central-directory ending; self-extracting prefixes are not supported.
Unsupported bodies fail with the detected format, such as 7-zip. Zip names use
UTF-8 when flagged or valid, otherwise code page 437; backslashes in names are
refused. Unix modes determine zip symlink and permission metadata.

## Selecting entries

`archive-root` strips a prefix. `*` requires a single top-level directory and
strips it; multiple roots fail naming them. An explicit prefix installs only
entries beneath it. A prefix with nothing beneath it fails. Prefixes follow
entry-path syntax: absolute paths and `..` are load errors.

Filters and `executable` match paths after root stripping:

```conf
[actions]
fetch-archive https://example.com/tool.tar.gz ~/.local/tool
  archive-root=*
  include=[bin, lib]
  exclude=**/*.md
  executable=[bin, lib/*.so]
```

Directories needed to hold selected entries retain their archive modes.
Selecting nothing, or selecting a hard link whose target is excluded, fails.
Filters do not relax archive safety. Unmatched patterns are reported at `-v`
only when extraction runs, never during a dry run.

`executable` adds owner, group, and other execute bits to matched files and
files beneath matched directories, regardless of archive modes. It does not
change directories, symlinks, or excluded files; hard links share their target's
mode. A pattern marking no file is reported at `-v`. It has no effect on Windows.
