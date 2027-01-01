# `fetch-file`

Downloads one file to a destination where nothing is, or keeps it current there.

```text
[<id>:] fetch-file <source> <dest> [sha256=<digest>] [executable=true]
  [decompress=true] [trigger=<trigger>]
```

| Parameter | How to write it | Description |
| --- | --- | --- |
| Source (`source`), required | 1st value | An `http://`, `https://`, or [`file://`](../repoformat.md#file-urls) URL, not a repository path. A [template](../variables.md#templates). |
| Destination (`dest`), required | 2nd value | Where the file goes, exactly. A [template](../variables.md#templates); `~` is the home. |
| SHA-256 | `sha256=` | The digest the fetched bytes must have: 64 hexadecimal digits. A [template](../variables.md#templates). |
| Executable | `executable=` | `true` makes the file executable. Defaults to `false`. |
| Decompress | `decompress=` | `true` if the download is a gzip, bzip2, xz, or zstd stream holding the file. Defaults to `false`. |
| Trigger | `trigger=` | When the destination is checked; see [triggers](../triggers.md#triggers). Defaults to `missing`, which seeds only a vacant one. |

Any action also takes an ID, a group, and a condition: see
[common action fields](../repoformat.md#actions).

```conf
[actions]
pathogen: fetch-file https://raw.githubusercontent.com/tpope/vim-pathogen/master/autoload/pathogen.vim
  ~/.vim/autoload/pathogen.vim
```

The shared [transfer](../repoformat.md#the-transfer-both-fetching-actions-share),
[seed](../safety.md#seeds-do-not-replace-and-so-do-not-refuse),
[staging](../safety.md#staging-and-publication), and
[permission](../safety.md#installed-permissions) rules apply. An occupied
destination costs no transfer unless it is
[refreshed](../safety.md#refreshing-seeds), by option or by a
[trigger](../triggers.md#what-a-due-file-action-does) that is due. On Unix,
`executable` installs the file `0755` rather than `0644`.

Without `decompress`, downloaded bytes are installed unchanged, including any
archive. With it, gzip, bzip2, xz, or zstd compression is detected from the
leading bytes, as [`fetch-archive` detects it](fetch-archive.md#formats): a
zstd stream must begin with a data frame. Concatenated streams are read as one,
and the decompressed file is installed, as a release publishing `tool-linux.gz`
intends:

```conf
[actions]
fetch-file https://example.com/tool-linux.gz ~/.local/bin/tool decompress=true executable=true
```

Uncompressed data, a zip, or content that decompresses to a tar fails; use
`fetch-archive` for archives. `sha256` checks the downloaded bytes before
decompression.

With [templates](../variables.md#templates), one record can fetch each
machine's build:

```conf
[actions]
fetch-file https://example.com/releases/tool-${facts.os}-${facts.arch}.gz ~/.local/bin/tool
  decompress=true
  executable=true
```
