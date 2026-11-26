# same-same

Compare two texts by their meaning, not their layout.

A formatter, or a linter's automatic fix, changes the layout of a file without changing what it means. A tool that compares the text exactly then reports the new layout as an edit, a stale block or a conflict, and may write the old text back, after which the formatter changes it again. `same-same` is a Rust library that answers whether two texts mean the same, so that such a tool can tell a change of layout from a real edit:

- by meaning, with a real parser for each format that it knows;
- else through a normaliser, such as a formatter that the calling tool passes in or configures;
- else by the bytes.

Each answer says how it was reached, because the library vouches only for its own comparison.

## Status

**Unstable.** The library is at a 0.x version, its interface will change, and it is not for general use yet. It is published for the tools of one family that depend on it, and its scope is narrow.

It compares by meaning Markdown, with its YAML front matter and the code of its fences, JSON, JSON with comments, TOML and YAML, and with the feature `javascript` JavaScript, JSX, TypeScript, TSX and TypeScript declarations. A text of any other format compares through a normaliser or by its bytes. A file named `*.json` can hold the comments and trailing commas of JSON with comments, and a trailing comma counts as a difference only there.

The library doesn't format, merge or render a difference, and it has no command-line tool. It answers whether two texts mean the same, and where they first differ, and it fingerprints a text only by the rules of its own release, so two fingerprints of other rules whose values differ compare as `Unknown`.

Each part of the library is a cargo feature:

| Feature      | Default | Rust | What it builds                                                                                    |
| ------------ | ------- | ---- | ------------------------------------------------------------------------------------------------- |
| `markdown`   | on      | 1.89 | Markdown, with `yaml` for its front matter                                                        |
| `json`       | on      | 1.89 | JSON and JSON with comments                                                                       |
| `toml`       | on      | 1.89 | TOML 1.1                                                                                          |
| `yaml`       | on      | 1.89 | YAML 1.2, with how a reader of YAML 1.1 takes a value                                             |
| `javascript` | off     | 1.98 | JavaScript, JSX, TypeScript, TSX and TypeScript declarations, through oxc                         |
| `command`    | off     | 1.89 | A configured formatter and a configured command, as normalisers                                   |
| `detect`     | off     | 1.89 | The detection of a project's formatter, which runs it with the library's settings, with `command` |
| `cache`      | off     | 1.89 | The cache of fingerprints in a folder, kept between runs                                          |

The crate builds with Rust 1.89, its `rust-version`, and with Rust 1.98 where `javascript` is on, because oxc needs it.

## Example

A tool builds a `Comparer` with the formats that it compares by meaning, and compares two inputs, each a file on disk or bytes in memory with the name of the file that they stand for:

```rust
use same_same::{Comparer, Detail, Format, Input, Method, Named, NamedSet, Verdict};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let comparer = Comparer::builder().formats([Format::Json]).build()?;
    let written = Input::bytes(br#"{"name": "a", "port": 80}"#, "config.json");

    // A formatter re-laid the file and sorted its keys.
    let formatted = Input::bytes(b"{\n  \"port\": 80,\n  \"name\": \"a\"\n}\n", "config.json");
    let answer = comparer.compare(&written, &formatted, Detail::Verdict);
    assert_eq!(answer.verdict, Verdict::SameApartFrom(NamedSet::of(Named::KeyOrder)));
    assert!(matches!(answer.method, Method::Meaning { .. }));

    // A person changed a value.
    let edited = Input::bytes(br#"{"name": "a", "port": 8080}"#, "config.json");
    let answer = comparer.compare(&written, &edited, Detail::Verdict);
    assert_eq!(answer.verdict, Verdict::Different);
    Ok(())
}
```

An answer is `Same`, `SameApartFrom` a set of named things, `Different`, or `Unknown` where no step could tell. The named things are the changes that a tool may choose to treat as layout, each with a stable name: `key-order`, `comment-place`, `import-order`, `line-endings`, `byte-order-mark`, `class-order`, `yaml11-value`, for a value that a reader of YAML 1.1 takes otherwise than one of YAML 1.2, such as `no`, and `region-indent`, for the indentation that all the lines of a range share. A tool that keeps a record of a text keeps its `Fingerprint`, and compares it later with the fingerprint of the file's text.

## Parts of a file

A tool compares a part of a file in one of two ways. A fragment, `Input::fragment`, is a part on its own, such as the code of a fence, which the library reads without the indentation that all its lines share. A range, `Input::lines`, is a range of a whole file's lines, which the library compares by meaning only where both ends of the range fall between whole things of the file.

A range's lines too are read without their shared indentation, but that indentation can carry meaning in the file. In this YAML, the block under `server` moves under `tls` by re-indenting it, and its lines read the same:

```yaml
server:
  port: 80
  host: a
```

```yaml
server:
  tls:
    port: 80
    host: a
```

So two ranges that differ only in their shared indentation answer `SameApartFrom` with `region-indent`, and a range's fingerprint holds it: by meaning in YAML and Markdown, which read indentation as structure, and through a normaliser or by bytes in any format; a range marked `fragment_as_written` keeps the indentation in its bytes, which then differ. JSON, TOML and the scripts read a whole range's indentation as layout, so a formatter's change of the indentation width of a whole file reads as the same there; a range whose indentation lies inside a string of several lines or a template literal compares by bytes, which raise it. A range against a fragment, such as the region of a source against its copy in a fence, reads the indentation as layout, with no named thing, by `compare` and by fingerprints.

## A configured formatter and a configured command

With the feature `command`, a tool passes each rule of its user's settings to the builder, in the user's order, as one of two kinds, and the last rule whose patterns match a file serves it. Either way, the library writes copies of the two texts under their real file names in a temporary folder outside the project, runs the program there, and compares what it gives back. The cache keeps nothing of a command, and keeps the results of a formatter only where its settings are self-contained, as below.

A formatter that the library knows, oxfmt, Prettier, Biome or dprint, is a `ConfiguredFormatter`: the formatter, an optional configuration file of the project's, such as `.prettierrc.json`, and its `settings`, one of three ways that a tool's settings file spells as below, beside the keys `formatter` and `config`. The library holds settings of its own for each formatter, its preset, which sort as much as the formatter can, such as imports and keys; Prettier's core sorts nothing, so it sorts only with a plugin that the rule lists. The library reads the configuration when the comparer is built, and writes the formatter's settings file at the top of the temporary folder, so the formatter reads no other configuration file, of the project or above the folder. With a `.prettierrc.json` that sets `"printWidth": 100`:

| `settings`                | What runs                                                                                                                                                                                                                   | What it sorts                                                                          |
| ------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| `internal-with-overrides` | The default. The preset, with each key of the configuration on top: Prettier runs with the library's settings and a width of 100. Two objects at one place merge key by key, and the list `overrides` follows the preset's. | As the preset does, unless the configuration switches a sort off, which is its choice. |
| `as-written`              | The configuration alone: Prettier runs with a width of 100 and its own defaults for the rest. Without a configuration, the formatter's defaults.                                                                            | As the configuration and the formatter's defaults do.                                  |
| `internal-only`           | The preset alone: the configuration is ignored, but for the plugins that dprint's names, without which dprint formats nothing.                                                                                              | As the preset does.                                                                    |

A configuration of JSON or of JSON with comments is merged: a file named `*.json` or `*.jsonc`, Prettier's `.prettierrc` where it holds JSON, and the key `prettier` of a `package.json`. A configuration in another form, such as `prettier.config.js`, `.prettierrc.yaml` or `oxfmt.config.ts`, runs only under `as-written`, where the formatter reads the file where it lies; under `internal-with-overrides` the formatter doesn't start, and each answer carries a note that says why.

Some keys of the settings are the run's own, and stay the library's in every way: oxfmt's `ignorePatterns`; Prettier's `plugins`, which the library writes from the rule's list and the configuration's own, and the plugins of an entry of its `overrides`; Biome's `root`, `vcs`, `files`, `linter`, `plugins`, the `includes` of its formatter and assist, and the linter and plugins of an entry of its `overrides`; dprint's `plugins`, which the library takes from the configuration and keeps where it knows them, `includes`, `excludes`, `incremental`, and the section of a plugin that it doesn't load. Each answer through the formatter then carries the note `ConfigIgnored`, which names the keys of the configuration that the library set aside. Biome runs without its linter under `as-written`, because a lint rule that reports what it can't fix fails the run.

Prettier's `plugins` are a list of packages of the project, such as `prettier-plugin-sort-json`, which the library finds in `node_modules` from the project's root, and a plugin's options go in the configuration file. A key that names another file, such as Biome's `extends`, a dprint plugin by a path, or a Prettier plugin's `tailwindStylesheet`, is taken from the configuration's folder; Biome's `extends` of a package doesn't start. A file that `extends` names can set keys of the run's own, and a glob of `overrides` that names a folder of the project, such as `src/**`, matches no copy, because each copy keeps only its file name. The formatter's program comes from the project's `node_modules/.bin`, or else from the path, unless the rule names its program.

The cache keeps a formatter's normalised texts, its lasting failures and its hangs, in each of the three ways, where its settings are self-contained: the library merged the configuration, no key names another file, no Prettier plugin runs, and each dprint plugin is named by a URL or a package, not by a path.

Any other program is a `Command`, such as `["stylelint", "--fix", "{files}"]`, which runs exactly as written, also where it names a formatter that the library knows. `{files}` stands for the paths of the copies, `{file}` for one copy, and `{settings}` for a settings file that the command gives. The program's own search for a configuration file can reach a folder above the temporary folder or the user's configuration folder, such as Biome's and dprint's under `~/.config`. A command of a formatter that prints a line and leaves a formatted file as it was, such as `prettier --write {files}`, fails on a text that is formatted already, so a formatter that the library knows is better named as a formatter. A command that gives an empty or blank text for a text that holds more than whitespace fails for that text, because a program that writes its result elsewhere, such as a check, would otherwise make any two texts read as the same.

`Comparer::normalisers` gives the identity of each configured rule and of the detected formatter, and starts no program: a formatter's version is the one that the `package.json` of its npm package gives. Its text, as `Display` writes it, is the method that each fingerprint through that normaliser names, where the identity holds a version, so a tool can key results of its own on it; a version that only a run tells, such as a command's, isn't in it.

## Known limits

Where the library's own comparison can't be sure that two texts mean the same, it answers that they differ, or `Unknown`, because a false difference costs a tool one more round, and a false "same" loses a person's edit. A few of the cases below still read as the same where some reader sees a difference, and they say so; a normaliser vouches for its own answers. These are the main known limits:

- **The first place only.** A difference by meaning gives the first place where the texts differ, not every place. A tool that shows the whole difference renders it from the two texts itself.
- **Orders that count.** The order of the items of a list, of statements other than imports, and of Markdown blocks always counts, so a formatter that reorders anything but keys, imports and classes gives a difference. oxfmt sorts the `keywords` of a `package.json`, so its re-layout of such a file reads as different.
- **Classes and imports.** A class string passed to a helper function, such as `clsx(...)`, still reads as different where a formatter sorts its classes, because which functions count is each project's own setting. An import that a formatter moves past another statement, merges with another import of its module, or drops as a repeat reads as different, and so do export statements that a formatter sorts or moves.
- **Fences without a reader.** The code of a Markdown fence in a language that the library doesn't read, such as HTML, CSS or GraphQL, reads as its text, and so does an HTML block, a fence in any format that the tool doesn't read fences in, which by default are the formats that it compares by meaning, such as a JavaScript or TypeScript fence where `javascript` is off, a fence nested deeper than 4 fences, and a fence whose code doesn't parse, so a formatter that re-lays it gives a difference.
- **Texts that don't parse.** A text that its parser refuses compares through a normaliser or by its bytes, and so does one that nests deeper than its reader's limit, such as JSON deeper than 512 levels, where each array, each object and each member of an object counts as one, so about 256 nested objects, TOML arrays and inline tables deeper than 80, or Markdown blocks deeper than 90, or blocks and inlines together deeper than 128. So do a script that nests arrays or calls about 500 levels deep, or brackets 10,000 deep, or chains more than 10,000 of `!`, `~`, `+` and `-`, a TOML key of more than 80 parts, and TOML tables and arrays nested deeper than 256. The texts that a parser refuses include a JSON number such as `01`, a JSON string with the escape of a lone surrogate, such as `"\ud800"`, a TOML float beyond the range of a 64-bit float, such as `1e309`, a YAML flow collection that ends at the indentation of its key, as dprint writes it, and a `%YAML` directive whose major version has a leading zero, such as `%YAML 01.2`. With `javascript` on, a script that nests constructs such as conditional expressions a few hundred thousand levels deep ends the process, as it would in any recursive parser.
- **YAML 1.1.** `yaml11-value` covers the plain values that the library's table of YAML 1.1 holds. A difference between YAML 1.1 and YAML 1.2 that the table doesn't hold reads by YAML 1.2 alone.
- **Line ends in TOML.** A CRLF inside a multi-line literal string of TOML reads as `line-endings`, as every CRLF does, though a strict reader of TOML 1.0 keeps its CR, so a tool that ignores `line-endings` reads such a pair as the same.
- **Hashes.** Fingerprints rest on hashes, of 128 bits for a value and 64 bits for each order of a named thing, so two orders whose hashes collide, a chance of about 1 in 2 × 10^19, read as one.
- **Parts of a file.** A fragment means what its lines mean on their own, so a fragment cut inside a string of several lines, a block scalar or a fence reads as what its lines are alone, and the caller chooses bounds that hold whole constructs. A range inside a Markdown list, one that holds a link reference definition, one that holds a TOML table's header with only some of its pairs, some items of an array of tables, or pairs of a table that the text writes in several places, one of a script that cuts a template literal or a comment of several lines, and one of YAML that holds an anchor, an alias or a tag whose other half lies outside it compare through a normaliser or by their bytes.
- **Markdown's rules.** The tag of Markdown's rules names its front matter and each fence format, about 70 characters with every fence format on, and it changes when a tool turns a fence format on or off. A recorded fingerprint then compares `Unknown` where the reading of its text changed.
- **Markdown's two parsers.** A text in which comrak and pulldown-cmark, the two parsers that read Markdown, disagree on whether a line is a link reference definition, such as definitions at the start of a paragraph whose last line is a table's header row, answers `Unknown` as a text that doesn't parse. A destination keeps its percent-encoding as written, so `<a b>` and `a%20b` are two destinations.
- **Formatters.** A formatter that isn't idempotent can call a text and its own re-layout different. The library's settings for Prettier sort nothing without a plugin that the rule lists, because Prettier's core has no sort. The library's settings for oxfmt, Biome and dprint sort what each formatter can sort, also where the order means something, such as the items of a TOML array, the members of a TypeScript enum or CSS declarations, so two texts that differ only in such an order read as the same where such a formatter gives the answer, detected or configured under `internal-with-overrides` or `internal-only`: in a format that the tool doesn't compare by meaning, in a text that doesn't parse, or in a file whose configured rule sets `overrides`, which puts the rule before the comparison by meaning; Biome's leave a `package.json` unsorted. prettier-plugin-tailwindcss works with another plugin, such as one for Svelte or Astro, only where Prettier's `plugins` holds the path that its own resolver gives, so where the library writes another path of that plugin, such as another entry of its package or a link that pnpm installs, the classes of that plugin's files stay unsorted, without a note. A formatter whose program is a version manager's shim, which chooses its version by the current folder, can fail to start, because it runs in a temporary folder.
- **Platforms.** Each release's checks run the library's tests on Linux, macOS and Windows, apart from the test corpora and the long tests of generated JSON and YAML, which run on Linux alone, because they compute every answer from texts in memory, which no system changes. The tests of a formatter's run from its start to its end are written for Unix, so on Windows a run is tested only in parts, such as the stop of a batch file's processes, and what this README says of a run there follows the library's design.
- **Stopping a formatter.** On Windows, the library stops a formatter's processes only while the program still runs, so a process that it leaves behind after it ends runs on and keeps the run's temporary folder. On Unix, a process that leaves the run's process group, such as a daemon, runs on.
- **Windows.** A configured formatter whose root is a path of the verbatim form, such as `\\?\C:\site`, which `fs::canonicalize` returns, has each relative reference of its configuration refused, such as `./base.json`; a tool passes the root in its ordinary form. On a file system that deletes a file only when its last handle closes, such as FAT, exFAT or a share of SMB, the folder cache can fail until its next flush where a reader opens the merged file that a merge has just deleted.
- **Memory and the cache.** `compare_all` and `fingerprint_all` hold every text of a batch in memory at once. A comparer with a configured command or detection keeps the reason of each lasting failure of its formatter for its life, whatever its cache, and finds each normaliser's version once, so a long-lived comparer keeps an upgraded formatter's normalised texts under the version that it found. The folder cache keeps the entries of a formatter's older version or settings until the tool clears the folder.

## Licence

MIT. See [LICENSE](https://github.com/six5536/same-same/blob/main/LICENSE).
