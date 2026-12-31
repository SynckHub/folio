# Decisions

What was decided about Folio, and why, newest last. A later decision that changes an
earlier one says so. Those before 1.0.0 are in the format and the code itself.

## 1 · The work is done in public (28 Dec 2026)

- **This repository is the only one where Folio is developed. It starts with version 1.0.0.** Every change is made here, faults and wishes are its issues, and a change from
  anybody comes in by a pull request.
- **Only the signing is elsewhere,** in a private repository without any code of the apps, since it has the
  certificates of Synergy Inc. and the computers that build. It builds a tag of this repository, whose
  commit must be in `main`. This one has no secret and no computer of ours, so a
  pull request can never reach them.

## 2 · Each app has its own repository (31 Dec 2026)

- **Folio, SynckHub PDF and each new app have a repository of their own,** and what two of them need is in
  [synckhub/shared](https://github.com/synckhub/shared). Each app has its own version and is released alone.
- **An app takes one commit of `shared`,** which its `Cargo.toml` names. A change there is finished when Folio and
  SynckHub PDF both use it, the same day, so that the apps stay alike.

## 3 · The installed app is called SynckHub Folio (1 Jan 2027)

- **On a Mac and on Windows the app has its full name,** as all the apps of SynckHub do: in Applications, in the
  Start menu and among the default apps. It is found beside them, and "Folio" alone says nothing of whose it is.
- **In the app it is Folio,** and so are its files, its command and where it keeps its data.

## 4 · The letters after Alt are those of the program one comes from (1 Jan 2027)

- **Sheets have the letters of Excel, documents those of Word and presentations those of PowerPoint,** also where
  the same letters do different things: Alt H L is the styles in a document and the layout in a presentation.
- **What has them and how is in `shared`** (its decision 3).

## 5 · Folio can have the person's SynckHub account (2 Jan 2027)

- **Whoever signs in, and whose company has an Assistant in SynckHub, has it in the pane of Folio,** with the same
  conversations. [How that works](https://github.com/synckhub/shared/blob/main/docs/decisions.md) is the same in
  each app. Without an account Folio does all that it did before.
- **What the Assistant changes comes back as suggestions,** in SynckHub's conversations too. The first tool that it
  uses for an answer makes a copy of the open folio, and the end of the answer removes it.
