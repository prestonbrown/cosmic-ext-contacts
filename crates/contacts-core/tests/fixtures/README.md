# Fixtures

Every person, address and number is made up. The shapes come from two places.

| File | Shape | Source of the shape |
|---|---|---|
| 01-google-30 | Google Contacts export, vCard 3.0, `itemN.` groups with `X-ABLabel`, escaped colon in URLs | From memory of real exports |
| 02-apple-30 | Apple Contacts / iCloud, `type=` parameters, `_$!<Anniversary>!$_`, `X-APPLE-OMIT-YEAR=1604`, `X-SOCIALPROFILE`, `IMPP` with `X-SERVICE-TYPE`, folded base64 photo | From memory of real exports |
| 03-fold-inside-character | A fold that splits a multi-byte character | Allowed by RFC 2425 section 5.8.1 (folding is by octets) |
| 04-nextcloud-30 | Nextcloud / SabreDAV 3.0, `X-SOCIALPROFILE`, `CLOUD`, `GEO`, `RELATED` | From memory of real exports |
| 05-nextcloud-40 | vCard 4.0 with `PREF=1`, `VALUE=uri` phones, `LABEL` parameter, `data:` photo, `RELATED` by URN, `CLIENTPIDMAP` | RFC 6350 |
| 06-outlook-21 | Outlook, vCard 2.1, quoted-printable soft breaks, bare `WORK;VOICE` types, `ENCODING=BASE64` photo ended by a blank line | vCard 2.1 specification for the syntax; Outlook's extra `X-MS-` lines from memory |
| 07-phone-21-utf8-qp | Android phone, vCard 2.1, UTF-8 quoted-printable, `X-Custom(...)` phone label, `X-ANDROID-CUSTOM` lines | From memory of real exports |
| 08-evolution-30-lf | Evolution, LF endings, `X-EVOLUTION-*` lines, a fold that keeps a space | From memory of real exports |
| 09-evolution-list | Evolution contact list, `X-EVOLUTION-DEST-*` parameters | From memory of real exports |
| 10-rfc-40-lowercase-lf | Lower-case names, tab fold, caret-quoted parameter, `data:` key | RFC 6350 and RFC 6868 |
| 11-apple-group | `X-ADDRESSBOOKSERVER-KIND:group` with members | From memory of real exports |
| 12-messy | Duplicate lines, blank line, a line with no colon, a stray backslash, no final line end | Made up to be hostile |
| 13-company-lists | Apple company card with `X-ABShowAs:COMPANY` | From memory of real exports |
| 14-android-21-latin1 | Older Android, vCard 2.1, raw ISO-8859-1 bytes and quoted-printable in ISO-8859-1, `contact_event` entries | From memory of real exports |
