# Working on one folio together

Several people open the same `.folio` and see what the others do at once, in documents, sheets and
presentations. This is how it works, and how to run it.

- `crates/folio-room`: the folio in a room, and how changes go after each other. No network, no
  files, no interface.
- `crates/folio-join`: the side of the app. It connects, comes back by itself, and keeps what waits.
- `crates/folio-server`: the service.
- `crates/folio-merge`: two files that were changed apart, without a room.
- `apps/folio/src/rooms.rs`: the window.

## Running the service

For an office with a computer for its folios, and nothing else:

```bash
folio-server serve /srv/folios
```

It listens on `127.0.0.1:4873`. Put a proxy with a certificate in front of it that passes
WebSockets: an app connects only over HTTPS, or to its own computer. Then, for each person:

```bash
folio-server invite /srv/folios Deals/Alder.folio "Ana Ruiz" --role edit --address https://folio.example.com
```

This prints a link, `folio://join?server=…&room=…&ticket=…`. Who has the link enters as Ana Ruiz, by
a click or with **File › Open Shared Folio**. The roles are `view`, `comment`, `suggest` and `edit`.
`people.json` in the folder has everybody who was invited, with the SHA-256 of their key. Taking
somebody out of it sends them out within a minute.

`.rooms` in the folder has what is not in a `.folio` yet, and `.closed` what closed rooms remember.
Leave both alone and back them up with the folder. A `.folio` that another program writes while its
room is open is kept beside it as `Alder (aside 1).folio`, and the room goes on.

In a container, on Ubuntu:

```bash
docker build -f crates/folio-server/Dockerfile -t folio-server .
```

One server has a room at a time. SIGTERM saves all rooms and closes them, and the apps come back
to the next server by themselves.

### How much one service holds

Measured on 27 December 2026 with `crates/folio-server/examples/load.rs`: the service in its release
build in an Ubuntu container, with the memory settings of its Dockerfile, sessions of the app, and a
host in memory that takes 5 ms for each answer, all on one Mac (M5 Pro, 15 cores). One person in each
folio, and whoever types writes five letters a second without a pause. A real network was not
measured.

| Open folios | Typing | Memory | Processors | A change is kept, 99% within |
| --- | --- | --- | --- | --- |
| 500 of 120 KB of text and two pictures | 100 | 0.8 GB | 1.3 | 9 ms |
| 50 with 20 MB of pictures | 50 | 1.0 GB | 0.3 | 8 ms |
| the same | 50, and all saved within a minute | 1.4 GB | 0.3 | 9 ms |

And without a container, on macOS, before versions took turns to be saved:

| Open folios | Typing | Memory | Processors | A change is kept, 99% within |
| --- | --- | --- | --- | --- |
| 500 of 120 KB of text and two pictures | 500, and all saved in one moment | 2.2 GB | 6.0 | 115 ms, the last one 1 s |
| the same, with a host that takes 50 ms | 500 | 1.4 GB | 6.4 | 163 ms |
| 2,000 of 6 KB | 200 | 1.7 GB | 1.1 | 16 ms |

With 20 people in each of 50 folios, 99% of the letters were with the others within 9 ms.

- **Memory comes first.** An ordinary folio takes 1 to 2 MB while it is open, and one with pictures as
  much as its pictures. Without `MALLOC_MMAP_THRESHOLD_`, which the Dockerfile sets, one with pictures
  takes more than twice that.
- **Each folio takes four threads.** The service counts how many fit in what the container may have
  (`pids.max`), and leaves 200 for the rest. It never opens more than 2,000.
- A folio in which nobody does anything takes no measurable time of a processor.

**When it is full**, those who are in go on, and nobody else gets in: with three quarters of the
container's memory in use, or as many folios open as it has threads for. The service answers 503, the
app says that the server is busy and tries again by itself, and what was done meanwhile stays on that
computer. With room for 200 folios and 300 people at the door at the same moment, 200 came in, 100
were told, and 99% of the changes were kept within 9 ms. Give the container a limit of memory: without
one the service cannot know that it is full.

**When it ends**, by SIGTERM, everybody was back with the next one within 3 seconds. When it is killed,
a folio stays with it until its lease ends, which is 3 minutes in SynckHub. Until then the apps go on
without a connection, and what each did comes together afterwards.

## In the app

Each room has a folder in the app's own: `rooms/<key>/`, with the folio as a file, `Alder.folio`.
The file follows the room a moment after each change, and stays when there is no connection.
Assistants, `folio-cli` and everything else that works on a `.folio` read and write that file, and
what they write becomes a change of that person for all.

- The app never writes over a file that it has not read. If a program was faster, that is taken
  first.
- `.last` is the file as the app wrote it last. What differs from it when the app starts again was
  done by a program meanwhile, whether the app was closed or ended in any other way. `.taken-…` is
  what a program wrote, from when the app takes it until it writes the file again, and the mark in
  `kept.json` says whether it is in there already.
- `kept.json` is what waits for the room, and is never older than the file. `seat.json` is who the
  person is there.
- A folder that nobody opened for 60 days goes, unless something in it waits for the room.

## With another program

A program that has accounts and files of its own, such as SynckHub, is the host of the rooms:

```bash
FOLIO_SERVER_SECRET=… folio-server host http://api.internal/folio-rooms --listen 0.0.0.0:4873
```

The service then asks the program for everything, with `POST <address>/<what>`, JSON both ways and
the secret in the header `x-folio-server-secret`. Bytes are in Base64. The service keeps nothing.

| what | it sends | it gets |
| --- | --- | --- |
| `admit` | `room`, `ticket` | `account`, `name`, `role`, `pass` |
| `open` | `room` | `lease`, `title`, `package`, and if there are any `checkpoint`, `journal`, `memory` |
| `renew` | `room`, `lease`, `accounts` | `roles`: one for each account, `null` for who may not enter any more |
| `file` | `room`, `hash` | `data` |
| `put_file` | `room`, `lease`, `hash`, `data` | |
| `append` | `room`, `lease`, `data` | |
| `checkpoint` | `room`, `lease`, `data` | |
| `save` | `room`, `lease`, `by`, `data` | |
| `close` | `room`, `lease`, `data` | |
| `left_open` | | `rooms` |

- **`room`** is the program's own name for a folio. It is in the link.
- **`ticket`** lets somebody in the first time, and `pass` from then on: an app that was closed for a
  week comes back with it. The program can give the same for both, or let a ticket end soon.
  `account` is always the same for the same person.
- **`open`** gives the room to this service. The lease says so, and is new every time. If another
  service has the room and answered lately, say 409: the app tries again. If not, take it from that
  one. Every other question has the lease, and the answer to a wrong one is 409.
- **`append`** adds to the journal, and answers when it is on a disk. An app is told that its change
  is kept only after that. **`checkpoint`** has everything until then: keep it and begin the journal
  again, in one step.
- **`put_file`** has a picture or another file of the folio, by its SHA-256: a new one, or one that
  the folio had and that somebody took out, as they can bring it back. Keep it until `close`.
  **`file`** asks for one again. To that one 404 means that it is lost, and the folio goes on
  without it.
- **`save`** has the whole `.folio`, some seconds after people pause and at least once a minute. `by`
  has the `account` and `name` of who changed something since the last one. It is the current version
  of the folio. **It can take as long as it needs**: meanwhile `append`, `checkpoint`, `put_file` and
  `renew` of the same room come, and must not wait for it. There is one `save` of a room at a time,
  with nothing that is not in the journal already, and `close` comes after all of them.
- **`close`** comes when nobody is there and all is saved: the checkpoint, the journal and the files
  can go. Its `data` is what the next `open` gets as `memory`. Keep it for as long as somebody may
  come back who worked without a connection. Without it the app has to guess whether its last change
  arrived, and keeps it if it is not certain, so that something can be there twice.
- **`renew`** comes once a minute while people are there, and keeps the lease.
- **`left_open`** is asked when the service begins, and every minute: rooms with a journal and
  without a service, so that they are saved.
- 401 and 403 mean that somebody may not, 404 and 410 that there is no such folio, 409 that the lease
  is of another. After anything else the service asks again until it works, and nothing is lost.
- `admit`, `renew` and `left_open` can take a minute, and the others an hour.

While a room is open its version is the current one. A copy of the folio that somebody has from
before must not replace it: refuse it, or put it into the room.

## Two files that were changed apart

```bash
folio merge before.folio mine.folio theirs.folio --output both.folio
```

Both were made of `before.folio`, without a room. It takes whole folios, or three `.fdoc`, `.fsheet`
or `.fslides` files. It needs no network, never changes the three files, and never replaces one.
Without `--output` it only says what would happen. A Rust program can use `crates/folio-merge`.

| ends with | |
| --- | --- |
| 0 | the file is made, and nothing is left to choose |
| 1 | the file is made, and there are cases that nobody chose yet |
| 2 | it could not be done, nothing is written, and standard error says why |

It prints JSON:

```json
{
  "version": 1,
  "changes": {
    "mine": [
      {
        "part": {"id": "ec8b…", "name": "Fees", "kind": "sheet"},
        "where": "Rates!B2", "what": "cell", "kind": "changed",
        "before": "400", "after": "450"
      }
    ],
    "theirs": []
  },
  "cases": [
    {
      "id": "91f2c04e6a7b3d58",
      "part": {"id": "ec8b…", "name": "Fees", "kind": "sheet"},
      "where": "Rates!B2", "what": "cell", "kind": "both_changed",
      "base": "400", "mine": "450", "theirs": "475",
      "in_result": "mine", "chosen": false
    }
  ]
}
```

- **`changes`** is what each side did: `added`, `changed`, `deleted` or `moved`. `before` and `after`
  are `null` where it was not there, and both are for what only looks different. With `what: "more"`
  there are so many more like those before it, and `after` has how many.
- **`cases`** is what both changed: `both_changed`, `deleted_by_mine` or `deleted_by_theirs`.
  `in_result` says which of them is in the file. That is mine, or what was changed where the other
  one deleted it, until somebody chooses: `--take 91f2c04e6a7b3d58=theirs`, once for each case.
- **An `id`** is the same each time for the same content of the three files, and good only for that.
  One that these files do not have is an error. A choice can settle another case, which then is not
  in the report any more; its `id` can still be given.
- **`part`** is a document, a sheet, a presentation, or with `kind: "folio"` the folio itself: its
  fields and its files. In a separate file its `id` is `00000000000000000000000000000001`.
- **`where`** is for a person, and `what` is one word such as `cell`, `row`, `words`, `look`,
  `position`, `slide`, `part` or `field`. There can be new ones.
- Two formulas can be written alike in a case and be about other cells, if rows moved.
- Not a case: different things that both added in one place, or pictures with one name (all are kept,
  and the later one gets another name), and rows, sheets or sections that both put in another order
  (mine stays). The order of slides and of what is on them is one, with `what: "order"`.

## Opening a file that is in SynckHub

A double-click on a folio in Finder or File Explorer starts Folio with a file. If the file is in a
folder that SynckHub Desktop keeps, Folio runs `synckhub files open-folio --path <file>`, the command
that comes with it, and waits 15 seconds at most. Desktop opens the room with a link of its own, as if
somebody had clicked one, and the command succeeds only then. If it fails, Folio opens the file as any
other. No other file is asked about. The code is `apps/folio/src/synckhub.rs`.

## Opening from SynckHub and saving in it

Folio looks for the `synckhub` command when it starts. Only if it is there does one see **Open from SynckHub**, and
does the first Save of a new folio, or Save As, start in SynckHub. The windows are those of SynckHub Desktop:

| What | Command | Answers |
|---|---|---|
| Open | `synckhub --json files choose-folio` | `opened`, `cancelled` |
| Save | `synckhub --json files save-folio --path <copy> --name <name>` | `opened`, `saved`, `on_computer`, `cancelled` |

- Folio writes a copy of what is on the screen for Save, and gives its path. Desktop puts it in the folder that the person chose and
  opens its room, so that Folio goes on there. What was typed meanwhile goes into the room too.
- The first Save of a folio made of a Word, Excel or PowerPoint file goes beside that file instead.
- With `--no-open` it is only saved (`saved`), for a folio that is being closed.
- `on_computer` is the button On This Mac or On This PC: Folio shows the window of the system.
- If Desktop is signed out, is not running or is too old for this, Save shows the window of the system, and Open says why.
- The link to a room has a `place`, such as `Harbour Legal › Deals`, which Home shows under the name in Recent.

## Sharing a folio of SynckHub

**Share**, beside the people, is there in a room that was reached through SynckHub. It runs `synckhub files
share-folio --room <room>`, and Desktop shows its Share window: people with one of the four roles, and a link for anyone.

The link is a page of synckhub.com where one reads the folio. **Open in Folio** there asks for a name, and SynckHub
gives a room link for this visit. The others see **Sam (guest)**, or a made-up name such as **Anonymous Otter** for who gives none. The page is made in the reader's browser by
`crates/folio-web`, from the file as it was last saved. `script/build-web` builds it, about 15 MB to download, half of it fonts.

## Reviewing in Folio what somebody else changed

A program that keeps versions, such as SynckHub, can let the person decide in Folio. It makes one new
folder for each review, with the three files and, last of all, `review.folioreview`:

```json
{"version": 1, "title": "Fees.folio", "by": "Ana",
 "base": "base.folio", "mine": "mine.folio", "theirs": "theirs.folio"}
```

`title` is the name that people know the file by. `by` can be left out. The three are plain names in the
same folder, all `.folio`, `.fdoc`, `.fsheet` or `.fslides`. None of these files may change afterwards. The
program then opens `review.folioreview` with Folio, as any file, and opens it again to go on with it.

Folio works in the folder `working` beside them. When the person finishes, it writes `result.folio`, or
with the extension that the others have, and then `finished.json`, in one step:

```json
{"version": 1, "result": "result.folio", "sha256": "…"}
```

- Nothing else is written outside of `working`, and nothing after `finished.json`. Without it the
  review goes on, also after Folio was closed or crashed.
- To end a review from outside, delete `review.folioreview` or the folder. Folio then writes nothing.
- Folio talks to no server here. The program saves the result as a new version.
- **To know whether Folio is there for it**, look for a program for the type `com.synckhub.folio.review`
  on macOS, or for the extension `.folioreview` (`Folio.Review`) on Windows.
- A `version` that this Folio does not know gets a message there, and no files.
  If a newer Folio is installed already and the old one still runs, that one offers to restart, and the
  review opens after it.

**What the person sees** is their own version with what the other one did marked in it. Where both changed
the same, it has theirs and says so. Accepting keeps it and rejecting gives back mine, one by one or all
at once, and the text can be written in meanwhile. What a text cannot show is in the Review panel with
both sides of it: fields, cells, slides, whole parts. *Finish* waits until everything that both changed is
decided. The rest stays as the other one made it, and Folio says how much that is.

- In sheets each cell is asked by itself, but for a block of more than 12 that came at once. Rows and
  columns are asked in stretches, and a new or deleted section as one.
- Not asked, and taken from the other one: comments, that a section went to another sheet, empty lines,
  and that changes are tracked from now on.
- If nothing of the other one is left at the end, the result is `mine`, byte for byte.

## How it works

The room is one order of changes. Each is against an exact revision, and is the difference between
two states, not a command. When a change comes that was made against an older revision, the room does
it again on top of what came since (`Folio::rebase`), and tells everybody. The app does the same with
the same code, so all have the same bytes, and a digest of each change and the checks of the parts
say so. If they ever differ, the app asks for the whole folio.

An app shows its own changes at once, and has one on its way at a time. The rest waits, and goes as
one. What waits is in its folder, so that it is there after a week without a connection.

Two people at the same words: a letter is put where it was meant, a value has what came later, and
what one deletes is gone also if the other changed it. Slides, sections, rows and columns have
identities for as long as the room is open, so that nothing depends on places that moved.

Two people can add different pictures under one name at the same time. The one that comes later gets
another name, and so does what points at it.

What follows from something else is made in one place: tables and fields that show sheets are written
by the service (`Follower`), and the values of formulas are calculated by each app and written into
the file by the service.
