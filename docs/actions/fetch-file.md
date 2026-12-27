# `fetch-file`

Declares one file downloaded to a destination where nothing is, or kept current there.

```toml
[[actions]]
type = "fetch-file"
id = "pathogen"
source = "https://raw.githubusercontent.com/tpope/vim-pathogen/master/autoload/pathogen.vim"
dest = "~/.vim/autoload/pathogen.vim"
```

| Field    | Type   | Required | Description                                                          |
|----------|--------|:--------:|----------------------------------------------------------------------|
| `source` | [template string](../variables.md#templates) |   yes    | An `http://`, `https://`, or [`file://`](../repoformat.md#file-urls) URL. Not a repository path. |
| `dest`   | [template string](../variables.md#templates) |   yes    | Where the file goes, exactly. Never empty; `~` is the home.          |
| `sha256` | [template string](../variables.md#templates) |    no    | 64 hexadecimal digits: the digest the fetched bytes must have.       |
| `executable` | boolean | no  | Whether the file lands executable. Defaults to `false`.              |
| `decompress` | boolean | no  | Whether the download is a gzip, bzip2, xz, or zstd stream holding the file. Defaults to `false`. |
| `trigger` | [trigger](../triggers.md#triggers) | no | When the destination is checked. Defaults to `"missing"`, which seeds only a vacant one. |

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

```toml
[[actions]]
type = "fetch-file"
source = "https://example.com/tool-linux.gz"
dest = "~/.local/bin/tool"
decompress = true
executable = true
```

Uncompressed data, a zip, or content that decompresses to a tar fails; use
`fetch-archive` for archives. `sha256` checks the downloaded bytes before
decompression.

With [templates](../variables.md#templates), one record can fetch each
machine's build:

```toml
[[actions]]
type = "fetch-file"
source = "https://example.com/releases/tool-${facts.os}-${facts.arch}.gz"
dest = "~/.local/bin/tool"
decompress = true
executable = true
```

See [common action fields](../repoformat.md#actions) for `id`, `group`, and
conditions.
