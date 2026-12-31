# Folio starter templates

In Folio, choose **New from Template** to open an untitled copy. The first
Save suggests the template’s file name. The saved `.folio` file contains its
documents, fields and assets. The directories here are source inputs. The app
build packs each one into a `.folio` file and embeds it in the executable.

Each template has its settings in `settings.json` and its fields in `fields/`, a file for each
subject. The name of a field starts with its file: `price.total` is `total` in
`fields/price.json`. The Share Purchase
Agreement and Board Minutes include fictional example values for some fields.
An empty field shows as `[parties.client.name]` and `folio check` lists it until
it has a value. Fill a field once in the Fields tab to update every use of it
across the folio’s documents. Replace the italic drafting prompts in the memo
and letter with your own text. Use one source line for each line of an address.
Add or remove rows in the fee schedule to match the agreed pricing. The sellers of
the Share Purchase Agreement are lines of a table in its sheet: a line more there is
a seller more in the agreement, in the disclosure letter and among the signatures.

The Tour of Folio is an example to play with, which the start screen opens. It
has a cover, a contents page, one text that ends with a page of every look, a sheet and
slides. The sheet holds the numbers, and the text and the slides show them. Its picture,
`assets/hills.png`, is our own.
All its fields have values.

## Fields

The setting `title`, which all of them have, is the title of PDF and Word files.

| Field | Meaning | Used by |
| --- | --- | --- |
| `completion.consent_required` | Whether completion requires third-party consent | Share Purchase Agreement |
| `completion.date` | Agreed date of completion | Share Purchase Agreement |
| `completion.director_resignations` | Directors whose resignations must be delivered at completion, if any | Share Purchase Agreement |
| `completion.location` | Place where the parties will complete the transfer | Share Purchase Agreement |
| `completion.long_stop_date` | Date after which a party may terminate if a completion condition is outstanding | Share Purchase Agreement |
| `completion.third_party_consent` | Third-party approval required before completion, if any | Share Purchase Agreement |
| `disclosure.accounts` | Specific disclosure against the accounts and liabilities warranties | Share Purchase Agreement |
| `disclosure.contracts` | Specific disclosure against the contracts and disputes warranties | Share Purchase Agreement |
| `disclosure.date` | Date of the disclosure letter | Share Purchase Agreement |
| `disclosure.records` | Specific disclosure against the company records warranties | Share Purchase Agreement |
| `fees.amount` | Amount or rate for the schedule row, including the billing unit if applicable | Services Agreement, Schedule 1 |
| `fees.currency` | Currency for the schedule, such as EUR | Services Agreement, Schedule 1 |
| `fees.invoice_trigger` | Event or date on which the provider may invoice the schedule row | Services Agreement, Schedule 1 |
| `fees.item` | Service or milestone that the schedule row prices | Services Agreement, Schedule 1 |
| `fees.payment_days` | Calendar days from receipt of an invoice to payment of the undisputed amount | Services Agreement |
| `letter.date` | Date shown on the memo or letter | Letter |
| `letter.recipient.address` | Recipient's postal address | Letter |
| `letter.recipient.name` | Name of the addressee | Letter |
| `letter.recipient.organisation` | Recipient's organisation or department | Letter |
| `letter.sender.address` | Sender's postal address | Letter |
| `letter.sender.name` | Name of the memo author or letter signatory | Letter |
| `letter.sender.organisation` | Sender's organisation or department | Letter |
| `letter.sender.title` | Sender's job title or capacity | Letter |
| `letter.subject` | Matter or reference for the Re line | Letter |
| `meeting.chair` | Name of the director chairing the meeting | Board Minutes |
| `meeting.company` | Full legal name of the company | Board Minutes |
| `meeting.date` | Date of the board meeting | Board Minutes |
| `meeting.secretary` | Name of the secretary taking the minutes | Board Minutes |
| `memo.date` | Date shown on the memo or letter | Memo |
| `memo.recipient` | Name of the addressee | Memo |
| `memo.sender` | Name of the memo author or letter signatory | Memo |
| `memo.subject` | Matter or reference for the Re line | Memo |
| `offer.client` | Full legal name of the client commissioning the services | Tour of Folio |
| `offer.day_rate` | What the example fee is worked out from | Tour of Folio |
| `offer.review_days` | What the example fee is worked out from | Tour of Folio |
| `offer.training_days` | What the example fee is worked out from | Tour of Folio |
| `parties.buyer.name` | Full legal name of the buyer | Share Purchase Agreement |
| `parties.buyer.notice_address` | Buyer’s designated address for contractual notices | Share Purchase Agreement |
| `parties.buyer.signatory` | Name of the person signing for the buyer | Share Purchase Agreement |
| `parties.client.name` | Full legal name of the client commissioning the services | Services Agreement |
| `parties.client.notice_address` | Client's designated address for contractual notices | Services Agreement |
| `parties.client.signatory.name` | Name of the person signing for the client | Services Agreement |
| `parties.client.signatory.title` | Client signatory's title or capacity | Services Agreement |
| `parties.company.accounts_date` | Financial year-end of the accounts covered by the warranties | Share Purchase Agreement |
| `parties.company.name` | Full legal name of the company | Share Purchase Agreement |
| `parties.company.nominal_value` | Nominal value per share, including currency | Share Purchase Agreement |
| `parties.company.number` | Registration number of the company whose shares are sold | Share Purchase Agreement |
| `parties.company.total_shares` | Total number of shares sold | Share Purchase Agreement |
| `parties.first.name` | Full legal name of the first party to the NDA | Mutual NDA |
| `parties.first.signatory.name` | Name of the person signing for the first party | Mutual NDA |
| `parties.first.signatory.title` | First party signatory's title or capacity | Mutual NDA |
| `parties.provider.name` | Full legal name of the service provider | Services Agreement |
| `parties.provider.notice_address` | Provider's designated address for contractual notices | Services Agreement |
| `parties.provider.signatory.name` | Name of the person signing for the provider | Services Agreement |
| `parties.provider.signatory.title` | Provider signatory's title or capacity | Services Agreement |
| `parties.second.name` | Full legal name of the second party to the NDA | Mutual NDA |
| `parties.second.signatory.name` | Name of the person signing for the second party | Mutual NDA |
| `parties.second.signatory.title` | Second party signatory's title or capacity | Mutual NDA |
| `parties.sellers.notice_address` | Sellers’ designated address for contractual notices | Share Purchase Agreement |
| `price.currency` | Currency in which the buyer pays the purchase price | Share Purchase Agreement |
| `price.escrow_rate` | Part of the price that stays in escrow | Share Purchase Agreement |
| `price.per_share` | Price of one share, which the sheet works out the payments from | Share Purchase Agreement |
| `price.total` | Total consideration for the sale shares | Share Purchase Agreement |
| `terms.confidentiality_years` | Number of years ordinary confidentiality duties survive expiry or termination | Mutual NDA, Services Agreement |
| `terms.courts` | Place or jurisdiction whose courts the parties select | Mutual NDA, Services Agreement, Share Purchase Agreement |
| `terms.cure_days` | Calendar days allowed to remedy a material breach after receipt of notice | Services Agreement |
| `terms.date` | Date the share purchase agreement is signed | Share Purchase Agreement, Mutual NDA, Services Agreement |
| `terms.disclosure_months` | Number of months from the effective date during which the NDA covers disclosures, unless ended sooner | Mutual NDA |
| `terms.law` | Jurisdiction whose substantive law the parties select | Mutual NDA, Services Agreement, Share Purchase Agreement |
| `terms.liability_cap` | Agreed aggregate cap for each party, expressed as an amount with currency or a defined formula | Services Agreement |
| `terms.notice_days` | Calendar days' notice required to end the agreement when no statement of work is active | Services Agreement |
| `terms.purpose` | Specific project, proposed transaction or other permitted purpose for the exchange | Mutual NDA |
| `terms.review_days` | Calendar days the client has to review a delivered item | Services Agreement |

The starter documents are dedicated to the public domain under
[CC0-1.0](LICENSE).
