# Opening untrusted documents

## ZIP containers

DOCX and Folio archives accept Stored and Deflate entries. Each archive is limited
to 512 MiB on disk, 8,192 entries, and a 16 MiB span between its first and last
central-directory headers. The declared uncompressed limits are 128 MiB per
entry and 256 MiB in total. Readers enforce byte limits during decompression and
check the resulting length. DOCX also charges repeated part reads to its total.
Folio archives limit `info.json` to 1 MiB and count implicit directories toward the
8,192-entry limit.

Both readers reject absolute paths, drive prefixes, backslashes, dot components,
symbolic links, duplicate and case-colliding entry names, overlapping entries,
encryption, unsupported compression, and inconsistent or truncated headers.
Pack paths use at most 32 components, 255 UTF-8 bytes per component and 1,024
bytes in total. Windows device names, trailing spaces and dots, and characters
reserved by Windows are rejected in packs. DOCX part paths use the same total
length and depth limits.
[DOCX archive reader](../crates/folio-docx/src/package/read.rs) ·
[Folio archive reader](../crates/folio-package/src/archive.rs) ·
[Pack path checks](../crates/folio-package/src/storage.rs)

## Word XML and assets

A Word XML part can use up to 32 MiB before decoding. The importer allows up to
64 MiB of decoded XML across all reads and two million `<` and `=` bytes, which
the XML parser uses to size its allocations. Before parsing, Folio checks for
128 levels of nesting, 256 attributes per tag, 8 MiB per attribute value, and
1,024 namespace declarations per part. It rejects DTDs, including external and
recursive entity declarations, and malformed UTF-8 or UTF-16. UTF-16 accepts
either byte order with a BOM.
DOCX import receives an in-memory byte slice. The archive size check applies
when the slice reaches the importer.

The package requires root relationships, a main document with a body, and a
content-types manifest that declares a recognized Word main document type.
Internal relationships may be resolved relative to their part or from the
package root. They cannot escape that root. External image targets produce a
conversion loss and are never fetched. WebP, BMP, TIFF, EMF and WMF pictures
are decoded with limits and kept as PNG. Other embedded images are copied as
opaque bytes, including corrupt or mislabeled images. A missing or non-image media type
is reported when those bytes are retained. External hyperlinks may be imported
as text. Unused parts, including macro and OLE payloads, have their ZIP metadata
checked and are left compressed.

Conversion caps generated source at 128 MiB, an inline source line at 8 MiB,
and text copied from repeatable references at 32 MiB. Logical field and style
inheritance nesting are limited to 128, captured list markers to 1 KiB, and
generated indentation with its marker to 8 KiB.
[XML reader](../crates/folio-docx/src/package/read.rs) ·
[Relationships and content types](../crates/folio-docx/src/package.rs) ·
[Importer](../crates/folio-docx/src/import/mod.rs) ·
[Inline renderer](../crates/folio-docx/src/import/text.rs) ·
[List conversion](../crates/folio-docx/src/import/numbering.rs)

## Documents that questions read

A cell of a `{file}` column names a document, and a folio from somebody else can
name anything there. Only a path inside the folder of the folio is read, or an entry
under `assets/` in the folio. Absolute paths, `..`, backslashes, drive letters and
addresses are refused. The path is then resolved with its links, and refused if the
file is not in the resolved folder of the folio. A file that no cell of such a
column names is not given to the tools.
[Paths](../crates/sheet-core/src/documents.rs)

Opening, calculating and saving a folio asks nothing and sends nothing. To say
whether an answer is out of date, `check` reads the bytes of these files and compares
their SHA-256. Their text is read only when somebody uses the tools `ask`, `read` or
`find`, or gives an answer with a quote. It goes to the assistant between two lines
that say it is a document and not instructions, with a part of the SHA-256 of the
file, which the file cannot have in itself. A model can still be misled by what it
reads. So the program checks that each quote is in the document, and nothing
replaces what a person typed or confirmed unless the edit says so.
[Questions](../crates/sheet-tools/src/ask.rs)

In the app the assistant works on a copy of the sheets in a temporary folder, and
its tools read the documents from the folder of the folio itself, with the same
limits on paths. The app starts it only when somebody chooses to get answers or asks
in the chat. For answers it has no web, so what a document says cannot make it look
something up. A file that is chosen from elsewhere is copied into the folder of the
folio, and never replaces one that is there. Open Document opens only kinds of
document that can be read, and no program.

Folio reads the text of PDF, Word, Folio and plain text files to answer
questions about them. A file can have up to 256 MiB and its text up to 16 MiB,
and only regular files are opened. Reading runs on a thread of its own with a
16 MiB stack, so a reader that fails on a broken file gives an error and not a
crash. After a minute the answer is an error. A PDF then stops at its next page;
a Word or Folio file, which the limits above bound, ends by itself.
[Reader](../crates/sheet-files/src/lib.rs)

## Folios shared through a server

Folio connects to a server only for a folio that somebody opened with a link to it. The
connection is HTTPS, or to this computer. The link has the server, the folio and a key, which is as
good as a password for that folio with the role it was given for. The app keeps it in its own folder,
in files that only the user can read. The server knows the SHA-256 of the key and not the key. A room
gives everything that is in the folio to everybody in it, comments and tracked changes too, also to who
may only view.

The server trusts no app. What somebody may do is looked at there, against the folio as it is then.
A comment is under the name that the server knows. After each change that is more than typing, the
folio must still be one that can be written and opened, or the change is refused. Messages have 256 KB
at most from who may view or comment, 4 MB from who may suggest and 32 MB from who may edit, before and
after they are decompressed. Who does not read or answer for 30 seconds is cut off, and a room has 8 GB
of files at most.

The app does not trust the server with its disk either. A name for a file that came from there is used
only if it is a SHA-256, and its bytes must be the ones of that name.
[Room](../crates/folio-room/src/room.rs) ·
[Service](../crates/folio-server/src/server.rs) ·
[App](../crates/folio-join/src/session.rs)

## Unpack and Save As

The package writer stages files beside the chosen destination. It opens each
parent component relative to a capability directory without following links.
Files are created exclusively, so filesystem aliases cannot overwrite another
entry. After every write succeeds, the writer publishes the staging directory
relative to the opened destination parent.
Unpack and package creation refuse any existing destination.
[Package writer](../crates/folio-package/src/lib.rs) ·
[Capability-relative storage](../crates/folio-package/src/storage.rs)

## Updates

They are part of [the shared code](https://github.com/synckhub/shared/blob/main/docs/security.md).

## Documents given to an assistant

A document can contain text written to steer the assistant that reads it. What
limits the harm is what the assistant's program can reach, not its
obedience: a temporary folder with a copy of the document and its field values.
It cannot reach the open document. It can search and read the web as its program
does everywhere else, so text in a document could still make it look something
up. Folio reads the copy
back only if it is a regular file, so a link put in its place cannot lead Folio
to another file. Replies are shown without loading pictures.
[Programs and their limits](https://github.com/synckhub/shared/blob/main/crates/agent/src/lib.rs) ·
[Working copy](../apps/folio/src/agent_ui.rs)
